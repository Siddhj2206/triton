//! The machine as a whole: processors, memory, drives, filesystems and
//! network, from `/proc` and `/sys`.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use procfs::prelude::*;
use procfs::{DiskStat, KernelStats, LoadAverage, Meminfo};

use super::sensors::Chips;
use super::{
    Cpu, Disk, Filesystem, Memory, MonitorTools, Network, Sensor, Stats, Tenths, gpu, sensors,
};

/// The last reading's counters, for rates and shares.
#[derive(Debug, Default)]
pub(super) struct Before {
    at: Option<Instant>,
    /// Busy and all ticks, for the machine and each processor.
    cpu: Vec<(u64, u64)>,
    /// All the machine's ticks in this reading, when `/proc/stat` was read.
    total: Option<u64>,
    /// Sectors read and written, by drive.
    disks: HashMap<String, (u64, u64)>,
    /// Bytes in and out, by link.
    links: HashMap<String, (u64, u64)>,
    /// What does not change while the machine runs, read once.
    model: Option<(String, u16, u32)>,
    /// Each drive's model, whether it is removable, and its size.
    drives: HashMap<String, (Option<String>, bool, u64)>,
    /// The drives' own sensors, and when they were last asked.
    drive_sensors: Option<(Instant, Vec<Sensor>)>,
    /// The filesystems, and when they were last read.
    filesystems: Option<(Instant, Vec<Filesystem>)>,
}

const FILESYSTEMS_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// How often a drive is asked its temperature: each time wakes it.
const DRIVE_SENSORS_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

fn read_trim(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned())
}

fn number(path: &Path) -> Option<u64> {
    read_trim(path)?.parse().ok()
}

fn share(part: u64, whole: u64) -> Tenths {
    if whole == 0 {
        return 0;
    }
    u16::try_from((part.saturating_mul(1000) / whole).min(1000)).unwrap_or(1000)
}

/// Busy and all ticks of one processor (or all of them).
fn ticks(time: &procfs::CpuTime) -> (u64, u64) {
    let idle = time.idle + time.iowait.unwrap_or(0);
    let busy = time.user
        + time.nice
        + time.system
        + time.irq.unwrap_or(0)
        + time.softirq.unwrap_or(0)
        + time.steal.unwrap_or(0);
    (busy, busy + idle)
}

/// The rate of a counter that went from `was` to `now` over `secs`.
fn rate(was: u64, now: u64, secs: f64) -> u64 {
    if secs <= 0.0 {
        return 0;
    }
    (now.saturating_sub(was) as f64 / secs) as u64
}

/// The processor's model, its cores, and its fastest clock in MHz.
fn model(tools: &MonitorTools) -> (String, u16, u32) {
    let info = std::fs::read_to_string(tools.proc.join("cpuinfo")).unwrap_or_default();
    let mut model = String::new();
    let mut cores = std::collections::HashSet::new();
    let mut physical = "0";
    for line in info.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "model name" if model.is_empty() => model = value.trim().to_owned(),
            "physical id" => physical = value.trim(),
            "core id" => {
                cores.insert((physical.to_owned(), value.trim().to_owned()));
            }
            _ => {}
        }
    }
    let cores = u16::try_from(cores.len().max(1)).unwrap_or(u16::MAX);
    let max_mhz = number(
        &tools
            .sys
            .join("devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq"),
    )
    .and_then(|khz| u32::try_from(khz / 1000).ok())
    .unwrap_or(0);
    (model, cores, max_mhz)
}

/// Usage always; clocks and governor only with `full`, for the monitor.
fn cpu(tools: &MonitorTools, before: &mut Before, stats: Option<&KernelStats>, full: bool) -> Cpu {
    let (model, cores, max_mhz) = before.model.get_or_insert_with(|| model(tools)).clone();
    let mut cpu = Cpu {
        model,
        cores,
        max_mhz,
        ..Cpu::default()
    };
    if let Some(stats) = stats {
        let now: Vec<(u64, u64)> = std::iter::once(&stats.total)
            .chain(&stats.cpu_time)
            .map(ticks)
            .collect();
        let shares: Vec<Tenths> = now
            .iter()
            .enumerate()
            .map(|(i, &(busy, all))| {
                let (was_busy, was_all) = before.cpu.get(i).copied().unwrap_or((0, 0));
                share(busy.saturating_sub(was_busy), all.saturating_sub(was_all))
            })
            .collect();
        cpu.usage = shares.first().copied().unwrap_or(0);
        cpu.threads = shares.get(1..).unwrap_or_default().to_vec();
        before.cpu = now;
    }
    if !full {
        return cpu;
    }
    let freq = tools.sys.join("devices/system/cpu");
    let khz: Vec<u64> = (0..cpu.threads.len())
        .filter_map(|i| number(&freq.join(format!("cpu{i}/cpufreq/scaling_cur_freq"))))
        .collect();
    if !khz.is_empty() {
        cpu.mhz = u32::try_from(khz.iter().sum::<u64>() / khz.len() as u64 / 1000).unwrap_or(0);
    }
    cpu.governor = read_trim(&freq.join("cpu0/cpufreq/scaling_governor"));
    cpu
}

fn memory(tools: &MonitorTools) -> Memory {
    let Ok(info) = Meminfo::from_file(tools.proc.join("meminfo")) else {
        return Memory::default();
    };
    let available = info.mem_available.unwrap_or(info.mem_free);
    Memory {
        total: info.mem_total,
        used: info.mem_total.saturating_sub(available),
        available,
        cached: info.cached + info.s_reclaimable.unwrap_or(0),
        shared: info.shmem.unwrap_or(0),
        buffers: info.buffers,
        swap_total: info.swap_total,
        swap_used: info.swap_total.saturating_sub(info.swap_free),
    }
}

/// Whole drives worth showing: not loop, RAM, swap-in-RAM or mapper devices.
fn drive(name: &str) -> bool {
    !["loop", "ram", "zram", "dm-", "md", "sr", "fd"]
        .iter()
        .any(|p| name.starts_with(p))
}

fn disks(tools: &MonitorTools, before: &mut Before, secs: f64) -> Vec<Disk> {
    let block = tools.sys.join("block");
    let stats: Vec<DiskStat> = procfs::DiskStats::from_file(tools.proc.join("diskstats"))
        .map(|d| d.0)
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = HashMap::new();
    let mut drives = HashMap::new();
    for stat in stats {
        if !drive(&stat.name) {
            continue;
        }
        let dir = block.join(&stat.name);
        let held = before.drives.remove(&stat.name);
        let Some((model, removable, size)) = held.or_else(|| {
            dir.exists().then(|| {
                let model = read_trim(&dir.join("device/model")).filter(|m| !m.is_empty());
                let removable = number(&dir.join("removable")) == Some(1);
                (
                    model,
                    removable,
                    number(&dir.join("size")).unwrap_or(0) * 512,
                )
            })
        }) else {
            continue;
        };
        // Sectors are always 512 bytes here.
        let (read, written) = (stat.sectors_read * 512, stat.sectors_written * 512);
        let (was_read, was_written) = before
            .disks
            .get(&stat.name)
            .copied()
            .unwrap_or((read, written));
        out.push(Disk {
            model: model.clone(),
            read: rate(was_read, read, secs),
            write: rate(was_written, written, secs),
            read_total: read,
            written_total: written,
            removable,
            size,
            name: stat.name.clone(),
        });
        drives.insert(stat.name.clone(), (model, removable, size));
        seen.insert(stat.name, (read, written));
    }
    before.disks = seen;
    before.drives = drives;
    out
}

/// Which of a filesystem's mounts names it best.
fn mount_rank(mount: &str) -> (u8, usize) {
    let rank = match mount {
        "/" => 0,
        "/home" | "/var/home" => 1,
        "/var" => 2,
        _ => 3,
    };
    (rank, mount.len())
}

/// How full each filesystem is: each reading for the monitor, otherwise
/// every half minute, which is as fast as the bar's figure moves.
fn filesystems(
    tools: &MonitorTools,
    before: &mut Before,
    full: bool,
    now: Instant,
) -> Vec<Filesystem> {
    let fresh = before
        .filesystems
        .as_ref()
        .filter(|(at, _)| !full && now.saturating_duration_since(*at) < FILESYSTEMS_EVERY);
    if let Some((_, held)) = fresh {
        return held.clone();
    }
    let read = read_filesystems(tools);
    before.filesystems = Some((now, read.clone()));
    read
}

fn read_filesystems(tools: &MonitorTools) -> Vec<Filesystem> {
    let mounts = std::fs::read_to_string(tools.proc.join("self/mounts")).unwrap_or_default();
    let mut best: HashMap<String, (String, String)> = HashMap::new();
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let (Some(device), Some(mount), Some(kind)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !device.starts_with("/dev/") || device.starts_with("/dev/loop") {
            continue;
        }
        let mount = mount.replace("\\040", " ");
        let better = best
            .get(device)
            .is_none_or(|(held, _)| mount_rank(&mount) < mount_rank(held));
        if better {
            best.insert(device.to_owned(), (mount, kind.to_owned()));
        }
    }
    let mut out: Vec<Filesystem> = best
        .into_iter()
        .filter_map(|(device, (mount, kind))| {
            let fs = rustix::fs::statvfs(mount.as_str()).ok()?;
            let total = fs.f_blocks * fs.f_frsize;
            let free = fs.f_bfree * fs.f_frsize;
            Some(Filesystem {
                mount,
                device,
                kind,
                total,
                used: total.saturating_sub(free),
            })
        })
        .filter(|fs| fs.total > 0)
        .collect();
    out.sort_by_key(|fs| mount_rank(&fs.mount));
    out
}

fn networks(tools: &MonitorTools, before: &mut Before, secs: f64) -> Vec<Network> {
    let devices = procfs::net::InterfaceDeviceStatus::from_file(tools.proc.join("net/dev"))
        .map(|d| d.0)
        .unwrap_or_default();
    let class = tools.sys.join("class/net");
    let mut out = Vec::new();
    let mut seen = HashMap::new();
    for (name, dev) in devices {
        let up = read_trim(&class.join(&name).join("operstate")).as_deref() == Some("up");
        // A link with a device under it is hardware; a bridge or a VPN counts
        // again what a hardware link carries.
        let hardware = class.join(&name).join("device").exists();
        if name == "lo" || !up {
            continue;
        }
        let (rx, tx) = (dev.recv_bytes, dev.sent_bytes);
        let (was_rx, was_tx) = before.links.get(&name).copied().unwrap_or((rx, tx));
        seen.insert(name.clone(), (rx, tx));
        out.push((
            !hardware,
            Network {
                down: rate(was_rx, rx, secs),
                up: rate(was_tx, tx, secs),
                received: rx,
                sent: tx,
                name,
            },
        ));
    }
    before.links = seen;
    // Hardware links first.
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    out.into_iter().map(|(_, n)| n).collect()
}

/// Every sensor for the monitor (`full`), a drive's only once a minute: it
/// takes ten milliseconds to answer and is woken to. Without `full` only the
/// processor's temperature: the bar wants nothing else.
fn sensors(tools: &MonitorTools, before: &mut Before, full: bool, now: Instant) -> Vec<Sensor> {
    let mut out = sensors::read(&tools.sys, Chips::Only(sensors::CPU_CHIPS));
    if !full {
        return out;
    }
    // The processor's are read above, the drives' below and seldom.
    let except = [sensors::CPU_CHIPS, sensors::DRIVE_CHIPS].concat();
    out.extend(sensors::read(&tools.sys, Chips::Except(&except)));
    let stale = before
        .drive_sensors
        .as_ref()
        .is_none_or(|(at, _)| now.saturating_duration_since(*at) >= DRIVE_SENSORS_EVERY);
    if stale {
        let drives = sensors::read(&tools.sys, Chips::Only(sensors::DRIVE_CHIPS));
        before.drive_sensors = Some((now, drives));
    }
    if let Some((_, drives)) = &before.drive_sensors {
        out.extend(drives.iter().cloned());
    }
    out.sort_by(|a, b| (&a.chip, &a.label).cmp(&(&b.chip, &b.label)));
    out
}

impl Before {
    /// All the machine's ticks as the last [`read`] found them, so the
    /// process list need not read `/proc/stat` again.
    pub(super) fn total_ticks(&self) -> Option<u64> {
        self.total
    }
}

/// The machine now: the monitor's whole reading with `full`, else only what
/// the bar and its tiles show, which stays out of `/sys` as far as it can.
pub(super) fn read(tools: &MonitorTools, before: &mut Before, full: bool, now: Instant) -> Stats {
    let secs = before
        .at
        .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f64());
    let kernel =
        KernelStats::from_file(tools.proc.join("stat"), procfs::current_system_info()).ok();
    before.total = kernel.as_ref().map(|k| ticks(&k.total).1);
    let mut cpu = cpu(tools, before, kernel.as_ref(), full);
    let sensors = sensors(tools, before, full, now);
    cpu.temp = sensors::cpu_temp(&sensors);
    let load = LoadAverage::from_file(tools.proc.join("loadavg")).ok();
    let uptime = std::fs::read_to_string(tools.proc.join("uptime"))
        .ok()
        .and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0);
    let stats = Stats {
        cpu,
        memory: memory(tools),
        gpus: gpu::devices(&tools.sys),
        disks: disks(tools, before, secs),
        filesystems: filesystems(tools, before, full, now),
        networks: networks(tools, before, secs),
        sensors,
        uptime: uptime as u64,
        load: load.as_ref().map_or([0; 3], |l| {
            [l.one, l.five, l.fifteen].map(|v| (v * 100.0) as u32)
        }),
        tasks: load.map_or(0, |l| l.max),
    };
    before.at = Some(now);
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_and_rates_are_bounded() {
        assert_eq!(share(1, 4), 250);
        assert_eq!(share(5, 4), 1000);
        assert_eq!(share(1, 0), 0);
        assert_eq!(rate(100, 300, 2.0), 100);
        assert_eq!(rate(300, 100, 2.0), 0, "a counter that went back");
    }

    #[test]
    fn only_whole_drives_are_listed() {
        assert!(drive("nvme0n1"));
        assert!(drive("sda"));
        assert!(!drive("zram0"));
        assert!(!drive("loop3"));
        assert!(!drive("dm-0"));
    }

    #[test]
    fn a_filesystem_is_named_by_its_plainest_mount() {
        assert!(mount_rank("/") < mount_rank("/var/home"));
        assert!(mount_rank("/var/home") < mount_rank("/etc"));
        assert!(mount_rank("/etc") < mount_rank("/sysroot"));
    }

    #[test]
    fn the_real_machine_reads_twice() {
        let tools = MonitorTools::default();
        let mut before = Before::default();
        let start = Instant::now();
        let first = read(&tools, &mut before, true, start);
        assert!(first.memory.total > 0);
        assert!(!first.cpu.threads.is_empty());
        let second = read(
            &tools,
            &mut before,
            false,
            start + std::time::Duration::from_secs(1),
        );
        assert!(second.cpu.usage <= 1000);
        let total = before.total_ticks().expect("read /proc/stat");
        assert!(
            total.abs_diff(super::super::procs::total_ticks(&tools.proc)) < 10_000,
            "the same count the process list reads"
        );
    }
}
