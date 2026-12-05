//! Freedesktop icon theme lookup.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use crate::xdg;

/// Themes tried after the configured one and everything it inherits.
const FALLBACKS: &[&str] = &["hicolor", "Adwaita", "AdwaitaLegacy", "breeze"];

/// One `Directories=` entry of a theme.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Dir {
    path: String,
    /// Largest pixel size the directory's icons are meant for.
    size: u32,
    scalable: bool,
}

#[derive(Debug, Default)]
struct Index {
    inherits: Vec<String>,
    dirs: Vec<Dir>,
}

fn parse_index(text: &str) -> Index {
    let mut index = Index::default();
    let mut section = "";
    let mut listed: HashSet<&str> = HashSet::new();
    let mut current: Option<Dir> = None;
    let mut dirs = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            dirs.extend(current.take());
            section = name;
            if section != "Icon Theme" {
                current = Some(Dir {
                    path: section.to_owned(),
                    size: 0,
                    scalable: false,
                });
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if section == "Icon Theme" {
            match key {
                "Inherits" => {
                    index.inherits = value.split(',').map(str::to_owned).collect();
                }
                "Directories" | "ScaledDirectories" => {
                    listed.extend(value.split(',').filter(|d| !d.is_empty()));
                }
                _ => {}
            }
        } else if let Some(dir) = &mut current {
            match key {
                "Size" => {
                    let size = value.parse().unwrap_or(0);
                    dir.size = dir.size.max(size);
                }
                "Scale" => {
                    let scale: u32 = value.parse().unwrap_or(1);
                    dir.size = dir.size.saturating_mul(scale.max(1));
                }
                "Type" => dir.scalable = value == "Scalable",
                _ => {}
            }
        }
    }
    dirs.extend(current.take());
    index.dirs = dirs
        .into_iter()
        .filter(|d| listed.contains(d.path.as_str()))
        .collect();
    index
}

/// What a file looked like when it was read: any edit or replacement
/// changes it.
type Stamp = (Option<SystemTime>, u64, u64);
/// Parsed `index.theme` files by path.
type Parsed = Mutex<HashMap<PathBuf, (Stamp, Arc<Index>)>>;

/// `index.theme` at `path`, parsed once for as long as the file stays the
/// same: themes are large, and every icon looks through several.
fn read_index(path: &Path) -> Option<Arc<Index>> {
    static PARSED: OnceLock<Parsed> = OnceLock::new();
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.modified().ok(), meta.len(), meta.ino());
    let parsed = PARSED.get_or_init(Mutex::default);
    if let Some((seen, index)) = parsed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        && *seen == stamp
    {
        return Some(Arc::clone(index));
    }
    let index = Arc::new(parse_index(&std::fs::read_to_string(path).ok()?));
    parsed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_path_buf(), (stamp, Arc::clone(&index)));
    Some(index)
}

/// Prefer vectors, then the smallest bitmap that is large enough, then the
/// largest one there is.
fn rank(dir: &Dir, size: u32) -> (u8, u32) {
    if dir.scalable {
        (0, u32::MAX - dir.size)
    } else if dir.size >= size {
        (1, dir.size)
    } else {
        (2, u32::MAX - dir.size)
    }
}

/// Where to look for icons.
#[derive(Debug, Clone, Default)]
pub struct Theme {
    /// Directories that contain themes (`.../icons`).
    pub roots: Vec<PathBuf>,
    /// Theme names to try, most preferred first.
    pub names: Vec<String>,
    /// Flat directories tried last (`/usr/share/pixmaps`).
    pub flat: Vec<PathBuf>,
}

impl Theme {
    /// The running user's icon theme.
    pub fn current() -> Self {
        let data = xdg::data_dirs();
        let mut roots: Vec<PathBuf> = xdg::home().map(|h| h.join(".icons")).into_iter().collect();
        roots.extend(data.iter().map(|d| d.join("icons")));
        let flat = data.iter().map(|d| d.join("pixmaps")).collect();
        let configured = xdg::config_home()
            .and_then(|c| std::fs::read_to_string(c.join("gtk-3.0/settings.ini")).ok())
            .and_then(|text| {
                text.lines().find_map(|l| {
                    let (key, value) = l.split_once('=')?;
                    (key.trim() == "gtk-icon-theme-name").then(|| value.trim().to_owned())
                })
            });
        Self {
            roots,
            names: configured
                .into_iter()
                .chain(FALLBACKS.iter().map(|s| (*s).to_owned()))
                .collect(),
            flat,
        }
    }

    fn index(&self, name: &str) -> Option<Arc<Index>> {
        self.roots
            .iter()
            .find_map(|root| read_index(&root.join(name).join("index.theme")))
    }

    fn in_theme(&self, theme: &str, index: &Index, icon: &str, size: u32) -> Option<PathBuf> {
        let mut dirs: Vec<&Dir> = index.dirs.iter().collect();
        dirs.sort_by_key(|d| rank(d, size));
        dirs.iter().find_map(|dir| {
            self.roots.iter().find_map(|root| {
                let base = root.join(theme).join(&dir.path);
                ["svg", "png"]
                    .iter()
                    .map(|ext| base.join(format!("{icon}.{ext}")))
                    .find(|path| path.is_file())
            })
        })
    }

    /// The file for `icon` (a theme name or an absolute path) best suited to
    /// `size` physical pixels. Blocking.
    pub fn lookup(&self, icon: &str, size: u32) -> Option<PathBuf> {
        if icon.starts_with('/') {
            return Path::new(icon).is_file().then(|| PathBuf::from(icon));
        }
        // Names never reach outside the theme directories.
        if icon.is_empty() || icon.contains('/') {
            return None;
        }
        // Some entries wrongly carry an extension.
        let icon = icon
            .strip_suffix(".png")
            .or_else(|| icon.strip_suffix(".svg"))
            .unwrap_or(icon);
        let mut queue: Vec<String> = self.names.clone();
        let mut visited = HashSet::new();
        let mut next = 0;
        while let Some(theme) = queue.get(next).cloned() {
            next += 1;
            if !visited.insert(theme.clone()) {
                continue;
            }
            let Some(index) = self.index(&theme) else {
                continue;
            };
            if let Some(path) = self.in_theme(&theme, &index, icon, size) {
                return Some(path);
            }
            // Parents come before the remaining fallbacks.
            let at = next.min(queue.len());
            for (offset, parent) in index.inherits.iter().enumerate() {
                queue.insert(at + offset, parent.clone());
            }
        }
        self.flat.iter().find_map(|dir| {
            ["svg", "png"]
                .iter()
                .map(|ext| dir.join(format!("{icon}.{ext}")))
                .find(|path| path.is_file())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    fn theme(root: &Path, name: &str, inherits: &str, dirs: &[(&str, u32, &str)]) {
        let base = root.join(name);
        std::fs::create_dir_all(&base).expect("dir");
        let list: Vec<&str> = dirs.iter().map(|d| d.0).collect();
        let mut index = format!(
            "[Icon Theme]\nInherits={inherits}\nDirectories={}\n",
            list.join(",")
        );
        for (path, size, kind) in dirs {
            writeln!(index, "[{path}]\nSize={size}\nType={kind}").expect("string");
        }
        std::fs::write(base.join("index.theme"), index).expect("index");
    }

    fn file(root: &Path, relative: &str) -> PathBuf {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, b"x").expect("file");
        path
    }

    #[test]
    fn prefers_configured_theme_then_parents_then_size() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        theme(root, "mine", "parent", &[("32x32/apps", 32, "Fixed")]);
        theme(
            root,
            "parent",
            "",
            &[("64x64/apps", 64, "Fixed"), ("16x16/apps", 16, "Fixed")],
        );
        theme(root, "hicolor", "", &[("scalable/apps", 48, "Scalable")]);
        let mine = file(root, "mine/32x32/apps/own.png");
        let large = file(root, "parent/64x64/apps/inherited.png");
        file(root, "parent/16x16/apps/inherited.png");
        let vector = file(root, "hicolor/scalable/apps/generic.svg");
        let flat = file(root, "pixmaps/loose.png");
        let lookup = Theme {
            roots: vec![root.to_path_buf()],
            names: vec!["mine".to_owned(), "hicolor".to_owned()],
            flat: vec![root.join("pixmaps")],
        };
        assert_eq!(lookup.lookup("own", 48), Some(mine));
        assert_eq!(lookup.lookup("inherited", 48), Some(large));
        assert_eq!(lookup.lookup("generic", 48), Some(vector));
        assert_eq!(lookup.lookup("loose.png", 48), Some(flat.clone()));
        assert_eq!(lookup.lookup("missing", 48), None);
        assert_eq!(lookup.lookup("../loose", 48), None);
        let absolute = flat.to_string_lossy().into_owned();
        assert_eq!(lookup.lookup(&absolute, 48), Some(flat));
    }

    #[test]
    fn an_edited_index_is_read_again() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        theme(root, "mine", "", &[("32x32/apps", 32, "Fixed")]);
        let small = file(root, "mine/32x32/apps/app.png");
        let large = file(root, "mine/128x128/apps/app.png");
        let lookup = Theme {
            roots: vec![root.to_path_buf()],
            names: vec!["mine".to_owned()],
            flat: Vec::new(),
        };
        assert_eq!(lookup.lookup("app", 128), Some(small.clone()));
        assert_eq!(lookup.lookup("app", 128), Some(small));
        theme(
            root,
            "mine",
            "",
            &[("32x32/apps", 32, "Fixed"), ("128x128/apps", 128, "Fixed")],
        );
        assert_eq!(lookup.lookup("app", 128), Some(large));
    }
}
