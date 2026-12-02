//! Graphics cards from `/sys/class/drm`, and what each process does with
//! them from the DRM usage stats in `/proc/<pid>/fdinfo`, as nvtop reads
//! them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use super::{Gpu, Tenths};

/// The busy time each process's clients had on each engine, last reading.
#[derive(Debug, Default)]
pub(crate) struct Before {
    /// Engine nanoseconds by pid, client and engine.
    pub(crate) engines: HashMap<(u32, u64, String), u64>,
    pub(crate) at: Option<Instant>,
}

fn read_trim(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned())
}

fn number(path: &Path) -> Option<u64> {
    read_trim(path)?.parse().ok()
}

/// `pci.ids`: vendor and device names by id.
fn pci_names() -> &'static HashMap<(u16, u16), String> {
    static NAMES: OnceLock<HashMap<(u16, u16), String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let text = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
            .iter()
            .find_map(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        parse_pci_ids(&text)
    })
}

fn parse_pci_ids(text: &str) -> HashMap<(u16, u16), String> {
    let mut names = HashMap::new();
    let mut vendor: Option<u16> = None;
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        // Classes come last; nothing after them is a device.
        if line.starts_with("C ") {
            break;
        }
        if let Some(rest) = line.strip_prefix('\t') {
            if rest.starts_with('\t') {
                continue;
            }
            let (Some(v), Some((id, name))) = (vendor, rest.split_once("  ")) else {
                continue;
            };
            if let Ok(id) = u16::from_str_radix(id, 16) {
                names.insert((v, id), name.trim().to_owned());
            }
        } else {
            vendor = line
                .split_once("  ")
                .and_then(|(id, _)| u16::from_str_radix(id, 16).ok());
        }
    }
    names
}

/// A short name: the bracketed marketing name when there is one.
fn short_name(name: &str) -> String {
    match (name.rfind('['), name.rfind(']')) {
        (Some(open), Some(close)) if close > open => name[open + 1..close].to_owned(),
        _ => name.to_owned(),
    }
}

fn hex(path: &Path) -> Option<u16> {
    u16::from_str_radix(read_trim(path)?.trim_start_matches("0x"), 16).ok()
}

pub(super) fn devices(sys: &Path) -> Vec<Gpu> {
    let Ok(cards) = std::fs::read_dir(sys.join("class/drm")) else {
        return Vec::new();
    };
    let mut out: Vec<Gpu> = cards
        .flatten()
        .filter_map(|e| {
            let card = e.file_name().to_str()?.to_owned();
            // `card1`, not `card1-eDP-1` or `renderD128`.
            card.strip_prefix("card")?.parse::<u32>().ok()?;
            let dev = e.path().join("device");
            let driver = std::fs::read_link(dev.join("driver"))
                .ok()?
                .file_name()?
                .to_str()?
                .to_owned();
            let ids = (hex(&dev.join("vendor")), hex(&dev.join("device")));
            let name = match ids {
                (Some(v), Some(d)) => pci_names().get(&(v, d)).map(|n| short_name(n)),
                _ => None,
            }
            .unwrap_or_else(|| driver.clone());
            let hwmon = std::fs::read_dir(dev.join("hwmon"))
                .ok()
                .and_then(|mut d| d.next())
                .and_then(Result::ok)
                .map(|e| e.path());
            let from_hwmon = |file: &str| hwmon.as_ref().and_then(|h| number(&h.join(file)));
            Some(Gpu {
                card,
                usage: number(&dev.join("gpu_busy_percent"))
                    .and_then(|p| u16::try_from(p.min(100) * 10).ok()),
                vram_used: number(&dev.join("mem_info_vram_used")),
                vram_total: number(&dev.join("mem_info_vram_total")),
                temp: from_hwmon("temp1_input").and_then(|m| i32::try_from(m / 100).ok()),
                power: from_hwmon("power1_average")
                    .or_else(|| from_hwmon("power1_input"))
                    .and_then(|uw| u32::try_from(uw / 1000).ok()),
                mhz: from_hwmon("freq1_input").and_then(|hz| u32::try_from(hz / 1_000_000).ok()),
                name,
                driver,
            })
        })
        .collect();
    out.sort_by(|a, b| a.card.cmp(&b.card));
    out
}

/// What one open DRM file says it used.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Client {
    pub id: u64,
    /// Nanoseconds busy, by engine.
    pub engines: Vec<(String, u64)>,
    /// Bytes of the card's own memory.
    pub vram: u64,
}

pub(crate) fn parse_fdinfo(text: &str) -> Option<Client> {
    let mut client = Client::default();
    let mut drm = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let amount = || value.split_whitespace().next()?.parse::<u64>().ok();
        if key == "drm-driver" {
            drm = true;
        } else if key == "drm-client-id" {
            client.id = amount()?;
        } else if let Some(engine) = key.strip_prefix("drm-engine-") {
            // `drm-engine-capacity-*` is how many, not how long.
            if !engine.starts_with("capacity") {
                client.engines.push((engine.to_owned(), amount()?));
            }
        } else if key == "drm-memory-vram" || key == "drm-resident-vram0" {
            let unit = match value.split_whitespace().nth(1) {
                Some("KiB") => 1024,
                Some("MiB") => 1024 * 1024,
                _ => 1,
            };
            client.vram = client.vram.max(amount()? * unit);
        }
    }
    drm.then_some(client)
}

/// Each process's share of its busiest engine and its card memory, from the
/// clients it holds open.
pub(crate) fn usage(
    proc: &Path,
    pids: &[u32],
    before: &mut Before,
    now: Instant,
) -> HashMap<u32, (Tenths, u64)> {
    let elapsed = before
        .at
        .map_or(0, |at| now.saturating_duration_since(at).as_nanos());
    let mut engines = HashMap::new();
    let mut out = HashMap::new();
    for &pid in pids {
        let dir = proc.join(pid.to_string());
        let Ok(fds) = std::fs::read_dir(dir.join("fd")) else {
            continue;
        };
        let mut seen = std::collections::HashSet::new();
        let mut busiest = 0u16;
        let mut vram = 0u64;
        let mut any = false;
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else {
                continue;
            };
            if !target.starts_with("/dev/dri") {
                continue;
            }
            let info = dir.join("fdinfo").join(fd.file_name());
            let Some(client) = std::fs::read_to_string(info)
                .ok()
                .and_then(|t| parse_fdinfo(&t))
            else {
                continue;
            };
            // Several files can share one client.
            if !seen.insert(client.id) {
                continue;
            }
            any = true;
            vram += client.vram;
            for (engine, ns) in client.engines {
                let key = (pid, client.id, engine);
                if let Some(&was) = before.engines.get(&key)
                    && elapsed > 0
                {
                    let part = u128::from(ns.saturating_sub(was)) * 1000 / elapsed;
                    busiest = busiest.max(u16::try_from(part.min(1000)).unwrap_or(1000));
                }
                engines.insert(key, ns);
            }
        }
        if any {
            out.insert(pid, (busiest, vram));
        }
    }
    before.engines = engines;
    before.at = Some(now);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_come_from_the_pci_list() {
        let ids = "# comment\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t15e7  Barcelo\n\t\t1043 1e12  Zenbook\n10de  NVIDIA Corporation\n\t2684  AD102 [GeForce RTX 4090]\nC 00  Unclassified device\n";
        let names = parse_pci_ids(ids);
        assert_eq!(
            names.get(&(0x1002, 0x15e7)).map(String::as_str),
            Some("Barcelo")
        );
        assert_eq!(short_name(&names[&(0x10de, 0x2684)]), "GeForce RTX 4090");
    }

    #[test]
    fn a_drm_client_says_its_engines_and_memory() {
        let text = "pos:\t0\nflags:\t02\ndrm-driver:\tamdgpu\ndrm-client-id:\t13\ndrm-memory-vram:\t12 KiB\ndrm-engine-gfx:\t5000 ns\ndrm-engine-capacity-gfx:\t1\ndrm-engine-compute:\t0 ns\n";
        let client = parse_fdinfo(text).unwrap();
        assert_eq!(client.id, 13);
        assert_eq!(client.vram, 12 * 1024);
        assert_eq!(
            client.engines,
            [("gfx".to_owned(), 5000), ("compute".to_owned(), 0)]
        );
        assert!(parse_fdinfo("pos:\t0\n").is_none(), "not a graphics file");
    }

    #[test]
    fn the_real_cards_read() {
        for gpu in devices(Path::new("/sys")) {
            assert!(!gpu.name.is_empty());
        }
    }
}
