//! Event sounds: a new notification, the charger, a volume key, a low
//! battery (dux-shell's `AudioSoundCommands.qml`). The shell decides which
//! sound and whether; the services look it up in the sound theme and play it
//! at the alert volume.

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
    pub const fn names(self) -> &'static [&'static str] {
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
