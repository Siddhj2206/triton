//! Event sounds: a new notification, the charger, a volume key, a low
//! battery (dux-shell's `AudioSoundCommands.qml`). Each is looked up in the
//! sound theme GNOME's settings name, as the freedesktop sound theme
//! specification says, and played with `pw-play` at the alert volume.

use std::path::{Path, PathBuf};

/// What a sound is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Notification,
    /// A critical notification.
    Urgent,
    PluggedIn,
    Unplugged,
    VolumeChange,
    LowBattery,
}

impl Sound {
    /// The sound theme names to try, the first found winning.
    const fn names(self) -> &'static [&'static str] {
        match self {
            Self::Notification => &["message-new-instant", "message", "bell"],
            Self::Urgent => &["dialog-warning", "message-new-instant", "bell"],
            Self::PluggedIn => &["power-plug"],
            Self::Unplugged => &["power-unplug"],
            Self::VolumeChange => &["audio-volume-change"],
            Self::LowBattery => &["battery-low", "dialog-warning"],
        }
    }
}

/// Which sounds play, each a switch on the Sound page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sounds {
    pub notifications: bool,
    pub volume: bool,
    pub charger: bool,
    pub low_battery: bool,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            notifications: true,
            volume: true,
            charger: true,
            low_battery: true,
        }
    }
}

impl Sounds {
    pub const fn allows(self, sound: Sound) -> bool {
        match sound {
            Sound::Notification | Sound::Urgent => self.notifications,
            Sound::VolumeChange => self.volume,
            Sound::PluggedIn | Sound::Unplugged => self.charger,
            Sound::LowBattery => self.low_battery,
        }
    }
}

const EXTENSIONS: [&str; 3] = ["oga", "ogg", "wav"];

/// The themes `theme` inherits, from its `index.theme`.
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

/// The file for `sound` in `theme`, searching `roots` (`…/sounds`) through the
/// themes it inherits, then freedesktop's.
pub fn find(sound: Sound, theme: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut themes = vec![theme.to_owned()];
    let mut seen = Vec::new();
    while let Some(theme) = themes.pop() {
        if seen.contains(&theme) {
            continue;
        }
        for name in sound.names() {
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
pub fn roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = triton_services::xdg::data_home()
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
fn theme() -> String {
    crate::themes::get_gsettings_key("org.gnome.desktop.sound", "theme-name")
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "freedesktop".to_owned())
}

/// Play `sound` at `volume` (percent), off the caller's thread.
pub fn play(sound: Sound, volume: u8) {
    let volume = f32::from(volume.min(100)) / 100.0;
    let spawned = std::thread::Builder::new()
        .name("triton-sound".to_owned())
        .spawn(move || {
            let Some(file) = find(sound, &theme(), &roots()) else {
                tracing::debug!(?sound, "no sound for it in the theme");
                return;
            };
            crate::run::detached(
                "triton-sound-play",
                "pw-play",
                [
                    "--media-role".to_owned(),
                    "Event".to_owned(),
                    "--volume".to_owned(),
                    format!("{volume:.2}"),
                    file.display().to_string(),
                ],
            );
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "no thread to play a sound on");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: PathBuf) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, b"").expect("file");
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
            find(Sound::Notification, "__custom", &roots),
            Some(user.path().join("__custom/./message-new-instant.ogg"))
        );
        assert_eq!(
            find(Sound::PluggedIn, "__custom", &roots),
            Some(system.path().join("freedesktop/stereo/power-plug.oga"))
        );
        // A theme that names no parent still ends at freedesktop.
        assert_eq!(
            find(Sound::LowBattery, "gone", &roots),
            Some(system.path().join("freedesktop/stereo/dialog-warning.oga"))
        );
        assert_eq!(find(Sound::Unplugged, "gone", &roots), None);
    }
}
