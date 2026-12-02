//! The installed cursor and icon themes, and making other programs use one.

use std::path::{Path, PathBuf};

use tracing::warn;
use triton_services::xdg;

use crate::fs_util::atomic_write;

pub const CURSOR_SIZES: [u8; 4] = [24, 32, 48, 64];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub cursors: Vec<String>,
    pub icons: Vec<String>,
}

fn roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = xdg::home().map(|h| h.join(".icons")).into_iter().collect();
    roots.extend(xdg::data_dirs().iter().map(|d| d.join("icons")));
    roots
}

impl Installed {
    /// Blocking, but only a directory listing or two.
    pub fn read() -> Self {
        Self::under(&roots())
    }

    fn under(roots: &[PathBuf]) -> Self {
        let mut found = Self::default();
        for dir in roots
            .iter()
            .filter_map(|root| std::fs::read_dir(root).ok())
            .flat_map(|dir| dir.flatten())
        {
            let name = dir.file_name().to_string_lossy().into_owned();
            // `default` names another theme; `hicolor` is everyone's fallback.
            if matches!(name.as_str(), "default" | "hicolor" | "locolor") {
                continue;
            }
            if dir.path().join("cursors").is_dir() {
                found.cursors.push(name.clone());
            }
            let index = std::fs::read_to_string(dir.path().join("index.theme"));
            if index.is_ok_and(|text| is_icon_theme(&text)) {
                found.icons.push(name);
            }
        }
        for list in [&mut found.cursors, &mut found.icons] {
            list.sort();
            list.dedup();
        }
        found
    }
}

fn is_icon_theme(index: &str) -> bool {
    let key = |name: &str| {
        index.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == name).then(|| value.trim())
        })
    };
    key("Hidden") != Some("true") && key("Directories").is_some_and(|d| !d.is_empty())
}

/// What GNOME's interface settings hold for `key`, unquoted. Blocking: call
/// it off the UI thread.
pub fn get_gsettings(key: &str) -> Option<String> {
    get_gsettings_key("org.gnome.desktop.interface", key)
}

/// A key of any GNOME schema, quotes taken off. Blocking: call it off the
/// UI thread.
#[expect(clippy::disallowed_methods, reason = "called off the UI thread")]
pub fn get_gsettings_key(schema: &str, key: &str) -> Option<String> {
    let output = std::process::Command::new("gsettings")
        .args(["get", schema, key])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    Some(text.trim().trim_matches('\'').to_owned())
}

/// Set a key of any GNOME schema, off the UI thread.
pub fn set_gsettings_key(schema: &'static str, key: &'static str, value: String) {
    crate::run::detached(
        "triton-gsettings",
        "gsettings",
        ["set", schema, key, &value],
    );
}

/// Tell GNOME's settings, which GTK programs follow. Off the UI thread.
pub fn set_gsettings(key: &'static str, value: String) {
    let args = ["set", "org.gnome.desktop.interface", key, &value];
    crate::run::detached("triton-gsettings", "gsettings", args);
}

/// `text` with `[Settings]`'s `key` set to `value`.
fn with_key(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key}={value}");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let is_key = |l: &String| l.split_once('=').is_some_and(|(k, _)| k.trim() == key);
    if let Some(held) = lines.iter_mut().find(|l| is_key(l)) {
        *held = line;
    } else {
        let at = lines.iter().position(|l| l.trim() == "[Settings]");
        let at = at.map_or_else(
            || {
                lines.push("[Settings]".to_owned());
                lines.len()
            },
            |i| i + 1,
        );
        lines.insert(at, line);
    }
    lines.join("\n") + "\n"
}

/// Set the icon theme in GTK's own files, which Triton's icons also follow.
/// `false` when one of them could not be written.
pub fn write_gtk_icon_theme(config: &Path, name: &str) -> bool {
    let mut written = true;
    for version in ["gtk-3.0", "gtk-4.0"] {
        let path = config.join(version).join("settings.ini");
        let held = std::fs::read_to_string(&path).unwrap_or_default();
        let new = with_key(&held, "gtk-icon-theme-name", name);
        if let Err((_, path, err)) = atomic_write(&path, &new, "settings.ini") {
            warn!(%err, path = %path.display(), "failed to set the icon theme");
            written = false;
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_are_told_apart_and_the_ini_keeps_its_other_lines() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("Ink/cursors")).expect("dir");
        std::fs::create_dir_all(dir.path().join("Paper")).expect("dir");
        std::fs::write(
            dir.path().join("Paper/index.theme"),
            "[Icon Theme]\nDirectories=16x16\n",
        )
        .expect("write");
        let found = Installed::under(&[dir.path().to_path_buf()]);
        assert_eq!(
            (found.cursors, found.icons),
            (vec!["Ink".to_owned()], vec!["Paper".to_owned()])
        );
        let ini = with_key(
            "[Settings]\ngtk-font-name=Sans\n",
            "gtk-icon-theme-name",
            "Paper",
        );
        assert_eq!(
            ini,
            "[Settings]\ngtk-icon-theme-name=Paper\ngtk-font-name=Sans\n"
        );
        assert_eq!(
            with_key(&ini, "gtk-icon-theme-name", "Ink")
                .matches("icon")
                .count(),
            1
        );
    }
}
