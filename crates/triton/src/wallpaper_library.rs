//! The wallpapers there are to choose from, and the one that was chosen.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tracing::warn;

use crate::fs_util;
use crate::pictures::PictureKey;

const SYSTEM_DIR: &str = "triton/wallpapers";
const EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
/// Enough for a large collection without keeping an unbounded list.
const MAX_LISTED: usize = 500;
/// Where the stand-in wallpapers pretend to be.
const SAMPLE_DIR: &str = "/triton-samples";
const SAMPLES: [&str; 7] = ["Orbit", "Nebula", "Dune", "Ice", "Dusk", "Planet", "Paper"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// Installed with the system for triton.
    #[default]
    Triton,
    /// The user's own.
    Pictures,
}

impl Source {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Triton => "Triton",
            Self::Pictures => "Pictures",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wallpaper {
    pub path: PathBuf,
    pub name: String,
    pub source: Source,
}

impl Wallpaper {
    pub(crate) fn thumbnail(&self) -> PictureKey {
        match self
            .path
            .strip_prefix(SAMPLE_DIR)
            .ok()
            .and_then(|name| SAMPLES.iter().position(|s| name.starts_with(s)))
        {
            Some(sample) => PictureKey::Sample(sample),
            None => PictureKey::Thumbnail(self.path.clone()),
        }
    }
}

/// What the fake backend offers instead of reading the host.
pub(crate) fn samples() -> Vec<Wallpaper> {
    SAMPLES
        .iter()
        .map(|name| Wallpaper {
            path: Path::new(SAMPLE_DIR).join(name),
            name: (*name).to_owned(),
            source: Source::Triton,
        })
        .collect()
}

/// What is set: one wallpaper for every output, and any that differ.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choice {
    pub per_output: BTreeMap<String, PathBuf>,
    pub default_path: Option<PathBuf>,
}

impl Choice {
    pub(crate) fn on(&self, output: Option<&str>) -> Option<&PathBuf> {
        output
            .and_then(|o| self.per_output.get(o))
            .or(self.default_path.as_ref())
    }
}

/// The images directly in `dir`, by name, then those one folder down.
fn images(dir: &Path, depth: u8, source: Source, found: &mut Vec<Wallpaper>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut folders = Vec::new();
    for path in paths {
        if found.len() >= MAX_LISTED {
            return;
        }
        if path.is_dir() {
            folders.push(path);
            continue;
        }
        let image = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)));
        if let (true, Some(name)) = (image, path.file_stem().and_then(|s| s.to_str())) {
            found.push(Wallpaper {
                name: name.to_owned(),
                path,
                source,
            });
        }
    }
    if depth > 0 {
        for folder in folders {
            images(&folder, depth - 1, source, found);
        }
    }
}

/// `Pictures` as the user has it configured, else `~/Pictures`.
pub(crate) fn pictures_dir(home: &Path, config_home: &Path) -> PathBuf {
    std::fs::read_to_string(config_home.join("user-dirs.dirs"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let value = line.trim().strip_prefix("XDG_PICTURES_DIR=")?;
                let value = value.trim_matches('"');
                let path = match value.strip_prefix("$HOME/") {
                    Some(rest) => home.join(rest),
                    None => PathBuf::from(value),
                };
                // Set to the home folder itself means "none".
                (path.is_absolute() && path != home).then_some(path)
            })
        })
        .unwrap_or_else(|| home.join("Pictures"))
}

/// Read the installed wallpapers and the user's pictures. Blocking.
pub(crate) fn scan(data_dirs: &[PathBuf], pictures: Option<&Path>) -> Vec<Wallpaper> {
    let mut found = Vec::new();
    for dir in data_dirs {
        images(&dir.join(SYSTEM_DIR), 0, Source::Triton, &mut found);
    }
    if let Some(pictures) = pictures {
        images(pictures, 1, Source::Pictures, &mut found);
    }
    found
}

/// The wallpaper chosen last time, if it is still there.
pub(crate) fn load_choice(file: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    let path = PathBuf::from(text.trim_end_matches('\n'));
    path.is_file().then_some(path)
}

/// Remember the choice. Blocking.
pub(crate) fn save_choice(file: &Path, wallpaper: &Path) {
    let Some(text) = wallpaper.to_str() else {
        warn!(path = %wallpaper.display(), "wallpaper path is not UTF-8; not remembered");
        return;
    };
    if let Some(dir) = file.parent()
        && let Err(err) = std::fs::create_dir_all(dir)
    {
        warn!(%err, "cannot remember the wallpaper");
        return;
    }
    let text = format!("{text}\n");
    if let Err((op, path, err)) = fs_util::atomic_write(file, &text, "wallpaper") {
        warn!(%err, op, path = %path.display(), "cannot remember the wallpaper");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_both_sources_and_remembers_a_choice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let system = dir.path().join("share");
        let config = home.join(".config");
        for folder in [
            "share/triton/wallpapers",
            "home/Bilder/trip",
            "home/.config",
        ] {
            std::fs::create_dir_all(dir.path().join(folder)).expect("folder");
        }
        std::fs::write(
            config.join("user-dirs.dirs"),
            "XDG_PICTURES_DIR=\"$HOME/Bilder\"\n",
        )
        .expect("dirs");
        for file in [
            "share/triton/wallpapers/orbit.png",
            "home/Bilder/b.JPG",
            "home/Bilder/notes.txt",
            "home/Bilder/trip/a.png",
        ] {
            std::fs::write(dir.path().join(file), b"x").expect("file");
        }
        let pictures = pictures_dir(&home, &config);
        let found = scan(&[system], Some(&pictures));
        let names: Vec<(&str, Source)> =
            found.iter().map(|w| (w.name.as_str(), w.source)).collect();
        assert_eq!(
            names,
            [
                ("orbit", Source::Triton),
                ("b", Source::Pictures),
                ("a", Source::Pictures)
            ]
        );

        let state = dir.path().join("state/wallpaper");
        save_choice(&state, &found[0].path);
        assert_eq!(load_choice(&state), Some(found[0].path.clone()));
        std::fs::remove_file(&found[0].path).expect("remove");
        assert_eq!(load_choice(&state), None);
    }
}
