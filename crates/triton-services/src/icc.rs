//! Display colour profiles (ICC): their names, and the video card gamma table
//! (`vcgt`) a calibrated profile carries, which is all niri can apply: it goes
//! into the gamma ramp, as dux-shell does. GNOME lists the same profiles
//! through colord.

use std::path::{Path, PathBuf};

/// The calibration curves, red, green and blue, from 0 to 1 at even steps.
#[derive(Debug, Clone, PartialEq)]
pub struct Curves(pub [Vec<f64>; 3]);

impl Curves {
    /// Channel `ch` at `x`, from 0 to 1, between its steps.
    pub fn sample(&self, ch: usize, x: f64) -> f64 {
        let curve = &self.0[ch];
        match curve.len() {
            0 => x,
            1 => curve[0],
            n => {
                let at = x.clamp(0.0, 1.0) * (n - 1) as f64;
                let low = at.floor() as usize;
                let high = (low + 1).min(n - 1);
                let t = at - low as f64;
                curve[low] * (1.0 - t) + curve[high] * t
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub description: String,
    /// Only a display profile (`mntr`) is offered for a screen.
    pub display: bool,
    pub curves: Option<Curves>,
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn fixed_at(data: &[u8], at: usize) -> Option<f64> {
    let raw = i32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?);
    Some(f64::from(raw) / 65536.0)
}

/// The tags, by signature: where each starts and how long it is.
fn tags(data: &[u8]) -> Option<Vec<([u8; 4], usize, usize)>> {
    if data.get(36..40)? != b"acsp" {
        return None;
    }
    let count = u32_at(data, 128)? as usize;
    if count > (data.len().saturating_sub(132)) / 12 {
        return None;
    }
    (0..count)
        .map(|i| {
            let at = 132 + i * 12;
            let sig: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
            let offset = u32_at(data, at + 4)? as usize;
            let size = u32_at(data, at + 8)? as usize;
            (offset.checked_add(size)? <= data.len()).then_some((sig, offset, size))
        })
        .collect()
}

fn description(tag: &[u8]) -> Option<String> {
    match tag.get(0..4)? {
        b"desc" => {
            let len = u32_at(tag, 8)? as usize;
            let text = tag.get(12..(12 + len).min(tag.len()))?;
            let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
            Some(String::from_utf8_lossy(&text[..end]).trim().to_owned())
        }
        b"mluc" => {
            // The first language is enough.
            let len = u32_at(tag, 20)? as usize;
            let offset = u32_at(tag, 24)? as usize;
            let text = tag.get(offset..offset.checked_add(len)?)?;
            let units: Vec<u16> = text
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_be_bytes(*b))
                .collect();
            Some(
                String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .trim()
                    .to_owned(),
            )
        }
        _ => None,
    }
}

/// How many steps a formula is drawn with.
const FORMULA_STEPS: usize = 256;

fn curves(tag: &[u8]) -> Option<Curves> {
    if tag.get(0..4)? != b"vcgt" {
        return None;
    }
    match u32_at(tag, 8)? {
        // A table.
        0 => {
            let channels = usize::from(u16_at(tag, 12)?);
            let count = usize::from(u16_at(tag, 14)?);
            let size = usize::from(u16_at(tag, 16)?);
            if !matches!(channels, 1 | 3) || count < 2 || !matches!(size, 1 | 2) {
                return None;
            }
            let read = |ch: usize| -> Option<Vec<f64>> {
                (0..count)
                    .map(|i| {
                        let at = 18 + (ch * count + i) * size;
                        Some(match size {
                            1 => f64::from(*tag.get(at)?) / 255.0,
                            _ => f64::from(u16_at(tag, at)?) / 65535.0,
                        })
                    })
                    .collect()
            };
            let red = read(0)?;
            let (green, blue) = if channels == 3 {
                (read(1)?, read(2)?)
            } else {
                (red.clone(), red.clone())
            };
            Some(Curves([red, green, blue]))
        }
        // A formula: gamma, then the least and most, for each channel.
        1 => {
            let channel = |ch: usize| -> Option<Vec<f64>> {
                let at = 12 + ch * 12;
                let (gamma, min, max) = (
                    fixed_at(tag, at)?,
                    fixed_at(tag, at + 4)?,
                    fixed_at(tag, at + 8)?,
                );
                let last = (FORMULA_STEPS - 1) as f64;
                Some(
                    (0..FORMULA_STEPS)
                        .map(|i| min + (max - min) * (i as f64 / last).powf(gamma))
                        .collect(),
                )
            };
            Some(Curves([channel(0)?, channel(1)?, channel(2)?]))
        }
        _ => None,
    }
}

/// Read a profile; `None` when it is not one.
pub fn parse(data: &[u8]) -> Option<Profile> {
    let tags = tags(data)?;
    let tag = |sig: &[u8; 4]| {
        tags.iter()
            .find(|(s, ..)| s == sig)
            .map(|&(_, offset, size)| &data[offset..offset + size])
    };
    Some(Profile {
        description: tag(b"desc").and_then(description).unwrap_or_default(),
        display: data.get(12..16) == Some(b"mntr"),
        curves: tag(b"vcgt").and_then(curves),
    })
}

pub fn read(path: &Path) -> Option<Profile> {
    parse(&std::fs::read(path).ok()?)
}

/// Where profiles are kept: the user's own first, then colord's and the
/// system's, as colord looks.
pub fn folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = crate::xdg::data_home()
        .map(|d| d.join("icc"))
        .into_iter()
        .collect();
    folders.extend(["/var/lib/colord/icc", "/usr/share/color/icc"].map(PathBuf::from));
    folders
}

/// Display profiles in `folders` and one level below, by name. A profile
/// colord copied keeps one entry: the first found.
pub fn display_profiles(folders: &[PathBuf]) -> Vec<(PathBuf, Profile)> {
    let mut found: Vec<(PathBuf, Profile)> = Vec::new();
    let look = |dir: &Path, found: &mut Vec<(PathBuf, Profile)>| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut below = Vec::new();
        for path in entries.flatten().map(|e| e.path()) {
            if path.is_dir() {
                below.push(path);
                continue;
            }
            let icc = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("icc") || e.eq_ignore_ascii_case("icm"));
            let seen = found.iter().any(|(p, _)| p.file_name() == path.file_name());
            if !icc || seen {
                continue;
            }
            if let Some(profile) = read(&path).filter(|p| p.display) {
                found.push((path, profile));
            }
        }
        below
    };
    for folder in folders {
        for dir in look(folder, &mut found) {
            look(&dir, &mut found);
        }
    }
    found.sort_by(|a, b| a.1.description.cmp(&b.1.description));
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A display profile with a description and a two-step table that halves
    /// blue.
    pub(crate) fn profile() -> Vec<u8> {
        let mut data = vec![0u8; 128];
        data[12..16].copy_from_slice(b"mntr");
        data[36..40].copy_from_slice(b"acsp");
        let desc = {
            let mut tag = b"desc\0\0\0\0".to_vec();
            tag.extend(6u32.to_be_bytes());
            tag.extend(b"Bench\0");
            tag
        };
        let vcgt = {
            let mut tag = b"vcgt\0\0\0\0".to_vec();
            tag.extend(0u32.to_be_bytes());
            tag.extend(3u16.to_be_bytes());
            tag.extend(2u16.to_be_bytes());
            tag.extend(2u16.to_be_bytes());
            for top in [65535u16, 65535, 32768] {
                tag.extend(0u16.to_be_bytes());
                tag.extend(top.to_be_bytes());
            }
            tag
        };
        data.extend(2u32.to_be_bytes());
        let start = 128 + 4 + 2 * 12;
        let tags = [(b"desc", &desc), (b"vcgt", &vcgt)];
        let mut at = start;
        for (sig, tag) in tags {
            data.extend(sig);
            data.extend(u32::try_from(at).unwrap().to_be_bytes());
            data.extend(u32::try_from(tag.len()).unwrap().to_be_bytes());
            at += tag.len();
        }
        data.extend(desc);
        data.extend(vcgt);
        let size = u32::try_from(data.len()).unwrap();
        data[0..4].copy_from_slice(&size.to_be_bytes());
        data
    }

    #[test]
    fn a_profile_gives_its_name_and_its_calibration() {
        let profile = parse(&profile()).expect("a profile");
        assert_eq!(profile.description, "Bench");
        assert!(profile.display);
        let curves = profile.curves.expect("calibrated");
        assert!((curves.sample(0, 1.0) - 1.0).abs() < 1e-9);
        assert!((curves.sample(2, 1.0) - 0.5).abs() < 1e-3);
        assert!((curves.sample(2, 0.5) - 0.25).abs() < 1e-3, "between steps");
        assert!(parse(b"not a profile").is_none());
    }

    #[test]
    fn colord_s_own_profiles_read_where_installed() {
        let bluish = Path::new("/usr/share/color/icc/colord/Bluish.icc");
        if let Some(profile) = read(bluish) {
            assert!(!profile.description.is_empty());
            assert!(profile.curves.is_some(), "Bluish carries a vcgt");
        }
    }
}
