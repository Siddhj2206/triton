//! Shell domain state, events, and backend mode definitions.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::locale::Locales;
use crate::niri::layout;
use crate::notice_apps::NoticeApps;
use serde::{Deserialize, Serialize};
use triton_design::color::{Scheme, Variant};
use triton_engine::OutputInfo;
use triton_kit::Theme;

use crate::weather::WeatherPrefs;
use triton_services::SystemState;
use triton_services::apps::{self, App};
use triton_services::defaults::{Autostart, Kind};

use crate::displays::{self, Display};
use crate::history::LaunchHistory;
use crate::ipc::{IpcCommand, IpcResponse, PanelCommand};
use crate::keyboard;
use crate::locker::LockerEvent;
use crate::media::Media;
use crate::niri::input;
use crate::niri::shortcuts;
use crate::notifications::Inbox;
use crate::osd::{OsdPayload, OsdState};
use crate::panel::{Panel, PanelKind};
use crate::pictures::Pictures;
use crate::prefs::{Accent, Prefs, SuspendAfter};
use crate::schedule::Schedule;
use crate::themes::Installed;
use crate::wallpaper::{BRIGHT_BACKDROP_THRESHOLD, WallpaperImage};
use crate::wallpaper_library::{self, Folder};

/// Name of the fake dev backend's one output.
pub(crate) const FAKE_OUTPUT: &str = "eDP-1";

/// Selects whether the daemon runs against the safe fake dev backend or live
/// system integrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendMode {
    /// Safe dev backend with synthetic outputs, workspaces, window title, and
    /// status state. Never reads or writes host `~/.config/niri` or invokes
    /// host `gsettings`.
    #[default]
    Fake,
    /// Live system integrations (niri IPC, owned niri config, `gsettings`).
    RealServices,
}

impl BackendMode {
    /// Human-readable identifier used in status snapshots and logs.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fake => "fake",
            Self::RealServices => "real-services",
        }
    }
}

/// Top bar presentation mode (design spec: Autohide, Pinned, Hidden).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum BarMode {
    #[default]
    Autohide,
    Pinned,
    Hidden,
}

/// Declarative surface roles reconciled per connected output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SurfaceRole {
    /// Per-output background wallpaper surface (`Layer::Background`).
    Background,
    /// Per-output top bar surface (`Layer::Top`).
    Bar,
    /// Single focused-output OSD overlay (`Layer::Overlay`).
    Osd,
    /// Notification toasts (`Layer::Overlay`).
    Toasts,
    /// The card after a screenshot (`Layer::Overlay`).
    Screenshot,
    /// The windows of a workspace, under its number in the Bar.
    Preview,
    /// Alt+Tab.
    Switcher,
    /// The lock screen. The shell never mounts it: `triton lock` is its own
    /// process, and the role is how headless snapshots ask for it.
    Lock,
    /// The login screen, `triton greeter`: a process of its own, like the lock.
    Greeter,
    /// The Settings window, an ordinary toplevel.
    Settings,
    /// The System Monitor window, another.
    Monitor,
    /// A modal panel (`Layer::Overlay`).
    Panel(PanelKind),
    /// What hangs from the bar (Quick Settings, notifications, background
    /// apps, readings, the centre panel): one surface they share, so one
    /// can turn into another.
    Popout,
    /// A screen's number and name while the Displays page is up.
    DisplayLabel,
}

/// The namespace of [`SurfaceRole::Popout`].
pub const POPOUT_NAMESPACE: &str = "triton-popout";

impl SurfaceRole {
    /// Wayland layer-shell namespace matching `layer-rules.kdl` conventions.
    pub const fn namespace(self) -> &'static str {
        match self {
            Self::Background => "triton-wallpaper",
            Self::Bar => "triton-bar",
            Self::Osd => "triton-osd",
            Self::Toasts => "triton-toasts",
            Self::Screenshot => "triton-screenshot",
            Self::Preview => "triton-preview",
            Self::Switcher => "triton-switcher",
            Self::Lock => "triton-lock",
            Self::Greeter => "triton-greeter",
            Self::Settings => crate::settings::APP_ID,
            Self::Monitor => crate::system_monitor::APP_ID,
            Self::Panel(kind) => kind.namespace(),
            Self::Popout => POPOUT_NAMESPACE,
            Self::DisplayLabel => "triton-display-label",
        }
    }

    /// Short role identifier for status snapshots.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Bar => "bar",
            Self::Osd => "osd",
            Self::Toasts => "toasts",
            Self::Screenshot => "screenshot",
            Self::Preview => "preview",
            Self::Switcher => "switcher",
            Self::Lock => "lock",
            Self::Greeter => "greeter",
            Self::Settings => "settings",
            Self::Monitor => "monitor",
            Self::Panel(kind) => kind.as_str(),
            Self::Popout => "popout",
            Self::DisplayLabel => "display-label",
        }
    }
}

/// Stable `Copy` key identifying a connected Wayland output within `TritonShell`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputKey(pub u32);

/// Workspace summary displayed by the Bar and updated via niri IPC (#15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: u64,
    pub idx: u8,
    pub name: Option<String>,
    pub output: String,
    pub is_active: bool,
    pub is_focused: bool,
    pub is_urgent: bool,
    pub active_window_id: Option<u64>,
}

/// Which of the machine's readings the bar shows, as dux-shell's system
/// monitor widget offers them. Processor and memory use at first, as Sid has
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarStats {
    pub cpu: bool,
    pub cpu_temp: bool,
    pub memory: bool,
    pub gpu: bool,
    pub network: bool,
    pub disk: bool,
}

impl Default for BarStats {
    fn default() -> Self {
        Self {
            cpu: true,
            cpu_temp: false,
            memory: true,
            gpu: false,
            network: false,
            disk: false,
        }
    }
}

impl BarStats {
    pub const fn any(self) -> bool {
        self.cpu || self.cpu_temp || self.memory || self.gpu || self.network || self.disk
    }
}

/// Focused window summary displayed by the Bar and used for fullscreen timing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusedWindow {
    pub id: u64,
    pub title: String,
    pub app_id: Option<String>,
    /// Its tile, in logical pixels rounded up.
    pub tile: (u32, u32),
    pub output: Option<String>,
}

impl FocusedWindow {
    /// Whether it is fullscreen: niri says nothing of that, so its tile
    /// covering the whole of its output stands in (a fullscreen tile ignores
    /// the struts; a maximised column only covers it when nothing reserves
    /// room). The output's size is the one Wayland reports now.
    pub fn fills(&self, outputs: &[OutputInfo]) -> bool {
        let Some(size) = self
            .output
            .as_deref()
            .and_then(|name| outputs.iter().find(|o| o.name == name))
            .and_then(|o| o.logical_size)
        else {
            return false;
        };
        self.tile.0 + 1 >= size.0 && self.tile.1 + 1 >= size.1
    }
}

#[cfg(test)]
mod fills_tests {
    use super::*;

    #[test]
    fn fullscreen_is_judged_against_the_output_as_it_is_now() {
        let video = FocusedWindow {
            id: 1,
            title: String::new(),
            app_id: None,
            tile: (960, 540),
            output: Some("eDP-1".to_owned()),
        };
        // At 100% a 960x540 tile is a window; at 200% it is the whole screen.
        assert!(!video.fills(&[OutputInfo::new("eDP-1", (1920, 1080))]));
        assert!(video.fills(&[OutputInfo::new("eDP-1", (960, 540))]));
        assert!(
            !video.fills(&[OutputInfo::new("DP-1", (960, 540))]),
            "another screen"
        );
        // Turned: the logical size swaps.
        let turned = FocusedWindow {
            tile: (540, 960),
            ..video
        };
        assert!(turned.fills(&[OutputInfo::new("eDP-1", (540, 960))]));
    }
}

/// An open window, for the launcher and switcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app_id: Option<String>,
    pub workspace_id: Option<u64>,
    pub is_focused: bool,
    pub is_urgent: bool,
    pub is_floating: bool,
    /// Tiled, or floating where the bar goes.
    #[serde(default)]
    pub covers_bar: bool,
    /// Monotonic focus time for most-recently-used order; opaque otherwise.
    pub focused_at: u128,
}

/// Something is capturing the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenCast {
    pub stream_id: u64,
    pub session_id: u64,
    /// niri can only end the casts that go through `PipeWire`.
    pub stoppable: bool,
}

/// Which link the status pill draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkGlyph {
    Wifi,
    Wired,
    Offline,
}

/// What the Bar status pill and bell show, derived from [`ShellState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusSummary {
    /// `None` when no network service answers.
    pub network: Option<NetworkGlyph>,
    /// `(percent, muted)`; `None` without an audio service.
    pub volume: Option<(u8, bool)>,
    pub battery_percent: Option<u8>,
    pub charging: bool,
    /// The application using the microphone, and whether it is muted.
    pub mic: Option<(String, bool)>,
    pub unread_notifications: u32,
    pub do_not_disturb: bool,
}

/// Per-output wallpaper paths and adaptive Mica luminance state (#18).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WallpaperState {
    pub per_output: BTreeMap<String, PathBuf>,
    pub default_path: Option<PathBuf>,
    /// Mean relative luminance (`0.0..=1.0`) of the wallpaper active on the
    /// focused output; values `> BRIGHT_BACKDROP_THRESHOLD` trigger adaptive
    /// Mica alpha.
    pub mean_luminance: f32,
    /// Decoded pixels of the wallpaper active on the focused output, shared
    /// with #19 `material-colors` extraction (`image.data.rgba`).
    pub active_image: Option<Arc<WallpaperImage>>,
}

impl WallpaperState {
    /// Returns the active wallpaper path for `output`, falling back to `default_path`.
    pub fn path_for(&self, output: &str) -> Option<&PathBuf> {
        self.per_output.get(output).or(self.default_path.as_ref())
    }

    /// Returns `true` when the active wallpaper exceeds the bright-backdrop
    /// threshold (`BRIGHT_BACKDROP_THRESHOLD`).
    pub fn is_bright_backdrop(&self) -> bool {
        self.mean_luminance > BRIGHT_BACKDROP_THRESHOLD
    }
}

/// Screens set up one way, to go back to `before` unless kept.
#[derive(Debug, Clone)]
pub struct DisplayTrial {
    pub before: Vec<Display>,
    pub wanted: Vec<Display>,
    pub since: Instant,
}

#[derive(Debug, Clone)]
pub struct DisplayCheck {
    pub wanted: Vec<Display>,
    /// The config has had time to load; the next report is the answer.
    pub due: bool,
}

/// Complete domain state owned by [`crate::TritonShell`].
#[derive(Debug, Clone)]
pub struct ShellState {
    /// The wall clock: the system's, or a fixed one in tests.
    pub clock: crate::clock::Clock,
    /// Where on the bar each popout was last opened from: the output and
    /// the middle of what was pressed. A popout hangs under it.
    pub anchors: std::collections::HashMap<PanelKind, (String, f32)>,
    /// The reading the stats popout shows and sorts by.
    pub stats_device: crate::monitor::Device,
    /// The program picked in the stats popout's list.
    pub stats_selected: Option<u32>,
    pub backend: BackendMode,
    pub outputs: Vec<OutputInfo>,
    pub focused_output: Option<String>,
    pub bar_mode: BarMode,
    pub last_visible_bar_mode: BarMode,
    pub workspaces: Vec<WorkspaceInfo>,
    /// All windows, most recently focused first.
    pub windows: Vec<WindowInfo>,
    pub focused_window: Option<FocusedWindow>,
    pub overview_open: bool,
    /// Screen captures in progress, as niri reports them.
    pub casts: Vec<ScreenCast>,
    /// The card for the screenshot just taken.
    /// The workspace preview, while it shows or leaves.
    pub preview: Option<crate::preview::Preview>,
    /// The window switcher, while it is up or leaving.
    pub switcher: Option<crate::switcher::Switcher>,
    pub screenshot: Option<crate::screenshot::Shot>,
    /// What the wallpaper picker offers.
    pub wallpapers: Folder,
    /// Installed applications, sorted by name.
    pub apps: Arc<Vec<App>>,
    /// Command prefix that runs a program in a terminal.
    pub terminal: Option<Vec<String>>,
    /// The application each clipboard entry was copied from, by entry.
    pub(crate) clip_sources: HashMap<u64, String>,
    pub(crate) history: LaunchHistory,
    /// Everything the system services report.
    pub system: SystemState,
    pub osd: Option<OsdState>,
    /// The one open (or leaving) panel.
    pub panel: Option<Panel>,
    pub inbox: Inbox,
    pub media: Media,
    pub pictures: Pictures,
    pub wallpaper: WallpaperState,
    pub theme: Theme,
    /// The built-in screen does not follow the accelerometer.
    pub rotation_lock: bool,
    pub reduce_motion: bool,
    /// Show what the keys of a keyboard surface do.
    pub key_hints: bool,
    /// Which of the machine's readings the bar shows.
    pub bar_stats: BarStats,
    /// What the bar holds, and where.
    pub bar_layout: crate::bar_layout::BarLayout,
    /// The tiles Quick Settings shows, and their order.
    pub qs_tiles: crate::panel::quick_settings::Tiles,
    /// The last two minutes of them, for the graphs.
    pub monitor: crate::monitor::History,
    /// Where the theme's colours come from.
    pub accent: Accent,
    /// How long the pointer rests at the top edge before the Bar shows.
    pub reveal_delay: Duration,
    pub suspend: SuspendAfter,
    pub dim_after: u32,
    pub blank_after: u32,
    pub lid_suspends: bool,
    pub theme_schedule: Schedule,
    /// The cursor niri draws, theme and size.
    pub cursor: (String, u8),
    pub icon_theme: Option<String>,
    /// The themes there are to choose from.
    pub(crate) themes: Installed,
    /// Whether night light was left on; the compositor forgets.
    pub night_light_wanted: bool,
    /// Nothing dims, locks or suspends for being idle, until turned off or
    /// for a while (Caffeinate).
    pub keep_awake: crate::prefs::Timed,
    /// Caffeinate holds the lid's suspend off too.
    pub keep_awake_lid: bool,
    /// The preset Caffeinate was last turned on for, in minutes, so its
    /// picker can show it while that time runs.
    pub keep_awake_chosen: Option<u32>,
    /// When Do Not Disturb ends by itself (Unix seconds), if it does.
    pub dnd_until: Option<i64>,
    /// The preset Do Not Disturb was last turned on for, shown while it runs.
    pub dnd_chosen: Option<crate::notifications::card::DndFor>,
    pub night_schedule: Schedule,
    pub night_temperature: u32,
    pub auto_lock: bool,
    pub lock_delay: u32,
    pub lock_on_suspend: bool,
    pub lock_notifications: bool,
    /// Old trash and temporary files deleted by themselves.
    pub purge: crate::housekeeping::Purge,
    /// Each screen's colour profile, by connector.
    pub color_profiles: std::collections::BTreeMap<String, std::path::PathBuf>,
    /// The display profiles installed: where, what each is called, and
    /// whether it carries a calibration.
    pub icc_profiles: Vec<(std::path::PathBuf, String, bool)>,
    /// The volume may go past 100 %.
    pub over_amplify: bool,
    /// The middle button pastes what is selected, as GNOME's setting says.
    pub middle_paste: bool,
    /// GNOME's accessibility settings, as last read or set.
    pub a11y: crate::accessibility::A11y,
    /// Power saver while the battery is low.
    pub low_battery_saver: bool,
    /// Which event sounds play.
    pub sounds: crate::sounds::Sounds,
    /// Minutes idle on the lock screen before the screens go off.
    pub locked_off: crate::prefs::SuspendAfter,
    /// The Settings page last open.
    pub settings_page: crate::settings::Page,
    /// Who has notified, and what they may do.
    pub notice_apps: NoticeApps,
    /// niri's layout and Triton's window rules.
    pub window_layout: layout::Layout,
    /// The application chosen for each kind, by desktop id.
    pub default_apps: Vec<(Kind, Option<String>)>,
    pub autostart: Vec<Autostart>,
    /// The Settings window, while it is open.
    pub settings: Option<crate::settings::State>,
    /// The System Monitor window, while it is open.
    pub system_monitor: Option<crate::system_monitor::State>,
    /// The binds of the user's own niri files.
    pub niri_binds: shortcuts::Config,
    /// What the user changed about the shortcuts.
    pub bind_changes: shortcuts::Changes,
    /// niri's input settings, and the system's layout behind them.
    pub input: input::Input,
    pub system_layout: keyboard::System,
    /// The layouts niri has loaded, by name, and the one in use.
    pub layouts: Vec<String>,
    pub layout: usize,
    /// The screens, as niri last reported them.
    pub displays: Vec<Display>,
    /// A display change waiting to be kept.
    pub display_trial: Option<DisplayTrial>,
    /// A kept change still to be compared with what niri does.
    pub display_check: Option<DisplayCheck>,
    /// How each set of screens was last arranged.
    pub display_profiles: crate::display_profiles::Profiles,
    /// The screens last seen connected, by their `output` names.
    pub display_set: Option<Vec<String>>,
    pub twelve_hour: bool,
    /// The calendar's first column, 0 for Sunday.
    pub week_start: u8,
    pub weather: WeatherPrefs,
    /// The locale measures in Fahrenheit and miles.
    pub imperial: bool,
    pub auto_zone: bool,
    /// The time zones to choose from.
    pub(crate) zones: Vec<String>,
    /// The pictures offered for the account.
    pub(crate) faces: Vec<PathBuf>,
    pub(crate) locales: Locales,
    /// The alert sounds to choose from, and the one chosen.
    pub(crate) alerts: Vec<(String, PathBuf)>,
    pub(crate) alert: Option<PathBuf>,
}

impl ShellState {
    /// The sensor turns the built-in screen: there is one and the rotation is
    /// not locked. Its orientation is then not a choice (GNOME greys it out).
    pub fn auto_rotating(&self) -> bool {
        self.system.orientation.is_some() && !self.rotation_lock
    }

    /// The loudest the volume goes, in percent.
    pub fn max_volume(&self) -> u8 {
        if self.over_amplify {
            crate::prefs::AMPLIFIED
        } else {
            100
        }
    }

    fn empty(backend: BackendMode) -> Self {
        Self {
            clock: crate::clock::Clock::system(),
            anchors: std::collections::HashMap::new(),
            stats_device: crate::monitor::Device::Cpu,
            stats_selected: None,
            backend,
            outputs: Vec::new(),
            focused_output: None,
            bar_mode: BarMode::Autohide,
            last_visible_bar_mode: BarMode::Autohide,
            workspaces: Vec::new(),
            windows: Vec::new(),
            focused_window: None,
            overview_open: false,
            casts: Vec::new(),
            preview: None,
            switcher: None,
            screenshot: None,
            wallpapers: match backend {
                BackendMode::Fake => wallpaper_library::samples(),
                BackendMode::RealServices => Folder::default(),
            },
            apps: Arc::new(Vec::new()),
            terminal: None,
            clip_sources: HashMap::new(),
            history: LaunchHistory::default(),
            system: SystemState::default(),
            osd: None,
            panel: None,
            inbox: Inbox::default(),
            media: Media::default(),
            pictures: Pictures::default(),
            wallpaper: WallpaperState::default(),
            theme: Theme::dark(),
            rotation_lock: false,
            reduce_motion: false,
            key_hints: true,
            bar_stats: BarStats::default(),
            bar_layout: crate::bar_layout::BarLayout::default(),
            qs_tiles: crate::panel::quick_settings::Tiles::default(),
            monitor: crate::monitor::History::default(),
            accent: Accent::Wallpaper,
            reveal_delay: Prefs::default().reveal_delay,
            suspend: SuspendAfter::default(),
            dim_after: 4,
            blank_after: 5,
            lid_suspends: true,
            theme_schedule: Schedule::Off,
            cursor: ("default".to_owned(), 24),
            icon_theme: None,
            themes: Installed::default(),
            night_light_wanted: false,
            keep_awake: crate::prefs::Timed::Off,
            keep_awake_lid: false,
            keep_awake_chosen: None,
            dnd_chosen: None,
            dnd_until: None,
            night_schedule: Schedule::Off,
            night_temperature: 2700,
            auto_lock: true,
            lock_delay: 0,
            lock_on_suspend: true,
            lock_notifications: true,
            purge: crate::housekeeping::Purge::default(),
            color_profiles: std::collections::BTreeMap::new(),
            icc_profiles: Vec::new(),
            over_amplify: false,
            middle_paste: true,
            a11y: crate::accessibility::A11y::default(),
            low_battery_saver: true,
            sounds: crate::sounds::Sounds::default(),
            locked_off: crate::prefs::SuspendAfter {
                battery: 5,
                mains: 1,
            },
            settings_page: crate::settings::Page::Appearance,
            notice_apps: NoticeApps::default(),
            window_layout: layout::Layout::default(),
            default_apps: Vec::new(),
            autostart: Vec::new(),
            settings: None,
            system_monitor: None,
            displays: if backend == BackendMode::Fake {
                displays::fake()
            } else {
                Vec::new()
            },
            display_trial: None,
            display_profiles: crate::display_profiles::Profiles::default(),
            display_set: None,
            niri_binds: shortcuts::Config::default(),
            bind_changes: shortcuts::Changes::default(),
            input: input::Input::default(),
            system_layout: keyboard::System::default(),
            layouts: Vec::new(),
            layout: 0,
            display_check: None,
            twelve_hour: false,
            week_start: 1,
            weather: WeatherPrefs::default(),
            imperial: false,
            auto_zone: false,
            zones: Vec::new(),
            faces: Vec::new(),
            locales: Locales::default(),
            alerts: Vec::new(),
            alert: None,
        }
    }

    /// Safe fake dev backend state with a synthetic output, workspaces, windows,
    /// apps and hardware. Never touches host config or services.
    pub fn fake_dev() -> Self {
        let output_name = FAKE_OUTPUT.to_owned();
        let outputs = vec![OutputInfo::new(output_name.clone(), (1920, 1080))];
        let workspaces = (1..=4_u8)
            .map(|idx| WorkspaceInfo {
                id: u64::from(idx),
                idx,
                name: None,
                output: output_name.clone(),
                is_active: idx == 1,
                is_focused: idx == 1,
                is_urgent: false,
                active_window_id: (idx <= 2).then_some(u64::from(idx) * 10),
            })
            .collect();
        let focused_window = Some(FocusedWindow {
            id: 10,
            title: "Triton — Dev Session".to_owned(),
            app_id: Some("triton.dev".to_owned()),
            tile: (0, 0),
            output: Some(output_name.clone()),
        });
        let window = |id: u64, title: &str, app_id: &str, workspace| WindowInfo {
            id,
            title: title.to_owned(),
            app_id: Some(app_id.to_owned()),
            workspace_id: Some(workspace),
            is_focused: id == 10,
            is_urgent: false,
            is_floating: false,
            covers_bar: true,
            focused_at: u128::from(100 - id),
        };
        Self {
            focused_output: Some(output_name),
            outputs,
            workspaces,
            windows: vec![
                window(10, "Triton — Dev Session", "triton.dev", 1),
                window(20, "Inbox — Mail", "org.gnome.Geary", 2),
            ],
            focused_window,
            apps: Arc::new(apps::fake()),
            terminal: Some(vec!["ghostty".to_owned(), "-e".to_owned()]),
            system: triton_services::fake::state(),
            ..Self::empty(BackendMode::Fake)
        }
        .with_media_synced()
        .with_pretend_place()
    }

    /// The pretend forecast's place, as though it had been chosen.
    fn with_pretend_place(mut self) -> Self {
        self.weather.place = self.system.weather.as_ref().map(|w| w.place.clone());
        self
    }

    fn with_media_synced(mut self) -> Self {
        self.media.sync(&self.system.media, Instant::now());
        self
    }

    /// Live-services initial state: everything is empty until Wayland, niri and
    /// the services report.
    pub fn real_services() -> Self {
        Self::empty(BackendMode::RealServices)
    }

    /// Construct initial state for `backend`.
    pub fn for_backend(backend: BackendMode) -> Self {
        match backend {
            BackendMode::Fake => Self::fake_dev(),
            BackendMode::RealServices => Self::real_services(),
        }
    }

    /// The Bar's view of the system.
    pub fn status(&self) -> StatusSummary {
        let network = &self.system.network;
        let audio = &self.system.audio;
        let battery = self.system.power.battery;
        StatusSummary {
            network: network.available.then(|| {
                if network.wired_connected {
                    NetworkGlyph::Wired
                } else if network.online() {
                    NetworkGlyph::Wifi
                } else {
                    NetworkGlyph::Offline
                }
            }),
            volume: audio.available.then_some((audio.volume, audio.muted)),
            battery_percent: battery.map(|b| b.percent),
            charging: battery.is_some_and(|b| b.charging),
            mic: audio.mic_app.clone().map(|app| (app, audio.mic_muted)),
            unread_notifications: self.inbox.unread(),
            do_not_disturb: self.inbox.dnd,
        }
    }

    /// Set the bar mode, remembering the last visible mode for `Hidden` toggle.
    pub fn set_bar_mode(&mut self, mode: BarMode) {
        if mode != BarMode::Hidden {
            self.last_visible_bar_mode = mode;
        }
        self.bar_mode = mode;
    }

    /// Toggle between `BarMode::Hidden` and the last visible mode (`Super+B`).
    pub fn toggle_bar_hidden(&mut self) -> BarMode {
        if self.bar_mode == BarMode::Hidden {
            let restored = match self.last_visible_bar_mode {
                BarMode::Hidden => BarMode::Autohide,
                other => other,
            };
            self.bar_mode = restored;
        } else {
            self.last_visible_bar_mode = self.bar_mode;
            self.bar_mode = BarMode::Hidden;
        }
        self.bar_mode
    }

    /// Returns the name of the currently focused output, falling back to the
    /// first connected output if none is explicitly focused.
    pub fn target_output_name(&self) -> Option<&str> {
        if let Some(ref focused) = self.focused_output
            && self.outputs.iter().any(|o| o.name == *focused)
        {
            return Some(focused.as_str());
        }
        self.outputs.first().map(|o| o.name.as_str())
    }
}

/// Summary of one reconciled surface in [`ShellStatusSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceSummary {
    pub role: String,
    pub output: String,
    pub namespace: String,
}

/// Serializable daemon status returned by `triton msg status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellStatusSnapshot {
    pub backend: String,
    pub outputs: Vec<String>,
    pub focused_output: Option<String>,
    pub bar_mode: BarMode,
    pub variant: String,
    pub reduce_motion: bool,
    pub osd_active: bool,
    pub active_surfaces: Vec<SurfaceSummary>,
    pub wallpaper: Option<String>,
    pub mean_luminance: f32,
    pub bright_backdrop: bool,
    pub workspace_count: usize,
    pub focused_window_title: Option<String>,
}

/// External typed events delivered into `TritonShell` via
/// `triton_engine::EventSender<ShellEvent>`.
#[derive(Debug)]
pub enum ShellEvent {
    /// Structured IPC command from `triton msg` with a one-shot reply channel.
    Ipc {
        command: IpcCommand,
        reply: mpsc::Sender<IpcResponse>,
    },
    /// One of Triton's own settings files was written.
    PrefsEdited,
    /// niri read its configuration again.
    NiriConfigLoaded,
    /// niri could not read its configuration again, and keeps the old one.
    NiriConfigFailed,
    /// What `niri validate` says is wrong with the configuration.
    NiriRefused(String),
    /// The niri event stream went; what the shell knows of niri may be old
    /// until [`Self::NiriBack`].
    NiriLost,
    /// The niri event stream is back after [`Self::NiriLost`], starting from
    /// a full snapshot.
    NiriBack,
    /// Something a background thread could not write down.
    NotSaved(&'static str),
    /// The writer thread ran a job.
    Written(crate::writer::Written),
    /// niri's files as the writer's job `job` read them.
    NiriRead {
        job: u64,
        files: Box<crate::niri::NiriFiles>,
    },
    /// The installed languages were listed for the Region page.
    LocalesRead(Box<crate::locale::Locales>),
    /// Change the top bar presentation mode.
    SetBarMode(BarMode),
    /// Toggle bar visibility (`Hidden` <-> last visible mode).
    ToggleBarHidden,
    /// Show or update the OSD pill on `output` (or the focused output if `None`).
    ShowOsd {
        payload: OsdPayload,
        output: Option<String>,
    },
    /// Dismiss the active OSD pill immediately.
    HideOsd,
    /// Request a wallpaper change globally or for a specific output.
    SetWallpaper {
        path: PathBuf,
        output: Option<String>,
    },
    /// A wallpaper finished decoding on the worker thread; `image` carries the
    /// GPU-ready RGBA8 pixels and derived metrics, shared with #19.
    WallpaperReady { image: Arc<WallpaperImage> },
    /// A wallpaper decode failed on the worker thread; affected outputs keep
    /// their previous wallpaper.
    WallpaperFailed { path: PathBuf, error: String },
    /// Apply a theme update (scheme, variant, and/or adaptive Mica luminance).
    ApplyTheme {
        scheme: Option<Box<Scheme>>,
        variant: Option<Variant>,
        mean_luminance: Option<f32>,
    },
    /// Toggle or set reduced-motion accessibility mode.
    SetReduceMotion(bool),
    /// niri reported how the screens are set up.
    Displays(Vec<Display>),
    /// Focused output changed (from niri IPC #15).
    FocusedOutputChanged(Option<String>),
    /// Workspace list updated (from niri IPC #15).
    WorkspacesUpdated(Vec<WorkspaceInfo>),
    /// Focused window updated (from niri IPC #15).
    FocusedWindowChanged(Option<FocusedWindow>),
    /// Window list updated (from niri IPC).
    WindowsUpdated(Vec<WindowInfo>),
    /// The keyboard layouts niri holds, and the one in use.
    KeyboardLayout { names: Vec<String>, current: usize },
    /// The lock screen process reported in.
    Locker(LockerEvent),
    /// niri's overview opened or closed.
    OverviewChanged(bool),
    /// A folder was listed for the wallpaper picker.
    WallpapersScanned(Folder),
    /// The screen captures in progress changed.
    CastsChanged(Vec<ScreenCast>),
    /// niri captured a screenshot; `None` when it was only copied.
    ScreenshotTaken(Option<PathBuf>),
    /// The size of a saved screenshot was read.
    ScreenshotRead {
        path: PathBuf,
        details: crate::screenshot::ShotDetails,
    },
    /// A system service reported something.
    Service(triton_services::Event),
    /// Open, close, or toggle a panel on `output` (or the focused output if
    /// `None`).
    Panel {
        kind: PanelKind,
        action: PanelCommand,
        output: Option<String>,
    },
    /// The installed applications were read.
    AppsScanned {
        apps: Vec<App>,
        terminal: Option<Vec<String>>,
    },
    /// A picture finished decoding on a worker thread.
    PictureReady(crate::pictures::Decoded),
    /// What GNOME's middle-click paste setting holds, read off the UI thread.
    MiddlePaste(bool),
    /// GNOME's accessibility settings, read.
    A11yRead(crate::accessibility::A11y),
    /// Shut down the daemon cleanly.
    Quit,
}

/// Helper to format a [`Variant`] as a wire-friendly lowercase string.
pub const fn variant_as_str(variant: Variant) -> &'static str {
    match variant {
        Variant::Dark => "dark",
        Variant::Light => "light",
    }
}
