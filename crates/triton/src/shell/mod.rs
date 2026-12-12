//! `TritonShell`: single-process `ShellApp` host with declarative
//! `(SurfaceRole, OutputName)` surface reconciliation.
//!
//! This module holds the shell and its [`ShellApp`] face; the behaviour lives
//! beside it: `events` intake, `ipc` commands, `panels`, the `system`
//! services seam and `wallpaper`.

mod appearance;
mod apps;
mod attention;
mod caffeinate;
mod calendar;
mod color;
mod displays;
mod drives;
mod events;
mod input;
mod ipc;
mod jack;
mod lock;
mod media;
mod night;
mod notifications;
mod panels;
mod prefs;
mod preview;
mod privacy;
mod region;
mod rotation;
mod screenshot;
mod settings;
mod shortcuts;
mod switcher;
mod system;
mod system_monitor;
mod wallpaper;
mod weather;
mod wheel;
mod writes;

pub use apps::AppChoice;
pub use displays::REVERT_AFTER;
pub use privacy::Privacy;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use triton_design::color::Scheme;
use triton_engine::{
    AppCommand, Chord, Element, EventSender, ImageStore, Modifiers, OutputInfo, ShellApp,
    SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec, ViewContext, box_,
};
use triton_services::{Command, PowerProfile, ServiceHandle};

use crate::clock::Clock;
use crate::media::MediaMsg;
use crate::niri::ipc::{NiriAction, NiriActionSender};
use crate::prefs::Prefs;
use crate::session::locker::{self, LockerCommand};
use crate::settings::{self as prefs_window, SettingsMsg};
use crate::state::{
    BackendMode, OutputKey, ShellEvent, ShellState, ShellStatusSnapshot, SurfaceRole,
    SurfaceSummary, variant_as_str,
};
use crate::surfaces::bar::BarController;
use crate::surfaces::display_label;
use crate::surfaces::notifications::card::NotifyMsg;
use crate::surfaces::notifications::toasts;
use crate::surfaces::osd;
use crate::surfaces::panel::centre::CentreMsg;
use crate::surfaces::panel::keep_display::TrialMsg;
use crate::surfaces::panel::rename::RenameMsg;
use crate::surfaces::panel::stats::StatsMsg;
use crate::surfaces::panel::{
    self, PanelKind, auth::AuthMsg, clipboard::ClipMsg, launcher::LauncherMsg, power::PowerMsg,
    quick_settings::QsMessage, tray::TrayMsg, wallpapers::WallpaperMsg,
};
use crate::surfaces::preview::{self as peek, PreviewMsg};
use crate::surfaces::screenshot::{self as shot, ShotMsg};
use crate::surfaces::switcher::{self as switch, SwitcherMsg};
use crate::theme::pipeline::ThemeSyncConfig;
use crate::theme::wallpaper::{WallpaperSet, view_background};
use crate::timer::TimerTag;
use crate::util::history::LaunchHistory;

/// Copyable surface identifier combining a [`SurfaceRole`] with a stable
/// [`OutputKey`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceId {
    pub role: SurfaceRole,
    pub output: OutputKey,
}

/// UI interaction messages emitted by `triton-kit` widgets inside `TritonShell`.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellMessage {
    /// No-op placeholder message.
    None,
    /// User clicked a workspace pill in the Bar.
    FocusWorkspace(u64),
    /// The wheel over the Bar's workspaces, down being positive.
    ScrollWorkspaces(f32),
    /// The wheel over the Bar status pill, down being positive.
    ScrollVolume(f32),
    ScrollBrightness(f32),
    /// The middle button on the status pill.
    ToggleMute,
    /// User clicked the Bar status pill.
    StatusPillClicked,
    /// User clicked the Bar notification bell.
    NotificationBellClicked,
    /// User clicked the Bar launcher button.
    LauncherClicked,
    /// The pointer is at the very top of an output.
    BarEdge(OutputKey),
    /// User clicked the Bar's background apps button.
    TrayClicked,
    /// What opens a popout was pressed here: its output and its middle.
    Anchor(PanelKind, String, f32),
    /// The bar's readings, clicked.
    StatsClicked(crate::monitor::Device),
    /// The stop button of the screen sharing chip.
    StopSharing,
    /// The bar's keyboard layout, clicked.
    NextLayout,
    /// Interaction with the password prompt.
    Auth(AuthMsg),
    Trial(TrialMsg),
    Rename(RenameMsg),
    /// Interaction inside the System Monitor window.
    Monitor(crate::system_monitor::MonitorMsg),
    Stats(StatsMsg),
    /// Interaction with the screenshot card.
    Screenshot(ShotMsg),
    /// Click outside the open panel, or `Esc`.
    DismissPanel,
    /// `Esc` on a panel: back a step, else close.
    PanelBack,
    /// Interaction inside Quick Settings.
    QuickSettings(QsMessage),
    /// Interaction inside the launcher.
    Launcher(LauncherMsg),
    Clipboard(ClipMsg),
    Cheatsheet(crate::surfaces::panel::cheatsheet::CheatMsg),
    /// Interaction inside the background apps popover.
    Tray(TrayMsg),
    /// Interaction inside the wallpaper picker.
    Wallpapers(WallpaperMsg),
    /// The battery warning's button.
    PowerSaver,
    /// Interaction inside the power menu.
    Power(PowerMsg),
    /// Something done to a notification.
    Notify(NotifyMsg),
    /// Something done to a media player.
    Media(MediaMsg),
    Centre(CentreMsg),
    /// The pointer over the workspace numbers or their preview.
    Preview(PreviewMsg),
    /// Something done in the window switcher.
    Switcher(SwitcherMsg),
    /// Something done in the Settings window.
    Settings(SettingsMsg),
}

/// Where the shell keeps what outlasts it, each set by its own `set_*_file`,
/// which also reads what the file holds.
#[derive(Debug, Default)]
struct Files {
    /// The user's choices, and what the file last held.
    prefs: Option<(PathBuf, Prefs)>,
    /// Where Do Not Disturb is remembered, and what it last held.
    dnd: Option<(PathBuf, String)>,
    calendars: Option<PathBuf>,
    weather: Option<PathBuf>,
    /// Where the chosen wallpaper is remembered.
    wallpaper: Option<PathBuf>,
    color_profiles: Option<PathBuf>,
    /// What the lock screen reads about waiting notifications.
    lock_notes: Option<PathBuf>,
    /// Where a lock screen that holds the session says so.
    lock_pid: Option<PathBuf>,
}

#[derive(Debug)]
struct OutputRegistry {
    name_to_key: HashMap<String, OutputKey>,
    key_to_name: HashMap<OutputKey, String>,
    next_output_key: u32,
}

#[derive(Debug)]
struct RuntimeHandles {
    event_sender: Option<EventSender<ShellEvent>>,
    /// Decode pictures off the event loop, started with the first one.
    decoders: Option<crate::pictures::Decoders>,
    /// Set to stop the picker's thumbnails decoding once it is gone.
    shelf_stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Writes the shell's files off the event loop, once there is an event
    /// sender.
    writes: writes::Writes,
    /// Non-blocking niri action dispatch (set only under `--real-services`).
    niri_sink: Option<NiriActionSender>,
    /// Live system services (set only under `--real-services`).
    services: Option<ServiceHandle>,
    /// No machine behind the controls: the shell answers its own commands.
    simulated_services: bool,
}

#[derive(Debug)]
struct LockSession {
    /// How to start the lock screen, if this shell may.
    locker: Option<LockerCommand>,
    lock: locker::Watch,
    /// Full-screen dim veil shown while locking and faded out on unlock,
    /// matching the power menu's transition so locking never hard-cuts.
    lock_veil: bool,
}

/// Main Triton desktop shell application implementing [`ShellApp`].
#[derive(Debug)]
pub struct TritonShell {
    state: ShellState,
    bar: BarController,
    registry: OutputRegistry,
    wallpapers: WallpaperSet,
    runtime: RuntimeHandles,
    locking: LockSession,
    /// What was asked of the loop before it ran (a lock screen to retry),
    /// handed to it at the start.
    at_start: Vec<AppCommand<SurfaceId, TimerTag>>,
    /// What the light and dark schedule last said.
    was_day: Option<bool>,
    /// What no real service or niri took, and the sounds asked for, for
    /// tests and scripts. Bounded, so a long session never grows it.
    recorded: Recorder,
    /// Scroll left over from the Bar's wheel targets.
    wheels: wheel::Wheels,
    /// The notes the shell raises itself, and what each is about.
    own: notifications::OwnNotes,
    /// What idle dimming and the battery have asked of the power service.
    power: system::PowerWatch,
    /// What to show again if a change shown ahead of a service fails.
    predicted: system::Predicted,
    /// The files the shell keeps its state in, once told where.
    files: Files,
    /// The machine's readings, and its programs, are being read.
    watching: panels::Watching,
    /// What of the workspace preview is under the pointer.
    preview_hover: preview::Hover,
    /// Whether night light was last told to warm the screen.
    night_applied: bool,
    /// Deletes old trash and temporary files, in the real session.
    housekeeper: Option<crate::housekeeping::Housekeeper>,
    /// Where systemd waits to hear that the shell is up.
    notify_socket: Option<OsString>,
    /// How often to tell systemd's watchdog the loop runs.
    watchdog: Option<Duration>,
    /// Failures not yet put on screen.
    unsaid: Vec<&'static str>,
    /// Answers to a notification, held until there is a token to send first
    /// with which its application may come to the front.
    awaiting_token: HashMap<u64, (u32, Vec<Command>)>,
    /// Where the toast stack is, while there is one.
    toasts_output: Option<String>,
    /// niri reloaded its config, which drops the sensor's turn of the
    /// built-in screen: the next read of the screens turns it again.
    reorient: bool,
    calendar_links: Vec<String>,
    /// The choices as the writer last wrote them, which it writes the next
    /// ones over.
    prefs_saved: std::sync::Arc<std::sync::Mutex<Prefs>>,
    /// The colours to return to if a wallpaper preview is abandoned.
    before_preview: Option<Scheme>,
    /// The paused player's fade timer is running.
    fade_armed: bool,
    /// External desktop theme sync target (GTK3/4 `gtk.css`, `colors.kdl`,
    /// `gsettings`). Only honored when `state.backend == BackendMode::RealServices`.
    theme_sync: Option<ThemeSyncConfig>,
    /// Single-worker latest-wins wallpaper decoder.
    wallpaper_decoder: crate::theme::wallpaper::WallpaperDecoder,
}

impl TritonShell {
    /// Construct a new shell daemon in the given [`BackendMode`].
    pub fn new(backend: BackendMode) -> Self {
        let now = Instant::now();
        let state = ShellState::for_backend(backend);
        let mut shell = Self {
            state,
            bar: BarController::default(),
            registry: OutputRegistry {
                name_to_key: HashMap::new(),
                key_to_name: HashMap::new(),
                next_output_key: 1,
            },
            wallpapers: WallpaperSet::default(),
            runtime: RuntimeHandles {
                event_sender: None,
                decoders: None,
                shelf_stop: None,
                writes: writes::Writes::default(),
                niri_sink: None,
                services: None,
                simulated_services: backend == BackendMode::Fake,
            },
            locking: LockSession {
                locker: None,
                lock: locker::Watch::default(),
                lock_veil: false,
            },
            at_start: Vec::new(),
            was_day: None,
            recorded: Recorder::default(),
            wheels: wheel::Wheels::default(),
            own: notifications::OwnNotes::default(),
            power: system::PowerWatch::default(),
            predicted: system::Predicted::default(),
            files: Files::default(),
            // The bar shows readings from the start; `on_start` asks for them.
            watching: panels::Watching {
                stats: true,
                processes: false,
            },
            preview_hover: preview::Hover::default(),
            night_applied: false,
            housekeeper: None,
            notify_socket: None,
            watchdog: None,
            unsaid: Vec::new(),
            awaiting_token: HashMap::new(),
            toasts_output: None,
            reorient: false,
            calendar_links: Vec::new(),
            prefs_saved: std::sync::Arc::default(),
            before_preview: None,
            fade_armed: false,
            theme_sync: None,
            wallpaper_decoder: crate::theme::wallpaper::WallpaperDecoder::default(),
        };
        let initial_outputs = shell.state.outputs.clone();
        shell.sync_output_registry(&initial_outputs, now);
        shell
    }

    /// Borrow the active [`BarController`].
    pub fn bar(&self) -> &BarController {
        &self.bar
    }

    /// Mutably borrow the active [`BarController`].
    pub fn bar_mut(&mut self) -> &mut BarController {
        &mut self.bar
    }

    /// Override the wall clock (useful for deterministic headless testing).
    pub fn set_bar_clock(&mut self, clock: Clock) {
        self.state.clock = clock;
    }

    /// The wall clock's next minute: aim the timer at the one after and
    /// redraw what shows the time.
    pub(super) fn tick_clock(&mut self, now: Instant) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let mut cmds = vec![self.next_minute(now)];
        cmds.extend(self.redraw_for_clock());
        cmds
    }

    fn next_minute(&self, now: Instant) -> AppCommand<SurfaceId, TimerTag> {
        AppCommand::ScheduleTimer {
            tag: TimerTag::BarClock,
            delay: self.state.clock.delay_until_next_minute(now),
        }
    }

    /// Configure the normal (non-fullscreen) Autohide bar reveal delay.
    pub fn set_bar_reveal_delay(&mut self, delay: Duration) {
        self.bar.set_reveal_delay(delay);
    }

    /// Borrow the current [`ShellState`].
    pub fn state(&self) -> &ShellState {
        &self.state
    }

    /// Mutably borrow the current [`ShellState`].
    pub fn state_mut(&mut self) -> &mut ShellState {
        &mut self.state
    }

    /// Inject the niri action sink used to dispatch compositor actions
    /// off the UI thread under `--real-services`.
    pub fn set_niri_action_sink(&mut self, sink: NiriActionSender) {
        self.runtime.niri_sink = Some(sink);
    }

    /// Current niri action sink, if live compositor integration is active.
    pub fn niri_action_sink(&self) -> Option<&NiriActionSender> {
        self.runtime.niri_sink.as_ref()
    }

    /// Connect the live system services. Ignored on the fake backend.
    pub fn set_services(&mut self, services: ServiceHandle) {
        if self.state.backend == BackendMode::RealServices {
            self.runtime.services = Some(services);
            // Asked before the services were there.
            self.use_locale_units();
            if self
                .theme_sync
                .as_ref()
                .is_some_and(|cfg| cfg.apply_gsettings)
            {
                let scheme = crate::theme::pipeline::color_scheme(self.state.theme.variant);
                self.desktop_setting(crate::accessibility::INTERFACE, "color-scheme", scheme);
            }
            let places = crate::housekeeping::Places::of_user();
            let spawned =
                places.map(|p| crate::housekeeping::Housekeeper::spawn(self.state.prefs.purge, p));
            match spawned {
                Some(Ok(housekeeper)) => self.housekeeper = Some(housekeeper),
                Some(Err(err)) => tracing::warn!(%err, "no thread for housekeeping"),
                None => {}
            }
        }
    }

    /// Run against pretend hardware, whatever the backend. The nested dev
    /// session uses this so a toggle there never reaches the real machine.
    pub fn simulate_services(&mut self) {
        self.runtime.simulated_services = true;
        self.runtime.services = None;
        self.state.system = triton_services::fake::state();
        self.state
            .media
            .sync(&self.state.system.media, Instant::now());
    }

    pub fn simulates_services(&self) -> bool {
        self.runtime.simulated_services
    }

    /// Remember launch counts in `path`, so frequent apps rank first.
    pub fn set_history_path(&mut self, path: std::path::PathBuf) {
        self.state.history = LaunchHistory::load(path);
    }

    /// Service commands the fake backend received, oldest first.
    pub fn sent_commands(&self) -> &[Command] {
        &self.recorded.commands
    }

    /// Compositor actions the fake backend received, oldest first.
    pub fn sent_actions(&self) -> &[NiriAction] {
        &self.recorded.actions
    }

    /// Event sounds asked for, oldest first.
    pub fn sounds_played(&self) -> &[crate::sounds::Sound] {
        &self.recorded.sounds
    }

    /// Play `sound` if its switch is on, at the alert volume.
    pub(super) fn play(&mut self, sound: crate::sounds::Sound) {
        if !self.state.prefs.sounds.allows(sound) {
            return;
        }
        Recorder::keep(&mut self.recorded.sounds, sound);
        self.tell(triton_services::Command::PlaySound {
            sound: triton_services::SoundSource::Theme(
                sound.names().iter().map(|n| (*n).to_owned()).collect(),
            ),
            volume: self.state.system.audio.alert_volume,
        });
    }

    /// Configure external desktop theme syncing (GTK3/4 `gtk.css`,
    /// `triton/colors.kdl`, and optionally `gsettings`). Only takes effect
    /// when `self.state().backend == BackendMode::RealServices`.
    pub fn set_theme_sync(&mut self, config: ThemeSyncConfig) {
        self.theme_sync = Some(config);
        self.keep_for_screens();
    }

    /// Current external desktop theme sync configuration, if any.
    pub fn theme_sync(&self) -> Option<&ThemeSyncConfig> {
        self.theme_sync.as_ref()
    }

    /// Say `READY=1` on `address` once the shell is connected and starting.
    pub fn set_notify_socket(&mut self, address: OsString) {
        self.notify_socket = Some(address);
    }

    /// Say `WATCHDOG=1` on the notify socket this often. A main loop that
    /// hangs stops saying it, and systemd restarts the shell.
    pub fn set_watchdog(&mut self, every: Duration) {
        self.watchdog = Some(every);
    }

    fn tell_systemd(&self, state: &[u8]) {
        if let Some(address) = &self.notify_socket
            && let Err(err) = crate::session::ready::notify(address, state)
        {
            tracing::warn!(%err, "could not tell systemd how the shell is");
        }
    }

    fn feed_watchdog(&self) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let Some(every) = self.watchdog.filter(|_| self.notify_socket.is_some()) else {
            return Vec::new();
        };
        self.tell_systemd(crate::session::ready::WATCHDOG);
        vec![AppCommand::ScheduleTimer {
            tag: TimerTag::Watchdog,
            delay: every,
        }]
    }

    /// Install the external event sender so wallpapers and pictures can be
    /// decoded off-thread and delivered back as [`ShellEvent`]s.
    pub fn set_event_sender(&mut self, sender: EventSender<ShellEvent>) {
        self.runtime.writes = writes::Writes::spawn(sender.clone());
        self.runtime.event_sender = Some(sender);
    }

    /// Borrow the wallpaper registry (decoded cache + per-output fades).
    pub fn wallpapers(&self) -> &WallpaperSet {
        &self.wallpapers
    }

    /// Resolve an [`OutputKey`] back to its compositor output name.
    pub fn output_name(&self, key: OutputKey) -> Option<&str> {
        self.registry.key_to_name.get(&key).map(String::as_str)
    }

    /// Resolve a [`SurfaceId`] to its `(SurfaceRole, OutputName)` pair.
    pub fn surface_descriptor(&self, id: SurfaceId) -> Option<(SurfaceRole, &str)> {
        self.output_name(id.output).map(|name| (id.role, name))
    }

    /// Build a serializable status snapshot for `triton msg status`.
    pub fn status_snapshot(&self) -> ShellStatusSnapshot {
        let active_surfaces = self
            .surfaces()
            .into_iter()
            .filter_map(|(id, spec)| {
                // A window has no output of its own to report.
                let (role, output) =
                    if matches!(id.role, SurfaceRole::Settings | SurfaceRole::Monitor) {
                        (id.role, "")
                    } else {
                        self.surface_descriptor(id)?
                    };
                Some(SurfaceSummary {
                    role: role.as_str().to_owned(),
                    output: output.to_owned(),
                    namespace: spec.namespace,
                })
            })
            .collect();

        let wallpaper = self
            .state
            .target_output_name()
            .and_then(|out| self.state.wallpaper.path_for(out))
            .or(self.state.wallpaper.default_path.as_ref())
            .map(|p| p.display().to_string());

        ShellStatusSnapshot {
            backend: self.state.backend.as_str().to_owned(),
            outputs: self.state.outputs.iter().map(|o| o.name.clone()).collect(),
            focused_output: self.state.focused_output.clone(),
            bar_mode: self.state.prefs.bar_mode,
            variant: variant_as_str(self.state.theme.variant).to_owned(),
            reduce_motion: self.state.prefs.reduce_motion,
            osd_active: self.state.osd.as_ref().is_some_and(|o| o.visible),
            active_surfaces,
            wallpaper,
            mean_luminance: self.state.wallpaper.mean_luminance,
            bright_backdrop: self.state.wallpaper.is_bright_backdrop(),
            workspace_count: self.state.workspaces.len(),
            focused_window_title: self.state.focused_window.as_ref().map(|w| w.title.clone()),
        }
    }

    /// The surface of `role` bound to the output called `output`.
    fn surface_id(&self, role: SurfaceRole, output: &str) -> Option<SurfaceId> {
        let &output = self.registry.name_to_key.get(output)?;
        Some(SurfaceId { role, output })
    }

    fn background_spec(output: &OutputInfo) -> SurfaceSpec {
        SurfaceSpec {
            namespace: SurfaceRole::Background.namespace().to_owned(),
            layer: SurfaceLayer::Background,
            anchor: SurfaceAnchor::TOP
                | SurfaceAnchor::BOTTOM
                | SurfaceAnchor::LEFT
                | SurfaceAnchor::RIGHT,
            keyboard: SurfaceKeyboard::None,
            exclusive_zone: -1,
            sizing: SurfaceSize::Stretch,
            shaped_input: false,
            output: Some(output.name.clone()),
            ..SurfaceSpec::default()
        }
    }
}

impl TritonShell {
    /// Forget what a surface that has finished leaving was showing.
    fn surface_removed(&mut self, id: SurfaceId) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let Some(output) = self.output_name(id.output).map(str::to_owned) else {
            return Vec::new();
        };
        match id.role {
            SurfaceRole::Osd => {
                self.state.osd.take_if(|o| !o.visible && o.output == output);
            }
            SurfaceRole::Panel(_) | SurfaceRole::Popout => {
                self.state
                    .panel
                    .take_if(|p| !p.is_open() && p.kind().role() == id.role && p.output == output);
            }
            SurfaceRole::Screenshot => {
                if self
                    .state
                    .screenshot
                    .take_if(|s| !s.open && s.output == output)
                    .is_some()
                {
                    self.refresh_pictures();
                }
            }
            SurfaceRole::Preview => {
                self.state
                    .preview
                    .take_if(|p| !p.open && p.output == output);
            }
            SurfaceRole::Switcher => {
                self.state
                    .switcher
                    .take_if(|s| !s.open && s.output == output);
            }
            SurfaceRole::Background
            | SurfaceRole::Bar
            | SurfaceRole::Toasts
            | SurfaceRole::Settings
            | SurfaceRole::Monitor
            | SurfaceRole::Lock
            | SurfaceRole::Greeter
            | SurfaceRole::Installer
            | SurfaceRole::Oobe
            | SurfaceRole::DisplayLabel => {}
        }
        Vec::new()
    }
}

impl TritonShell {
    fn dispatch_message(
        &mut self,
        id: SurfaceId,
        msg: ShellMessage,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        match msg {
            ShellMessage::FocusWorkspace(ws_id) => {
                let mut cmds = self.close_preview(now);
                cmds.extend(self.focus_workspace(ws_id));
                cmds
            }
            ShellMessage::Preview(msg) => self.update_preview(id, msg, now),
            ShellMessage::Switcher(msg) => self.update_switcher(msg, now),
            ShellMessage::ScrollWorkspaces(dy) => {
                let steps = self.wheels.workspace.notches(dy);
                self.walk_workspaces(id, steps)
            }
            ShellMessage::ScrollVolume(dy) => {
                let steps = self.wheels.volume.notches(dy);
                self.wheel_volume(steps, now)
            }
            ShellMessage::ScrollBrightness(dy) => {
                let steps = self.wheels.brightness.notches(dy);
                self.wheel_brightness(steps, now)
            }
            ShellMessage::ToggleMute => self.ipc_volume(crate::ipc::LevelKey::Mute, now).1,
            ShellMessage::StatusPillClicked => {
                let output = self.output_name(id.output).map(str::to_owned);
                self.toggle_panel(PanelKind::QuickSettings, output, now)
            }
            ShellMessage::DismissPanel => self.close_panel(now),
            ShellMessage::PanelBack => self.panel_back(now),
            ShellMessage::QuickSettings(msg) if id.role == SurfaceRole::Settings => {
                self.update_settings_controls(msg, now)
            }
            ShellMessage::QuickSettings(msg) => self.update_quick_settings(msg, now),
            ShellMessage::Settings(msg) => self.update_settings(msg, now),
            ShellMessage::Launcher(msg) => self.update_launcher(msg, now),
            ShellMessage::Clipboard(msg) => self.update_clipboard(msg, now),
            ShellMessage::Cheatsheet(msg) => self.update_cheatsheet(msg, now),
            ShellMessage::Tray(msg) => self.update_tray(msg, now),
            ShellMessage::Wallpapers(msg) => self.update_wallpapers(msg, now),
            ShellMessage::Screenshot(msg) => self.update_screenshot(msg),
            ShellMessage::Auth(msg) => self.update_auth(msg, now),
            ShellMessage::Trial(msg) => self.update_trial(msg, now),
            ShellMessage::Rename(msg) => self.update_rename(msg, now),
            ShellMessage::Monitor(msg) => self.update_monitor(msg, now),
            ShellMessage::NextLayout => {
                self.niri_action(NiriAction::NextLayout);
                Vec::new()
            }
            ShellMessage::StopSharing => {
                let mut sessions: Vec<u64> = self
                    .state
                    .casts
                    .iter()
                    .filter(|c| c.stoppable)
                    .map(|c| c.session_id)
                    .collect();
                sessions.sort_unstable();
                sessions.dedup();
                for session in sessions {
                    self.niri_action(NiriAction::StopCast(session));
                }
                Vec::new()
            }
            ShellMessage::Anchor(kind, output, center) => {
                self.state.anchors.insert(kind, (output, center));
                Vec::new()
            }
            ShellMessage::BarEdge(output) => match self.output_name(output).map(str::to_owned) {
                Some(name) => self.bar.on_edge(output, &self.state, &name),
                None => Vec::new(),
            },
            ShellMessage::StatsClicked(device) => {
                let output = self.output_name(id.output).map(str::to_owned);
                self.stats_clicked(device, output, now)
            }
            ShellMessage::Stats(msg) => self.update_stats(msg, now),
            ShellMessage::TrayClicked => {
                let output = self.output_name(id.output).map(str::to_owned);
                self.toggle_panel(PanelKind::Tray, output, now)
            }
            ShellMessage::Power(msg) => self.update_power(msg, now),
            ShellMessage::PowerSaver => {
                let mut cmds = self.hide_osd();
                let saver = Command::SetPowerProfile(PowerProfile::PowerSaver);
                cmds.extend(self.send(saver, now));
                cmds
            }
            ShellMessage::LauncherClicked => {
                let output = self.output_name(id.output).map(str::to_owned);
                self.toggle_panel(PanelKind::Launcher, output, now)
            }
            ShellMessage::Notify(msg) => self.update_notifications(msg, now),
            ShellMessage::Media(msg) => self.update_media(Some(id), msg, now),
            ShellMessage::Centre(msg) => self.update_centre(Some(id), msg, now),
            ShellMessage::NotificationBellClicked => {
                let output = self.output_name(id.output).map(str::to_owned);
                self.toggle_panel(PanelKind::Notifications, output, now)
            }
            ShellMessage::None => Vec::new(),
        }
    }
}

impl TritonShell {
    fn dispatch_timer(
        &mut self,
        tag: TimerTag,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        match tag {
            TimerTag::WallpaperSettle => self.settle_wallpapers(now),
            TimerTag::PowerCountdown => self.power_elapsed(now),
            TimerTag::Toasts => self.toasts_elapsed(now),
            TimerTag::MediaFade => self.media_faded(),
            TimerTag::MediaTick => self.media_ticked(),
            TimerTag::MediaAnnounce => self.announce_track(),
            TimerTag::Paste => self.paste_keys(now),
            TimerTag::ScreenshotHide => self.hide_screenshot(),
            TimerTag::OsdHide => self.hide_osd(),
            TimerTag::PreviewShow => self.open_preview(now),
            TimerTag::PreviewHide => self.close_preview(now),
            TimerTag::DisplayRevert => self.revert_displays(now),
            TimerTag::DisplayRead => {
                self.read_displays();
                Vec::new()
            }
            TimerTag::DisplayCheck => {
                self.check_displays();
                Vec::new()
            }
            TimerTag::BarClock => {
                let mut cmds = self.tick_clock(now);
                cmds.extend(self.follow_schedule(now));
                self.follow_night();
                cmds
            }
            TimerTag::AutoLock => self.lock_screen().unwrap_or_default(),
            TimerTag::LockerRetry => self.retry_locker(now),
            TimerTag::KeepAwake => self.follow_keep_awake(now),
            TimerTag::DndEnds => self.follow_dnd(now),
            TimerTag::Watchdog => self.feed_watchdog(),
            TimerTag::Bar(timer, output) => self.bar.on_timer(timer, output, &self.state, now),
        }
    }
}

impl ShellApp for TritonShell {
    type SurfaceId = SurfaceId;
    type Message = ShellMessage;
    type Timer = TimerTag;

    fn surfaces(&self) -> Vec<(Self::SurfaceId, SurfaceSpec)> {
        let mut specs = Vec::new();
        for output in &self.state.outputs {
            let Some(&output_key) = self.registry.name_to_key.get(&output.name) else {
                continue;
            };
            specs.push((
                SurfaceId {
                    role: SurfaceRole::Background,
                    output: output_key,
                },
                Self::background_spec(output),
            ));
            if let Some(bar_spec) = BarController::surface_spec(self.state.prefs.bar_mode, output) {
                specs.push((
                    SurfaceId {
                        role: SurfaceRole::Bar,
                        output: output_key,
                    },
                    bar_spec,
                ));
            }
        }

        // A dismissed surface is no longer listed; the engine keeps it while
        // it leaves, then `on_surface_removed` drops its state.
        if let Some(osd) = self.state.osd.as_ref().filter(|o| o.visible)
            && let Some(id) = self.surface_id(SurfaceRole::Osd, &osd.output)
        {
            specs.push((id, osd::surface_spec(&osd.output)));
        }

        specs.extend(self.toast_surface());

        if let Some(open) = self.state.preview.as_ref().filter(|p| p.open)
            && let Some(id) = self.surface_id(SurfaceRole::Preview, &open.output)
        {
            specs.push((id, peek::surface_spec(&open.output)));
        }

        if let Some(shot) = self.state.screenshot.as_ref().filter(|s| s.open)
            && let Some(id) = self.surface_id(SurfaceRole::Screenshot, &shot.output)
        {
            specs.push((id, shot::surface_spec(&shot.output)));
        }

        if let Some(open) = self.state.panel.as_ref().filter(|p| p.is_open())
            && let Some(id) = self.surface_id(open.kind().role(), &open.output)
        {
            specs.push((id, panel::surface_spec(open, self.state.prefs.bar_mode)));
        }

        if let Some(open) = self.state.switcher.as_ref().filter(|s| s.open)
            && let Some(id) = self.surface_id(SurfaceRole::Switcher, &open.output)
        {
            specs.push((id, switch::surface_spec(&open.output)));
        }

        if self.state.settings.is_some() {
            specs.push((settings::WINDOW, prefs_window::surface_spec()));
        }
        if self.state.system_monitor.is_some() {
            specs.push((
                system_monitor::WINDOW,
                crate::system_monitor::surface_spec(),
            ));
        }

        // Which screen is which, while they are being arranged.
        let arranging = self
            .state
            .settings
            .as_ref()
            .is_some_and(|s| s.page == crate::settings::Page::Displays);
        if arranging && self.state.displays.iter().filter(|d| d.setup.on).count() > 1 {
            for display in self.state.displays.iter().filter(|d| d.setup.on) {
                if let Some(id) = self.surface_id(SurfaceRole::DisplayLabel, &display.name) {
                    specs.push((id, display_label::surface_spec(&display.name)));
                }
            }
        }

        if self.locking.lock_veil {
            for output in &self.state.outputs {
                let Some(&output_key) = self.registry.name_to_key.get(&output.name) else {
                    continue;
                };
                specs.push((
                    SurfaceId {
                        role: SurfaceRole::Lock,
                        output: output_key,
                    },
                    SurfaceSpec {
                        namespace: SurfaceRole::Lock.namespace().to_owned(),
                        layer: SurfaceLayer::Overlay,
                        anchor: SurfaceAnchor::TOP
                            | SurfaceAnchor::BOTTOM
                            | SurfaceAnchor::LEFT
                            | SurfaceAnchor::RIGHT,
                        sizing: SurfaceSize::Stretch,
                        exclusive_zone: -1,
                        keyboard: SurfaceKeyboard::None,
                        output: Some(output.name.clone()),
                        ..SurfaceSpec::default()
                    }
                    .lingering(),
                ));
            }
        }

        specs
    }

    fn view(&self, id: Self::SurfaceId, ctx: &mut ViewContext<'_>) -> Element<Self::Message> {
        // A surface lingering on another output has nothing left to show.
        let here = |output: &str| self.output_name(id.output) == Some(output);
        match id.role {
            SurfaceRole::Background => {
                view_background(&self.wallpapers, id.output, &self.state.theme, ctx.anim)
            }
            SurfaceRole::Bar => {
                let output_name = self.output_name(id.output).unwrap_or("");
                self.bar.view(id, output_name, &self.state, ctx)
            }
            SurfaceRole::Osd => match self.state.osd.as_ref().filter(|o| here(&o.output)) {
                Some(osd) => {
                    let saver = self
                        .state
                        .system
                        .power
                        .profiles
                        .contains(&PowerProfile::PowerSaver);
                    let art = self
                        .state
                        .media
                        .current(&self.state.system.media)
                        .and_then(crate::media::art_key)
                        .and_then(|key| self.state.pictures.get(&key));
                    osd::view(osd, &self.state.theme, saver, art, ctx)
                }
                None => box_(),
            },
            SurfaceRole::Panel(_) | SurfaceRole::Popout => match &self.state.panel {
                Some(open) if open.kind().role() == id.role && here(&open.output) => {
                    panel::view(open, &self.state, ctx)
                }
                _ => box_(),
            },
            SurfaceRole::Toasts => toasts::view(&self.state, self.toast_top(id), ctx),
            SurfaceRole::Screenshot => shot::view(&self.state, ctx),
            SurfaceRole::Lock => self.view_lock_veil(id.output, ctx),
            SurfaceRole::Greeter | SurfaceRole::Installer | SurfaceRole::Oobe => box_(),
            SurfaceRole::Settings => match &self.state.settings {
                Some(open) => prefs_window::view(open, &self.state, ctx),
                None => box_(),
            },
            SurfaceRole::Monitor => match &self.state.system_monitor {
                Some(open) => crate::system_monitor::view(open, &self.state, ctx),
                None => box_(),
            },
            SurfaceRole::Switcher => match &self.state.switcher {
                Some(open) if here(&open.output) => switch::view(open, &self.state, ctx),
                _ => box_(),
            },
            SurfaceRole::Preview => match &self.state.preview {
                Some(open) if here(&open.output) => peek::view(open, &self.state, ctx),
                _ => box_(),
            },
            SurfaceRole::DisplayLabel => {
                let name = self.output_name(id.output).unwrap_or("");
                let displays = &self.state.displays;
                match (
                    display_label::number(displays, name),
                    displays.iter().find(|d| d.name == name),
                ) {
                    (Some(number), Some(display)) => {
                        display_label::view(number, display, &self.state.theme)
                    }
                    _ => box_(),
                }
            }
        }
    }

    fn update(
        &mut self,
        id: Self::SurfaceId,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        let cmds = self.dispatch_message(id, msg, now);
        self.after(cmds, now)
    }

    fn is_animating(&self, id: Self::SurfaceId, now: Instant) -> bool {
        match id.role {
            SurfaceRole::Bar => self.bar.is_animating(id.output, now),
            // Enter and exit, and the wallpaper's crossfade, run on the
            // engine's animator.
            SurfaceRole::Background
            | SurfaceRole::Osd
            | SurfaceRole::Preview
            | SurfaceRole::Switcher
            | SurfaceRole::Lock
            | SurfaceRole::Greeter
            | SurfaceRole::Installer
            | SurfaceRole::Oobe
            | SurfaceRole::Settings
            | SurfaceRole::Monitor
            | SurfaceRole::DisplayLabel
            | SurfaceRole::Panel(_)
            | SurfaceRole::Popout => false,
            SurfaceRole::Toasts => self.state.inbox.is_animating(now),
            SurfaceRole::Screenshot => self
                .state
                .screenshot
                .as_ref()
                .is_some_and(crate::surfaces::screenshot::Shot::is_counting),
        }
    }

    fn on_start(&mut self, now: Instant) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        self.tell_systemd(crate::session::ready::READY);
        self.scan_apps();
        self.refresh_pictures();
        self.read_input();
        self.hold_keys();
        self.sync_bar_titles(now);
        let mut cmds = std::mem::take(&mut self.at_start);
        cmds.push(self.next_minute(now));
        cmds.extend(self.feed_watchdog());
        if self.watching.stats {
            cmds.extend(self.send(Command::WatchStats(true), now));
        }
        cmds.extend(self.follow_monitor(now));
        cmds.extend(self.follow_schedule(now));
        // Set for a while before a restart: end now, or keep watching.
        cmds.extend(self.follow_keep_awake(now));
        cmds.extend(self.follow_dnd(now));
        cmds
    }

    fn on_outputs_changed(
        &mut self,
        outputs: &[OutputInfo],
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        let mut cmds = self.reconcile_outputs(outputs, now);
        self.sync_bar_titles(now);
        cmds.extend(self.outputs_changed(now));
        cmds
    }

    fn on_close_requested(
        &mut self,
        id: Self::SurfaceId,
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        if id.role == SurfaceRole::Settings {
            return self.close_settings(now);
        }
        if id.role == SurfaceRole::Monitor {
            return self.close_monitor(now);
        }
        Vec::new()
    }

    fn on_pointer_enter(
        &mut self,
        id: Self::SurfaceId,
        pos: (f32, f32),
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        if id.role == SurfaceRole::Screenshot {
            return self.hold_screenshot(true, now);
        }
        let Some(output_name) = self.output_name(id.output).map(str::to_owned) else {
            return Vec::new();
        };
        self.bar
            .on_pointer_enter(id, pos.1, &self.state, &output_name, now)
    }

    fn on_chord(
        &mut self,
        id: Self::SurfaceId,
        chord: &Chord,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        if id.role == SurfaceRole::Settings {
            return self.shortcut_chord(chord);
        }
        Vec::new()
    }

    fn on_modifiers(
        &mut self,
        id: Self::SurfaceId,
        modifiers: Modifiers,
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        if id.role == SurfaceRole::Switcher {
            return self.switcher_modifiers(modifiers.alt, now);
        }
        if id.role == SurfaceRole::Panel(PanelKind::Clipboard) {
            return self.update_clipboard(ClipMsg::Unmask(modifiers.alt), now);
        }
        Vec::new()
    }

    fn on_pointer_leave(
        &mut self,
        id: Self::SurfaceId,
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        if id.role == SurfaceRole::Screenshot {
            return self.hold_screenshot(false, now);
        }
        self.bar.on_pointer_leave(id, &self.state, now)
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.wallpapers.sync(images);
        self.state.pictures.sync(images);
    }

    fn on_surface_removed(
        &mut self,
        id: Self::SurfaceId,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        self.surface_removed(id)
    }

    fn on_activation_token(
        &mut self,
        request: u64,
        token: Option<String>,
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        self.activation_token(request, token, now)
    }

    fn on_timer(
        &mut self,
        tag: TimerTag,
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        let cmds = self.dispatch_timer(tag, now);
        self.after(cmds, now)
    }
}

/// How many of each kind [`Recorder`] keeps; the oldest half goes when full.
const RECORDED: usize = 512;

/// What the shell sent where nothing real listened (the fake backend, a
/// simulated session, niri absent) and the sounds it asked for, newest last.
/// Tests and `--script` runs read it; in a long real session it stays bounded.
#[derive(Debug, Default)]
struct Recorder {
    commands: Vec<Command>,
    actions: Vec<NiriAction>,
    sounds: Vec<crate::sounds::Sound>,
}

impl Recorder {
    fn keep<T>(list: &mut Vec<T>, item: T) {
        if list.len() >= RECORDED {
            list.drain(..RECORDED / 2);
        }
        list.push(item);
    }
}

#[cfg(test)]
mod recorder_tests {
    use super::{RECORDED, Recorder};

    #[test]
    fn the_recorder_keeps_only_the_latest() {
        let mut list = Vec::new();
        for i in 0..RECORDED * 3 {
            Recorder::keep(&mut list, i);
        }
        assert!(list.len() <= RECORDED);
        assert_eq!(list.last(), Some(&(RECORDED * 3 - 1)));
    }
}
