//! What the user chose in Settings and elsewhere, kept in
//! `triton/config.json`. Only the values the shell knows are written; unknown
//! keys are preserved as they are.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

mod document;
use serde_json::{Map, Value};
use tracing::warn;
use triton_design::color::{Color, Variant};

use crate::schedule::Schedule;
use crate::settings::Page;
use crate::state::{BarMode, BarStats};
use crate::util::fs_util;

/// Where the theme's colours come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Wallpaper,
    /// A scheme grown from this `0xRRGGBB`.
    Seed(u32),
}

/// The seed colours offered beside "From wallpaper".
pub const ACCENTS: [(&str, u32); 5] = [
    ("Planet", 0x2458C8),
    ("Hull", 0xD8DEE8),
    ("Rock", 0xC0552A),
    ("Shadow", 0x1B2A4A),
    ("Haze", 0x4FA3A5),
];

/// The reveal delays on offer, in milliseconds.
pub const REVEAL_DELAYS: [u64; 4] = [0, 120, 250, 500];

/// The idle times before suspending on offer, in minutes; 0 is never.
pub const SUSPEND_CHOICES: [u32; 4] = [0, 15, 30, 60];

/// The idle times before dimming and blanking on offer, in minutes.
pub const DIM_CHOICES: [u32; 4] = [0, 1, 2, 4];
pub const BLANK_CHOICES: [u32; 5] = [0, 2, 5, 10, 15];
/// Minutes idle on the lock screen before its screens go off; 0 leaves them to
/// the usual blanking.
pub const LOCKED_OFF_CHOICES: [u32; 5] = [0, 1, 2, 5, 10];

/// How long after the screen turns off it locks, in seconds, on offer.
pub const LOCK_DELAYS: [u32; 5] = [0, 30, 60, 120, 300];

/// The warmest and coolest night light, in kelvin.
pub const NIGHT_KELVIN: (u32, u32) = (1700, 4700);

/// How long idle before the machine suspends, in minutes; 0 is never.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuspendAfter {
    pub battery: u32,
    pub mains: u32,
}

impl Default for SuspendAfter {
    fn default() -> Self {
        Self {
            battery: 15,
            mains: 0,
        }
    }
}

pub(crate) fn seed_color(seed: u32) -> Color {
    let [_, r, g, b] = seed.to_be_bytes();
    Color::from_rgb8(r, g, b)
}

pub(crate) fn parse_accent(text: &str) -> Option<Accent> {
    if text == "wallpaper" {
        return Some(Accent::Wallpaper);
    }
    let hex = text.strip_prefix('#').filter(|h| h.len() == 6)?;
    u32::from_str_radix(hex, 16).ok().map(Accent::Seed)
}

fn accent_text(accent: Accent) -> String {
    match accent {
        Accent::Wallpaper => "wallpaper".to_owned(),
        Accent::Seed(seed) => format!("#{seed:06X}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    pub variant: Variant,
    pub accent: Accent,
    pub reduce_motion: bool,
    pub bar_mode: BarMode,
    pub reveal_delay: Duration,
    /// The strip that says what a keyboard surface's keys do.
    pub key_hints: bool,
    pub bar_stats: BarStats,
    /// What the bar holds, and where.
    pub bar_layout: crate::surfaces::bar_layout::BarLayout,
    /// The tiles Quick Settings shows, and their order.
    pub qs_tiles: crate::surfaces::panel::quick_settings::Tiles,
    pub suspend: SuspendAfter,
    /// Minutes idle before dimming, and before locking with the screens off.
    pub dim_after: u32,
    pub blank_after: u32,
    pub lid_suspends: bool,
    /// The built-in screen keeps its turn whichever way the machine is held.
    pub rotation_lock: bool,
    /// Power saver while the battery is low, as GNOME's Automatic Power Saver.
    pub low_battery_saver: bool,
    /// Screens off this soon once locked, on battery and plugged in, as
    /// dux-shell's post-lock monitor timeout.
    pub locked_off: SuspendAfter,
    /// When light and dark swap by themselves.
    pub theme_schedule: Schedule,
    /// Whether night light was left on; the compositor forgets.
    pub night_light: bool,
    /// When night light is warm while it is on; `Times` is day between `from`
    /// and `to`. `Off` is warm around the clock.
    pub night_schedule: Schedule,
    pub night_temperature: u32,
    /// Lock after the screen turns off, and how long after, in seconds.
    pub auto_lock: bool,
    pub lock_delay: u32,
    pub lock_on_suspend: bool,
    pub lock_notifications: bool,
    /// Old trash and temporary files deleted by themselves.
    pub purge: crate::housekeeping::Purge,
    pub twelve_hour: bool,
    /// Keep the time zone where the machine is.
    pub auto_zone: bool,
    /// Let the volume go past 100 %, to [`AMPLIFIED`].
    pub over_amplify: bool,
    /// The Settings page last open, where Settings opens again, as GNOME's.
    pub settings_page: Page,
    /// Caffeinate, which outlasts a restart as dux-shell's keep awake does.
    pub keep_awake: Timed,
    /// Caffeinate also keeps the machine up with the lid closed.
    pub keep_awake_lid: bool,
    /// Which event sounds play.
    pub sounds: crate::sounds::Sounds,
}

/// Something on until turned off, or until a moment (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Timed {
    #[default]
    Off,
    On,
    Until(i64),
}

impl Timed {
    pub const fn on(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Off once `now` (Unix seconds) has reached its end.
    #[must_use]
    pub const fn at(self, now: i64) -> Self {
        match self {
            Self::Until(end) if end <= now => Self::Off,
            other => other,
        }
    }
}

/// The loudest volume over-amplification allows, in percent, as GNOME's.
pub const AMPLIFIED: u8 = 150;

impl Default for Prefs {
    fn default() -> Self {
        Self {
            variant: Variant::Dark,
            accent: Accent::Wallpaper,
            reduce_motion: false,
            bar_mode: BarMode::default(),
            reveal_delay: Duration::from_millis(REVEAL_DELAYS[1]),
            key_hints: true,
            bar_stats: BarStats::default(),
            bar_layout: crate::surfaces::bar_layout::BarLayout::default(),
            qs_tiles: crate::surfaces::panel::quick_settings::Tiles::default(),
            suspend: SuspendAfter::default(),
            dim_after: 4,
            blank_after: 5,
            lid_suspends: true,
            rotation_lock: false,
            low_battery_saver: true,
            locked_off: SuspendAfter {
                battery: 5,
                mains: 1,
            },
            theme_schedule: Schedule::Off,
            night_light: false,
            night_schedule: Schedule::Sun,
            night_temperature: 2700,
            auto_lock: true,
            lock_delay: 0,
            lock_on_suspend: true,
            lock_notifications: true,
            purge: crate::housekeeping::Purge::default(),
            twelve_hour: false,
            over_amplify: false,
            auto_zone: false,
            settings_page: Page::Appearance,
            keep_awake: Timed::Off,
            keep_awake_lid: false,
            sounds: crate::sounds::Sounds::default(),
        }
    }
}

fn json_val<'a>(root: &'a Map<String, Value>, section: &str, key: &str) -> Option<&'a Value> {
    root.get(section)?.as_object()?.get(key)
}

fn json_set(root: &mut Map<String, Value>, section: &str, key: &str, wanted: Value) {
    let entry = root
        .entry(section.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Some(obj) = entry.as_object_mut() {
        obj.insert(key.to_owned(), wanted);
    }
}

impl Prefs {
    /// What `path` holds, or `None` when it is there and cannot be read.
    pub fn reload(path: &Path) -> Option<Self> {
        read_json(path)
            .ok()
            .map(|maybe| maybe.map_or_else(Self::default, |map| Self::from_json_map(&map)))
    }

    /// What `path` holds over the defaults. A missing or broken file, or a
    /// value that makes no sense, leaves the default.
    pub fn load(path: &Path) -> Self {
        let Some(root) = read_json(path).ok().flatten() else {
            return Self::default();
        };
        Self::from_json_map(&root)
    }

    pub(crate) fn from_json_map(root: &Map<String, Value>) -> Self {
        use serde::Deserialize;
        document::Document::deserialize(&Value::Object(root.clone()))
            .unwrap_or_default()
            .into_prefs()
    }

    /// Write into `root` any keys that are not already present, used when
    /// migrating legacy KDL settings into an existing or new `config.json`.
    pub(crate) fn write_missing_to_map(&self, root: &mut Map<String, Value>) {
        document::Document::from(self).merge(root, None);
    }

    /// Write into `path` what differs from `held`, so that an edit made by hand
    /// to anything else survives. A file that does not parse is left alone.
    pub fn save(&self, held: &Self, path: &Path) -> io::Result<()> {
        let mut root = read_json(path)?.unwrap_or_default();
        if !root.contains_key("schema_version") {
            root.insert(
                "schema_version".to_owned(),
                Value::from(crate::migrate::CURRENT_VERSION),
            );
        }
        document::Document::from(self).merge(&mut root, Some(held));
        let mut text = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        text.push('\n');
        fs_util::atomic_write(path, &text, "prefs").map_err(|(_, _, err)| err)
    }
}

/// `Ok(None)` when there is no file; an error when it is not valid JSON object.
pub(crate) fn read_json(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let parsed: Value = serde_json::from_str(&text).map_err(|err| {
        warn!(path = %path.display(), %err, "config is not valid JSON");
        io::Error::new(io::ErrorKind::InvalidData, "config is not valid JSON")
    })?;
    match parsed {
        Value::Object(map) => Ok(Some(map)),
        _ => {
            warn!(path = %path.display(), "config JSON root is not an object");
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "config JSON root is not an object",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_choices_come_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("triton/config.json");
        assert_eq!(Prefs::load(&path), Prefs::default());
        let prefs = Prefs {
            suspend: SuspendAfter {
                battery: 30,
                mains: 60,
            },
            dim_after: 2,
            blank_after: 10,
            lid_suspends: false,
            rotation_lock: true,
            theme_schedule: Schedule::Times {
                from: 360,
                to: 1200,
            },
            variant: Variant::Light,
            accent: Accent::Seed(0xC0552A),
            reduce_motion: true,
            key_hints: false,
            bar_stats: BarStats {
                cpu: false,
                cpu_temp: true,
                memory: true,
                gpu: true,
                network: true,
                disk: false,
            },
            bar_mode: BarMode::Pinned,
            bar_layout: crate::surfaces::bar_layout::BarLayout::parse(
                "clock | status | workspaces",
            )
            .expect("a layout"),
            qs_tiles: crate::surfaces::panel::quick_settings::Tiles::parse("processor dark-mode"),
            reveal_delay: Duration::from_millis(250),
            night_light: true,
            night_schedule: Schedule::Times {
                from: 300,
                to: 1300,
            },
            night_temperature: 3500,
            auto_lock: false,
            lock_delay: 60,
            lock_on_suspend: false,
            lock_notifications: false,
            purge: crate::housekeeping::Purge {
                trash: true,
                temp: true,
                after_days: 7,
            },
            twelve_hour: true,
            auto_zone: true,
            over_amplify: true,
            settings_page: Page::Sound,
            keep_awake: Timed::Until(1_796_100_000),
            keep_awake_lid: true,
            sounds: crate::sounds::Sounds {
                notifications: false,
                volume: false,
                charger: false,
                low_battery: false,
            },
            low_battery_saver: false,
            locked_off: SuspendAfter {
                battery: 10,
                mains: 0,
            },
        };
        prefs.save(&Prefs::default(), &path).expect("save");
        assert_eq!(Prefs::load(&path), prefs);
        Prefs::default().save(&prefs, &path).expect("save again");
        assert_eq!(Prefs::load(&path), Prefs::default());
    }

    #[test]
    fn what_the_shell_does_not_know_is_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        let written = r#"{
  "appearance": {
    "mode": "light",
    "font": "Inter"
  },
  "extra": 1
}
"#;
        fs::write(&path, written).expect("write");
        let mut prefs = Prefs::load(&path);
        assert_eq!(prefs.variant, Variant::Light);
        // A hand edit made while the shell runs, then a choice in Settings.
        let edited_on_disk = r#"{
  "appearance": {
    "mode": "light",
    "font": "Inter"
  },
  "bar": {
    "mode": "pinned"
  },
  "extra": 1
}
"#;
        fs::write(&path, edited_on_disk).expect("edit");
        let held = prefs;
        prefs.variant = Variant::Dark;
        prefs.save(&held, &path).expect("save");
        let kept = fs::read_to_string(&path).expect("read");
        let parsed: Value = serde_json::from_str(&kept).expect("json");
        assert_eq!(parsed["appearance"]["font"], "Inter");
        assert_eq!(parsed["extra"], 1);
        assert_eq!(parsed["appearance"]["mode"], "dark");
        assert_eq!(parsed["bar"]["mode"], "pinned");
        let edited = Prefs {
            bar_mode: BarMode::Pinned,
            ..prefs
        };
        assert_eq!(Prefs::load(&path), edited, "{kept}");
    }

    fn held_light() -> Prefs {
        Prefs {
            variant: Variant::Light,
            ..Prefs::default()
        }
    }

    #[test]
    fn a_broken_file_is_not_overwritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(&path, "{\"appearance\": {").expect("write");
        assert_eq!(Prefs::load(&path), Prefs::default());
        assert!(Prefs::default().save(&held_light(), &path).is_err());
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "{\"appearance\": {"
        );
    }

    #[test]
    fn legacy_kdl_round_trips_all_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        let kdl_path = dir.path().join("config.kdl");
        let kdl = r##"
appearance {
    mode "light"
    accent "#C0552A"
    reduce-motion #true
    schedule "times"
    light-at 360
    dark-at 1200
}
displays {
    rotation-lock #true
}
bar {
    mode "pinned"
    reveal-delay 250
    key-hints #false
    layout "clock | status | workspaces"
    show-cpu #false
    show-cpu-temperature #true
    show-memory #true
    show-gpu #true
    show-network #true
    show-disk #false
}
quick-settings {
    tiles "processor dark-mode"
}
power {
    suspend-on-battery 30
    suspend-plugged-in 60
    screen-off-locked-on-battery 10
    screen-off-locked-plugged-in 0
    dim-after 2
    blank-after 10
    lid-close "nothing"
    saver-on-low-battery #false
}
display {
    night-light #true
    night-light-schedule "times"
    night-light-from 1300
    night-light-to 300
    night-light-temperature 3500
}
privacy {
    auto-lock #false
    lock-delay 60
    lock-on-suspend #false
    lock-notifications #false
    empty-trash #true
    delete-temp-files #true
    delete-after-days 7
}
clock {
    format "12h"
    auto-zone #true
}
sound {
    over-amplify #true
}
event-sounds {
    notifications #false
    volume-change #false
    charger #false
    low-battery #false
}
settings {
    page "sound"
}
awake {
    caffeinate "until"
    until 1796100000
    with-lid-closed #true
}
"##;
        fs::write(&kdl_path, kdl).expect("write");
        let loaded = crate::migrate::load_legacy_prefs_kdl(&kdl_path).expect("parse kdl");
        assert_eq!(loaded.variant, Variant::Light);
        assert_eq!(loaded.accent, Accent::Seed(0xC0552A));
        assert!(loaded.reduce_motion);
        assert!(loaded.rotation_lock);
        assert_eq!(loaded.bar_mode, BarMode::Pinned);
        assert_eq!(loaded.reveal_delay, Duration::from_millis(250));
        assert!(!loaded.key_hints);
        assert!(!loaded.bar_stats.cpu);
        assert!(loaded.bar_stats.cpu_temp);
        assert_eq!(
            loaded.suspend,
            SuspendAfter {
                battery: 30,
                mains: 60
            }
        );
        assert_eq!(
            loaded.locked_off,
            SuspendAfter {
                battery: 10,
                mains: 0
            }
        );
        assert_eq!(loaded.dim_after, 2);
        assert_eq!(loaded.blank_after, 10);
        assert!(!loaded.lid_suspends);
        assert!(!loaded.low_battery_saver);
        assert!(loaded.night_light);
        assert_eq!(loaded.night_temperature, 3500);
        assert!(!loaded.auto_lock);
        assert_eq!(loaded.lock_delay, 60);
        assert!(!loaded.lock_on_suspend);
        assert!(!loaded.lock_notifications);
        assert!(loaded.purge.trash);
        assert!(loaded.purge.temp);
        assert_eq!(loaded.purge.after_days, 7);
        assert!(loaded.twelve_hour);
        assert!(loaded.auto_zone);
        assert!(loaded.over_amplify);
        assert!(!loaded.sounds.notifications);
        assert!(!loaded.sounds.volume);
        assert!(!loaded.sounds.charger);
        assert!(!loaded.sounds.low_battery);
        assert_eq!(loaded.settings_page, Page::Sound);
        assert_eq!(loaded.keep_awake, Timed::Until(1_796_100_000));
        assert!(loaded.keep_awake_lid);
    }
}
