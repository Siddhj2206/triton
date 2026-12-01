//! Which application opens what, and which start with the session: the
//! freedesktop `mimeapps.list` and autostart files.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::apps::{self, App};
use crate::files;

const GROUP: &str = "[Default Applications]";

/// A kind of thing GNOME Settings lets one choose an application for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Web,
    Mail,
    Calendar,
    Music,
    Video,
    Photos,
    Text,
    Files,
}

impl Kind {
    pub const ALL: [Self; 8] = [
        Self::Web,
        Self::Mail,
        Self::Calendar,
        Self::Music,
        Self::Video,
        Self::Photos,
        Self::Text,
        Self::Files,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Web => "Web",
            Self::Mail => "Mail",
            Self::Calendar => "Calendar",
            Self::Music => "Music",
            Self::Video => "Video",
            Self::Photos => "Photos",
            Self::Text => "Text files",
            Self::Files => "Folders",
        }
    }

    /// The content types it covers; the first says which applications qualify.
    const fn types(self) -> &'static [&'static str] {
        match self {
            Self::Web => &[
                "x-scheme-handler/http",
                "x-scheme-handler/https",
                "text/html",
                "application/xhtml+xml",
            ],
            Self::Mail => &["x-scheme-handler/mailto"],
            Self::Calendar => &["text/calendar"],
            Self::Music => &[
                "audio/mpeg",
                "audio/flac",
                "audio/mp4",
                "audio/x-vorbis+ogg",
                "audio/x-wav",
            ],
            Self::Video => &["video/mp4", "video/x-matroska", "video/webm", "video/mpeg"],
            Self::Photos => &[
                "image/jpeg",
                "image/png",
                "image/gif",
                "image/webp",
                "image/tiff",
            ],
            Self::Text => &["text/plain"],
            Self::Files => &["inode/directory"],
        }
    }

    /// The applications that can be chosen.
    pub fn candidates(self, apps: &[App]) -> Vec<&App> {
        apps.iter()
            .filter(|app| app.mime_types.iter().any(|t| t == self.types()[0]))
            .collect()
    }
}

/// The desktop id a list file gives `mime`.
fn listed(text: &str, mime: &str) -> Option<String> {
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == GROUP;
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == mime
        {
            let first = value.split(';').map(str::trim).find(|v| !v.is_empty())?;
            return Some(first.trim_end_matches(".desktop").to_owned());
        }
    }
    None
}

/// The application chosen for `kind`, by the first of `lists` that says.
pub fn chosen(kind: Kind, lists: &[PathBuf]) -> Option<String> {
    let mime = kind.types()[0];
    lists
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .find_map(|text| listed(&text, mime))
}

/// Where choices are looked up, the user's own first.
pub fn lists(config_home: &Path, data_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut lists = vec![
        config_home.join("niri-mimeapps.list"),
        config_home.join("mimeapps.list"),
        PathBuf::from("/etc/xdg/mimeapps.list"),
    ];
    for dir in data_dirs {
        lists.push(dir.join("applications/niri-mimeapps.list"));
        lists.push(dir.join("applications/mimeapps.list"));
    }
    lists
}

/// `text` with `app` as the default for each of `mimes`, the rest kept.
fn with_default(text: &str, mimes: &[&str], app: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let start = match lines.iter().position(|l| l.trim() == GROUP) {
        Some(at) => at + 1,
        None => {
            lines.push(GROUP.to_owned());
            lines.len()
        }
    };
    for mime in mimes {
        let end = lines[start..]
            .iter()
            .position(|l| l.trim_start().starts_with('['))
            .map_or(lines.len(), |n| start + n);
        let line = format!("{mime}={app}.desktop");
        let held = lines[start..end]
            .iter()
            .position(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == *mime));
        match held {
            Some(at) => lines[start + at] = line,
            None => lines.insert(start, line),
        }
    }
    lines.join("\n") + "\n"
}

fn read_or_empty(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err),
    }
}

/// Make `app` the default for `kind`, in the user's `mimeapps.list`, or in
/// `niri-mimeapps.list` when that one already decides it: it is read first, and
/// a choice written under it would change nothing.
pub fn choose(config_home: &Path, kind: Kind, app: &App) -> io::Result<()> {
    let desktop = config_home.join("niri-mimeapps.list");
    let decides = read_or_empty(&desktop)?;
    let (path, text) = if listed(&decides, kind.types()[0]).is_some() {
        (desktop, decides)
    } else {
        let path = config_home.join("mimeapps.list");
        let text = read_or_empty(&path)?;
        (path, text)
    };
    // Its main type, and whatever else of the kind it says it opens.
    let mimes: Vec<&str> = kind
        .types()
        .iter()
        .enumerate()
        .filter(|(i, t)| *i == 0 || app.mime_types.iter().any(|m| m == *t))
        .map(|(_, t)| *t)
        .collect();
    files::write(&path, &with_default(&text, &mimes, &app.id))
}

/// An application that starts when the user signs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autostart {
    /// The file's name without `.desktop`.
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

fn key(line: &str) -> Option<(&str, &str)> {
    line.split_once('=').map(|(k, v)| (k.trim(), v.trim()))
}

fn autostart_entry(id: &str, text: &str) -> Autostart {
    let main: Vec<&str> = text
        .lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .collect();
    let get = |wanted| {
        main.iter()
            .filter_map(|l| key(l))
            .find(|(k, _)| *k == wanted)
            .map(|(_, v)| v)
    };
    Autostart {
        id: id.to_owned(),
        name: get("Name").unwrap_or(id).to_owned(),
        enabled: get("Hidden") != Some("true") && get("X-GNOME-Autostart-enabled") != Some("false"),
    }
}

/// The user's own autostart entries, by name.
pub fn autostart(config_home: &Path) -> Vec<Autostart> {
    let Ok(read) = fs::read_dir(config_home.join("autostart")) else {
        return Vec::new();
    };
    let mut found: Vec<Autostart> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_suffix(".desktop")?;
            let text = fs::read_to_string(entry.path()).ok()?;
            Some(autostart_entry(id, &text))
        })
        .collect();
    found.sort_by_key(|a| a.name.to_lowercase());
    found
}

fn autostart_path(config_home: &Path, id: &str) -> PathBuf {
    config_home.join("autostart").join(format!("{id}.desktop"))
}

fn with_enabled(text: &str, on: bool) -> String {
    let mut out = Vec::new();
    for line in text.lines() {
        let switch =
            key(line).is_some_and(|(k, _)| k == "Hidden" || k == "X-GNOME-Autostart-enabled");
        if !switch {
            out.push(line.to_owned());
        }
        if line.trim() == "[Desktop Entry]" && !on {
            out.push("Hidden=true".to_owned());
        }
    }
    out.join("\n") + "\n"
}

pub fn set_autostart(config_home: &Path, id: &str, on: bool) -> io::Result<()> {
    let path = autostart_path(config_home, id);
    let text = fs::read_to_string(&path)?;
    files::write(&path, &with_enabled(&text, on))
}

pub fn remove_autostart(config_home: &Path, id: &str) -> io::Result<()> {
    fs::remove_file(autostart_path(config_home, id))
}

/// Start `app` at sign-in: its desktop file, copied.
pub fn add_autostart(config_home: &Path, data_dirs: &[PathBuf], app: &App) -> io::Result<()> {
    let source = data_dirs
        .iter()
        .map(|dir| dir.join("applications").join(format!("{}.desktop", app.id)))
        .find_map(|path| fs::read_to_string(path).ok());
    // An entry from a subdirectory has no file of its id; write one.
    let text = source.unwrap_or_else(|| {
        let exec: Vec<String> = app.exec.iter().map(|a| apps::quote_exec(a)).collect();
        format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={}\n",
            app.name,
            exec.join(" ")
        )
    });
    files::write(
        &autostart_path(config_home, &app.id),
        &with_enabled(&text, true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_replaces_only_its_own_lines() {
        let held = "[Added Associations]\ntext/plain=a.desktop\n\n[Default Applications]\ntext/plain=a.desktop\nimage/png=b.desktop\n";
        let new = with_default(held, &["text/plain", "text/html"], "c");
        assert_eq!(listed(&new, "text/plain").as_deref(), Some("c"));
        assert_eq!(listed(&new, "text/html").as_deref(), Some("c"));
        assert_eq!(listed(&new, "image/png").as_deref(), Some("b"));
        assert!(new.starts_with("[Added Associations]\ntext/plain=a.desktop\n"));
        assert_eq!(
            listed(&with_default("", &["text/plain"], "c"), "text/plain").as_deref(),
            Some("c")
        );
    }

    #[test]
    fn a_choice_goes_where_it_is_read_first() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path();
        let app = |id: &str| App {
            id: id.to_owned(),
            ..App::default()
        };
        choose(home, Kind::Web, &app("a")).expect("choose");
        let lists = lists(home, &[]);
        assert_eq!(chosen(Kind::Web, &lists).as_deref(), Some("a"));
        let mime = Kind::Web.types()[0];
        fs::write(
            home.join("niri-mimeapps.list"),
            format!("[Default Applications]\n{mime}=b.desktop\n"),
        )
        .expect("write");
        choose(home, Kind::Web, &app("c")).expect("choose");
        assert_eq!(chosen(Kind::Web, &lists).as_deref(), Some("c"));
    }

    #[test]
    fn autostart_is_added_switched_and_removed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = App {
            id: "foot".to_owned(),
            name: "Foot".to_owned(),
            exec: vec!["foot".to_owned()],
            ..App::default()
        };
        add_autostart(dir.path(), &[], &app).expect("add");
        assert!(autostart(dir.path())[0].enabled);
        set_autostart(dir.path(), "foot", false).expect("off");
        assert!(!autostart(dir.path())[0].enabled);
        set_autostart(dir.path(), "foot", true).expect("on");
        assert!(autostart(dir.path())[0].enabled);
        remove_autostart(dir.path(), "foot").expect("remove");
        assert!(autostart(dir.path()).is_empty());
    }
}
