//! The alert sound programs play, chosen as GNOME does: a custom sound theme
//! holding a link to the chosen file.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ALERTS: &str = "/usr/share/sounds/gnome/default/alerts";
const THEME: &str = "__custom";
const NAMES: [&str; 2] = ["bell-terminal.ogg", "bell-window-system.ogg"];

/// The alert sounds installed, by name.
pub fn installed() -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = fs::read_dir(ALERTS)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let stem = path.file_stem()?.to_str()?;
            let mut name = stem.to_owned();
            name.get_mut(..1)?.make_ascii_uppercase();
            Some((name, path))
        })
        .collect();
    found.sort();
    found
}

fn theme_dir(data_home: &Path) -> PathBuf {
    data_home.join("sounds").join(THEME)
}

/// The sound chosen; `None` for none.
pub fn chosen(data_home: &Path) -> Option<PathBuf> {
    fs::read_link(theme_dir(data_home).join(NAMES[0])).ok()
}

/// Make `sound` the alert, or silence it.
pub fn choose(data_home: &Path, sound: Option<&Path>) -> io::Result<()> {
    let dir = theme_dir(data_home);
    fs::create_dir_all(&dir)?;
    triton_services::files::write(
        &dir.join("index.theme"),
        "[Sound Theme]\nName=Custom\nInherits=freedesktop\nDirectories=.\n",
    )?;
    for name in NAMES {
        let link = dir.join(name);
        match fs::remove_file(&link) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
        if let Some(sound) = sound {
            symlink(sound, link)?;
        }
    }
    Ok(())
}

fn run(program: &'static str, args: Vec<String>) {
    let spawned = std::thread::Builder::new()
        .name("triton-alert".to_owned())
        .spawn(move || {
            let status = Command::new(program)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .and_then(|mut child| child.wait());
            if let Err(err) = status {
                tracing::warn!(%err, program, "could not run");
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "no thread for the alert sound");
    }
}

/// Tell GNOME's settings, and let the user hear it.
pub fn announce(sound: Option<&Path>) {
    let set = |key: &str, value: &str| {
        let args = ["set", "org.gnome.desktop.sound", key, value];
        run("gsettings", args.map(str::to_owned).to_vec());
    };
    set(
        "event-sounds",
        if sound.is_some() { "true" } else { "false" },
    );
    if let Some(sound) = sound {
        set("theme-name", THEME);
        run("pw-play", vec![sound.display().to_string()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_links_to_the_chosen_sound_or_to_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sound = Path::new("/usr/share/sounds/x.ogg");
        assert_eq!(chosen(dir.path()), None);
        choose(dir.path(), Some(sound)).expect("choose");
        assert_eq!(chosen(dir.path()).as_deref(), Some(sound));
        choose(dir.path(), None).expect("silence");
        assert_eq!(chosen(dir.path()), None);
    }
}
