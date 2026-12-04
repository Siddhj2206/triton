//! The wallpapers there are to choose from, and the one that was chosen.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tracing::warn;

use crate::pictures::PictureKey;
use crate::util::fs_util;

const EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
/// Enough for a large collection without keeping an unbounded list.
const MAX_LISTED: usize = 500;
/// Where the stand-in wallpapers pretend to be.
const SAMPLE_DIR: &str = "/triton-samples";
const SAMPLES: [&str; 7] = ["Orbit", "Nebula", "Dune", "Ice", "Dusk", "Planet", "Paper"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wallpaper {
    pub path: PathBuf,
    pub name: String,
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

/// One folder as the picker shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folder {
    pub path: PathBuf,
    /// The folders inside it, by name.
    pub folders: Vec<PathBuf>,
    /// The pictures directly in it, by name.
    pub images: Vec<Wallpaper>,
}

/// What the fake backend offers instead of reading the host.
pub(crate) fn samples() -> Folder {
    Folder {
        path: PathBuf::from(SAMPLE_DIR),
        folders: Vec::new(),
        images: SAMPLES
            .iter()
            .map(|name| Wallpaper {
                path: Path::new(SAMPLE_DIR).join(name),
                name: (*name).to_owned(),
            })
            .collect(),
    }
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

/// Read what is directly in `dir`, hidden entries aside. Blocking.
pub(crate) fn list(dir: &Path) -> Folder {
    let mut listed = Folder {
        path: dir.to_path_buf(),
        ..Folder::default()
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return listed;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
        .map(|e| e.path())
        .collect();
    paths.sort_by_cached_key(|path| path.as_os_str().to_ascii_lowercase());
    for path in paths {
        if listed.folders.len() + listed.images.len() >= MAX_LISTED {
            break;
        }
        if path.is_dir() {
            listed.folders.push(path);
            continue;
        }
        let image = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)));
        if let (true, Some(name)) = (image, path.file_stem().and_then(|s| s.to_str())) {
            listed.images.push(Wallpaper {
                name: name.to_owned(),
                path,
            });
        }
    }
    listed
}

/// Where the picker opens: beside the wallpaper in use, else the Wallpapers
/// folder among the pictures, else the pictures.
pub(crate) fn start_dir(in_use: Option<&Path>, pictures: &Path) -> PathBuf {
    if let Some(folder) = in_use.filter(|p| p.is_file()).and_then(Path::parent) {
        return folder.to_path_buf();
    }
    let wallpapers = pictures.join("Wallpapers");
    if wallpapers.is_dir() {
        wallpapers
    } else {
        pictures.to_path_buf()
    }
}

/// `Pictures` as the user has it configured, else `~/Pictures`.
pub(crate) fn pictures_dir(home: &Path, config_home: &Path) -> PathBuf {
    user_dir(home, config_home, "PICTURES", "Pictures")
}

/// One of the user's folders (`XDG_<name>_DIR`) as configured, else
/// `~/<fallback>`.
pub(crate) fn user_dir(home: &Path, config_home: &Path, name: &str, fallback: &str) -> PathBuf {
    let key = format!("XDG_{name}_DIR=");
    std::fs::read_to_string(config_home.join("user-dirs.dirs"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let value = line.trim().strip_prefix(key.as_str())?;
                let value = value.trim_matches('"');
                let path = match value.strip_prefix("$HOME/") {
                    Some(rest) => home.join(rest),
                    None => PathBuf::from(value),
                };
                // Set to the home folder itself means "none".
                (path.is_absolute() && path != home).then_some(path)
            })
        })
        .unwrap_or_else(|| home.join(fallback))
}

/// The wallpaper chosen last time, if it is still there.
pub(crate) fn load_choice(file: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    let path = PathBuf::from(text.trim_end_matches('\n'));
    path.is_file().then_some(path)
}

/// Remember the choice. Blocking. `false` when it could not be written.
pub(crate) fn save_choice(file: &Path, wallpaper: &Path) -> bool {
    let Some(text) = wallpaper.to_str() else {
        warn!(path = %wallpaper.display(), "wallpaper path is not UTF-8; not remembered");
        return false;
    };
    let text = format!("{text}\n");
    if let Err((op, path, err)) = fs_util::atomic_write(file, &text, "wallpaper") {
        warn!(%err, op, path = %path.display(), "cannot remember the wallpaper");
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_beside_the_wallpaper_in_use_and_remembers_a_choice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let config = home.join(".config");
        for folder in ["home/Bilder/Wallpapers/trip", "home/.config"] {
            std::fs::create_dir_all(dir.path().join(folder)).expect("folder");
        }
        std::fs::write(
            config.join("user-dirs.dirs"),
            "XDG_PICTURES_DIR=\"$HOME/Bilder\"\n",
        )
        .expect("dirs");
        for file in ["b.JPG", "A.png", ".hidden.png", "notes.txt", "trip/c.png"] {
            std::fs::write(home.join("Bilder/Wallpapers").join(file), b"x").expect("file");
        }
        let pictures = pictures_dir(&home, &config);
        let first = start_dir(None, &pictures);
        assert_eq!(first, pictures.join("Wallpapers"));
        let listed = list(&first);
        let names: Vec<&str> = listed.images.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["A", "b"]);
        assert_eq!(listed.folders, [first.join("trip")]);
        let inside = first.join("trip/c.png");
        assert_eq!(start_dir(Some(&inside), &pictures), first.join("trip"));

        let state = dir.path().join("state/wallpaper");
        assert!(save_choice(&state, &inside));
        assert_eq!(load_choice(&state), Some(inside.clone()));
        std::fs::remove_file(&inside).expect("remove");
        assert_eq!(load_choice(&state), None);
    }
}
