//! Event sounds, looked up in the sound theme GNOME's settings name as the
//! freedesktop sound theme specification says, and played with `pw-play`.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tracing::{debug, warn};

use crate::gsettings;
use crate::model::SoundSource;

const EXTENSIONS: [&str; 3] = ["oga", "ogg", "wav"];

/// The themes `dir`'s theme inherits, from its `index.theme`.
fn inherits(dir: &Path) -> Vec<String> {
    let index = std::fs::read_to_string(dir.join("index.theme")).unwrap_or_default();
    index
        .lines()
        .find_map(|l| l.strip_prefix("Inherits="))
        .map(|list| {
            list.split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The file for the first of `names` found in `theme`, searching `roots`
/// (`…/sounds`) through the themes it inherits, then freedesktop's.
pub(crate) fn find(names: &[String], theme: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut themes = vec![theme.to_owned()];
    let mut seen = Vec::new();
    while let Some(theme) = themes.pop() {
        if seen.contains(&theme) {
            continue;
        }
        for name in names {
            for root in roots {
                let dir = root.join(&theme);
                for sub in ["stereo", "."] {
                    for ext in EXTENSIONS {
                        let file = dir.join(sub).join(format!("{name}.{ext}"));
                        if file.is_file() {
                            return Some(file);
                        }
                    }
                }
            }
        }
        let mut parents: Vec<String> = roots
            .iter()
            .flat_map(|root| inherits(&root.join(&theme)))
            .collect();
        if parents.is_empty() && theme != "freedesktop" {
            parents.push("freedesktop".to_owned());
        }
        seen.push(theme);
        // Searched in order: the first parent is popped first.
        parents.reverse();
        themes.extend(parents);
    }
    None
}

/// Where sound themes live, the user's first.
fn roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = crate::xdg::data_home()
        .into_iter()
        .map(|d| d.join("sounds"))
        .collect();
    let dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    roots.extend(dirs.split(':').map(|d| Path::new(d).join("sounds")));
    roots
}

/// The sound theme GNOME's settings name.
async fn theme() -> String {
    // Pick up changes from other settings clients without polling while idle.
    static CACHE: tokio::sync::Mutex<Option<(std::time::Instant, String)>> =
        tokio::sync::Mutex::const_new(None);
    let mut cache = CACHE.lock().await;
    if let Some((at, name)) = &*cache
        && at.elapsed() < std::time::Duration::from_secs(30)
    {
        return name.clone();
    }
    let name = gsettings::get("org.gnome.desktop.sound", "theme-name")
        .await
        .map(|t| t.trim_matches('\'').to_owned())
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "freedesktop".to_owned());
    *cache = Some((std::time::Instant::now(), name.clone()));
    name
}

/// Play `sound` at `volume` percent; nothing waits for it to end.
pub(crate) async fn play(sound: SoundSource, volume: u8) {
    let file = match sound {
        SoundSource::File(file) => file,
        SoundSource::Theme(names) => {
            let theme = theme().await;
            let found = tokio::task::spawn_blocking(move || find(&names, &theme, &roots())).await;
            let Ok(Some(file)) = found else {
                debug!("no sound for it in the theme");
                return;
            };
            file
        }
    };
    let volume = f32::from(volume.min(100)) / 100.0;
    if let Err(err) = player(
        &file,
        &["--media-role", "Event", "--volume", &format!("{volume:.2}")],
    ) {
        warn!(%err,"cannot play a sound");
    }
}

fn player(file: &Path, args: &[&str]) -> std::io::Result<()> {
    let mut child = tokio::process::Command::new("pw-play")
        .args(args)
        .arg(file)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    tokio::spawn(async move { child.wait().await });
    Ok(())
}

pub(crate) async fn test_speaker(position: &str) -> std::io::Result<()> {
    let channel = match position {
        "mono" => "MONO",
        "front-left" => "FL",
        "front-right" => "FR",
        "front-center" => "FC",
        "lfe" => "LFE",
        "rear-left" => "RL",
        "rear-right" => "RR",
        "rear-center" => "RC",
        "side-left" => "SL",
        "side-right" => "SR",
        "front-left-of-center" => "FLC",
        "front-right-of-center" => "FRC",
        "top-center" => "TC",
        "top-front-left" => "TFL",
        "top-front-right" => "TFR",
        "top-front-center" => "TFC",
        "top-rear-left" => "TRL",
        "top-rear-right" => "TRR",
        "top-rear-center" => "TRC",
        _ => return Err(std::io::Error::other("unknown speaker position")),
    };
    let names = [
        format!("audio-channel-{position}"),
        "audio-test-signal".to_owned(),
    ];
    let theme = theme().await;
    let file = tokio::task::spawn_blocking(move || find(&names, &theme, &roots()))
        .await?
        .ok_or_else(|| std::io::Error::other("missing speaker test sound"))?;
    player(&file, &["--media-role", "Test", "--channel-map", channel])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: PathBuf) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, b"").expect("file");
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_theme_falls_back_through_what_it_inherits_to_freedesktop() {
        let user = tempfile::tempdir().expect("tempdir");
        let system = tempfile::tempdir().expect("tempdir");
        let roots = [user.path().to_owned(), system.path().to_owned()];
        touch(system.path().join("freedesktop/stereo/power-plug.oga"));
        touch(system.path().join("freedesktop/stereo/message.oga"));
        touch(system.path().join("freedesktop/stereo/dialog-warning.oga"));
        std::fs::create_dir_all(user.path().join("__custom")).expect("dir");
        std::fs::write(
            user.path().join("__custom/index.theme"),
            "[Sound Theme]\nInherits=freedesktop\n",
        )
        .expect("index");
        touch(user.path().join("__custom/message-new-instant.ogg"));

        assert_eq!(
            find(
                &names(&["message-new-instant", "message"]),
                "__custom",
                &roots
            ),
            Some(user.path().join("__custom/./message-new-instant.ogg"))
        );
        assert_eq!(
            find(&names(&["power-plug"]), "__custom", &roots),
            Some(system.path().join("freedesktop/stereo/power-plug.oga"))
        );
        // A theme that names no parent still ends at freedesktop.
        assert_eq!(
            find(&names(&["battery-low", "dialog-warning"]), "gone", &roots),
            Some(system.path().join("freedesktop/stereo/dialog-warning.oga"))
        );
        assert_eq!(find(&names(&["power-unplug"]), "gone", &roots), None);
    }
}
