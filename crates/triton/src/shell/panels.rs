//! The panel host: opening, closing, holding the bar and running effects.

use std::time::{Duration, Instant};

use triton_design::color::Variant;
use triton_engine::{AppCommand, Key, NodeKey, ScrollAlign};
use triton_services::{Command, SessionAction};

use super::{SurfaceId, TritonShell};
use crate::ipc::PanelCommand;
use crate::media::MediaMsg;
use crate::panel::auth::AuthMsg;
use crate::panel::centre::{CentreMsg, CentreView};
use crate::panel::clipboard::ClipMsg;
use crate::panel::launcher::LauncherMsg;
use crate::panel::power::{Greeting, PowerMsg};
use crate::panel::quick_settings::QsMessage;
use crate::panel::rename::RenameMsg;
use crate::panel::stats::StatsMsg;
use crate::panel::tray::TrayMsg;
use crate::panel::wallpapers::WallpaperMsg;
use crate::panel::{Effect, Panel, PanelKind, PanelView, tray};
use crate::settings::Page;
use crate::state::{BackendMode, BarMode, ShellEvent, ShellState};
use crate::timer::TimerTag;

/// Time for the compositor to hand the keyboard back before pasting.
const PASTE_AFTER: Duration = Duration::from_millis(150);
/// These keep Ctrl+V for themselves.
const TERMINALS: [&str; 8] = [
    "foot",
    "footclient",
    "alacritty",
    "kitty",
    "org.wezfurlong.wezterm",
    "org.gnome.console",
    "org.gnome.ptyxis",
    "com.mitchellh.ghostty",
];

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// What the services are asked to keep reading.
#[derive(Debug, Clone, Copy)]
pub(super) struct Watching {
    /// The machine's readings.
    pub(super) stats: bool,
    /// Its programs.
    pub(super) processes: bool,
}

impl TritonShell {
    pub(super) fn panel_command(
        &mut self,
        kind: PanelKind,
        action: PanelCommand,
        output: Option<String>,
        now: Instant,
    ) -> Commands {
        let open_kind = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.kind() == kind);
        match action {
            PanelCommand::Show => self.open_panel(kind, output, now),
            PanelCommand::Hide if open_kind => self.close_panel(now),
            PanelCommand::Hide => Vec::new(),
            PanelCommand::Toggle => self.toggle_panel(kind, output, now),
        }
    }

    /// Close `kind` if it is open on the target output, else open it there.
    pub(super) fn toggle_panel(
        &mut self,
        kind: PanelKind,
        output: Option<String>,
        now: Instant,
    ) -> Commands {
        let target = self.resolve_output(output);
        let open_here =
            self.state.panel.as_ref().is_some_and(|p| {
                p.is_open() && p.kind() == kind && Some(&p.output) == target.as_ref()
            });
        if open_here {
            self.close_panel(now)
        } else {
            self.open_panel(kind, target, now)
        }
    }

    pub(super) fn open_panel(
        &mut self,
        kind: PanelKind,
        output: Option<String>,
        now: Instant,
    ) -> Commands {
        let Some(output) = self.resolve_output(output) else {
            return Vec::new();
        };
        // There is no prompt without something asking.
        if kind == PanelKind::Auth && self.state.system.prompt().is_none() {
            return Vec::new();
        }
        if kind == PanelKind::KeepDisplay && self.state.display_trial.is_none() {
            return Vec::new();
        }
        let mut cmds = self.close_preview(now);
        match self.state.panel.as_mut() {
            Some(panel) if panel.kind() == kind && panel.output == output => {
                if panel.is_open() {
                    return Vec::new();
                }
                // Reopening mid-exit turns the same surface around, afresh.
                panel.view = PanelView::new(kind);
                panel.open = true;
                panel.by_key = false;
            }
            // One popout from the bar turns into another on the same glass.
            Some(panel) if panel.kind().hangs() && kind.hangs() && panel.output == output => {
                let effects = if panel.is_open() {
                    panel.on_close()
                } else {
                    Vec::new()
                };
                panel.view = PanelView::new(kind);
                panel.open = true;
                panel.by_key = false;
                panel.swaps += 1;
                cmds.extend(self.run_effects(effects, now));
            }
            _ => {
                cmds.extend(self.drop_panel(now));
                self.state.panel = Some(Panel::new(kind, output));
            }
        }
        if kind == PanelKind::PowerMenu {
            let greeting = self.greeting(now);
            if let Some(PanelView::PowerMenu(view)) = self.state.panel.as_mut().map(|p| &mut p.view)
            {
                view.greeting = greeting;
            }
        }
        if let Some(PanelView::Centre(view)) = self.state.panel.as_mut().map(|p| &mut p.view) {
            view.set_today(self.state.clock.today(now));
            view.at = self.state.clock.timestamp(now);
        }
        if let Some(PanelView::Auth(view)) = self.state.panel.as_mut().map(|p| &mut p.view) {
            view.prompt = self.state.system.prompt().map(|r| r.id);
        }
        if let Some(PanelView::Rename(view)) = self.state.panel.as_mut().map(|p| &mut p.view) {
            view.begin(&self.state.workspaces);
        }
        let effects = self
            .state
            .panel
            .as_ref()
            .map_or_else(Vec::new, |p| p.on_open(&self.state));
        cmds.extend(self.run_effects(effects, now));
        if kind == PanelKind::Notifications {
            cmds.extend(self.center_opened(now));
        }
        // The bar only needs to stay up for what hangs from it.
        cmds.extend(self.hold_bar(kind.hangs(), now));
        if kind == PanelKind::Wallpapers {
            self.picker_opened();
        }
        if kind == PanelKind::Launcher {
            // Pick up what was installed since the last scan.
            self.scan_apps();
        }
        self.refresh_pictures();
        cmds.extend(self.centre_wallpaper());
        cmds.extend(self.follow_monitor(now));
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// The open stats popout's view.
    fn stats_view(&mut self) -> Option<&mut crate::panel::stats::State> {
        match &mut self.state.panel.as_mut().filter(|p| p.is_open())?.view {
            PanelView::Stats(view) => Some(view),
            _ => None,
        }
    }

    /// A reading's pill on the bar or in Quick Settings: it opens the popout
    /// on that reading, turns an open one to it, or closes it if it shows it.
    pub(super) fn stats_clicked(
        &mut self,
        device: crate::monitor::Device,
        output: Option<String>,
        now: Instant,
    ) -> Commands {
        if let Some(view) = self.stats_view()
            && view.device != device
        {
            view.device = device;
            return vec![AppCommand::RedrawAll];
        }
        let cmds = self.toggle_panel(PanelKind::Stats, output, now);
        if let Some(view) = self.stats_view() {
            view.device = device;
        }
        cmds
    }

    pub(super) fn update_stats(&mut self, msg: StatsMsg, now: Instant) -> Commands {
        if msg == StatsMsg::Monitor {
            return self.open_monitor(None, now);
        }
        let Some(view) = self.stats_view() else {
            return Vec::new();
        };
        let mut cmds = Vec::new();
        match msg {
            StatsMsg::Show(device) => view.device = device,
            StatsMsg::Select(pid) => view.selected = (view.selected != Some(pid)).then_some(pid),
            StatsMsg::End(pid) => {
                view.selected = None;
                let signal = triton_services::Signal::Term;
                let end = Command::SignalProcess {
                    pid,
                    signal,
                    tree: false,
                };
                cmds.extend(self.send(end, now));
            }
            StatsMsg::Monitor => {}
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// The view of the open centre panel.
    pub(super) fn centre_view(&self) -> Option<CentreView> {
        match self.state.panel.as_ref().filter(|p| p.is_open())?.view {
            PanelView::Centre(ref view) => Some(view.view),
            _ => None,
        }
    }

    pub(super) fn update_centre(
        &mut self,
        id: Option<SurfaceId>,
        msg: CentreMsg,
        now: Instant,
    ) -> Commands {
        let has_player = self.state.media.current(&self.state.system.media).is_some();
        let has_weather = self.state.weather.show && self.state.system.weather.is_some();
        let mut cmds = Vec::new();
        // Without weather to show, its island leads to where it is set up.
        let unset = msg == CentreMsg::Island(CentreView::Weather) && !has_weather;
        if unset || msg == CentreMsg::AddCalendar {
            return self.open_settings(Some(Page::Calendar), now);
        }
        if let CentreMsg::Island(view) = msg {
            if view == CentreView::Music && !has_player {
                return cmds;
            }
            let output = id.and_then(|id| self.output_name(id.output).map(str::to_owned));
            let target = self.resolve_output(output);
            let here = self.centre_view().is_some()
                && self.state.panel.as_ref().map(|p| &p.output) == target.as_ref();
            if here && self.centre_view() == Some(view) {
                return self.close_panel(now);
            }
            if !here {
                cmds.extend(self.open_panel(PanelKind::Centre, target, now));
            }
        }
        let Some(Panel {
            view: PanelView::Centre(view),
            open: true,
            ..
        }) = self.state.panel.as_mut()
        else {
            return cmds;
        };
        let mut media_key = None;
        match msg {
            CentreMsg::Island(shown) => view.show(shown),
            CentreMsg::Pick(day) => view.pick(day),
            CentreMsg::Month(months) => view.by_months(months),
            CentreMsg::Today => view.set_today(view.today),
            // Taken above: it leaves the panel.
            CentreMsg::AddCalendar => {}
            CentreMsg::Key(press) if press.ctrl && press.key == Key::Tab => {
                view.step(press.shift, has_player, has_weather);
            }
            CentreMsg::Key(press) => match view.view {
                CentreView::Calendar => view.calendar_key(press.key),
                CentreView::Music => media_key = Some(press),
                CentreView::Weather => {}
            },
        }
        if let Some(press) = media_key {
            cmds.extend(self.update_media(id, MediaMsg::Key(press), now));
        }
        // The player's clock runs only while it is shown.
        cmds.extend(self.popover_opened());
        self.refresh_pictures();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// Scroll the picker's shelf so that the selection is in the middle.
    pub(super) fn centre_wallpaper(&self) -> Option<AppCommand<SurfaceId, TimerTag>> {
        let panel = self.state.panel.as_ref()?;
        let PanelView::Wallpapers(view) = &panel.view else {
            return None;
        };
        let id = self.surface_id(PanelKind::Wallpapers.role(), &panel.output)?;
        let key = view.selected_key();
        Some(AppCommand::ScrollIntoViewAligned(
            id,
            key,
            ScrollAlign::Center,
        ))
    }

    /// `Esc` on the open panel: one step back, or close. Leaving the
    /// display question reverts, and leaving the password prompt refuses.
    pub(super) fn panel_back(&mut self, now: Instant) -> Commands {
        let Some(kind) = self
            .state
            .panel
            .as_ref()
            .filter(|p| p.is_open())
            .map(Panel::kind)
        else {
            return Vec::new();
        };
        if kind == PanelKind::KeepDisplay {
            return self.revert_displays(now);
        }
        let Some(mut panel) = self.state.panel.take() else {
            return Vec::new();
        };
        let stepped = panel.back(&self.state);
        self.state.panel = Some(panel);
        let Some(effects) = stepped else {
            return self.close_panel(now);
        };
        let mut cmds = self.run_effects(effects, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// Start the exit; the surface unmounts once it settles.
    pub(super) fn close_panel(&mut self, now: Instant) -> Commands {
        let Some(panel) = self.state.panel.as_mut().filter(|p| p.is_open()) else {
            return Vec::new();
        };
        let effects = panel.on_close();
        panel.open = false;
        let mut cmds = self.run_effects(effects, now);
        cmds.extend(self.hold_bar(false, now));
        cmds.extend(self.follow_monitor(now));
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// Read the machine only while something shows it: the bar's readings,
    /// Quick Settings tiles for them, their graphs, or the system monitor. The programs only while one of
    /// the last two is open.
    pub(super) fn follow_monitor(&mut self, now: Instant) -> Commands {
        let open = self
            .state
            .panel
            .as_ref()
            .filter(|p| p.is_open())
            .map(Panel::kind);
        let monitor = matches!(open, Some(PanelKind::Stats)) || self.state.system_monitor.is_some();
        let tiles =
            open == Some(PanelKind::QuickSettings) && self.state.prefs.qs_tiles.any_reading();
        let bar = self.state.prefs.bar_stats.any()
            && self.state.prefs.bar_mode != BarMode::Hidden
            && (self.state.prefs.bar_layout)
                .section_of(crate::bar_layout::BarItem::Readings)
                .is_some();
        let mut cmds = Vec::new();
        let stats = bar || tiles || monitor;
        if stats != self.watching.stats {
            self.watching.stats = stats;
            cmds.extend(self.send(Command::WatchStats(stats), now));
        }
        if monitor != self.watching.processes {
            self.watching.processes = monitor;
            cmds.extend(self.send(Command::WatchProcesses(monitor), now));
        }
        cmds
    }

    /// Unmount the panel at once, without an exit.
    pub(super) fn drop_panel(&mut self, now: Instant) -> Commands {
        let cmds = self.close_panel(now);
        self.state.panel = None;
        cmds
    }

    /// Keep the bar on the panel's output up while the panel hangs from it.
    fn hold_bar(&mut self, held: bool, now: Instant) -> Commands {
        let key = self
            .state
            .panel
            .as_ref()
            .and_then(|p| self.name_to_key.get(&p.output).copied());
        match key {
            Some(key) if self.state.prefs.bar_mode == BarMode::Autohide => {
                self.bar.set_held(key, held, now)
            }
            _ => Vec::new(),
        }
    }

    /// Scroll `panel`'s list to `key`, wherever the keyboard has taken it.
    fn reveal(
        &self,
        panel: &Panel,
        key: Option<NodeKey>,
    ) -> Option<AppCommand<SurfaceId, TimerTag>> {
        let id = self.surface_id(panel.kind().role(), &panel.output)?;
        Some(AppCommand::ScrollIntoView(id, key?))
    }

    pub(super) fn run_effects(&mut self, effects: Vec<Effect>, now: Instant) -> Commands {
        let mut cmds = Vec::new();
        for effect in effects {
            match effect {
                Effect::Service(command) => cmds.extend(self.send(command, now)),
                Effect::Close => cmds.extend(self.close_panel(now)),
                Effect::Niri(action) => self.niri_action(action),
                Effect::Launched(id) => {
                    self.state.history.record(&id);
                }
                Effect::ToggleTheme => {
                    let variant = match self.state.theme.variant {
                        Variant::Dark => Variant::Light,
                        Variant::Light => Variant::Dark,
                    };
                    let event = ShellEvent::ApplyTheme {
                        scheme: None,
                        variant: Some(variant),
                        mean_luminance: None,
                    };
                    cmds.extend(self.dispatch_event(event, now));
                }
                Effect::PreviewWallpaper(path) => {
                    cmds.extend(self.preview_wallpaper(path, now));
                }
                Effect::CommitWallpaper(path) => cmds.extend(self.commit_wallpaper(path, now)),
                Effect::RestoreWallpaper(choice) => {
                    cmds.extend(self.restore_wallpaper(choice, now));
                }
                Effect::BrowseWallpapers(folder) => self.browse_wallpapers(Some(folder)),
                Effect::Paste => cmds.push(AppCommand::ScheduleTimer {
                    tag: TimerTag::Paste,
                    delay: PASTE_AFTER,
                }),
                Effect::OpenPower(action) => {
                    cmds.extend(self.open_power(action, now));
                }
                Effect::Countdown(duration) => {
                    let tag = TimerTag::PowerCountdown;
                    cmds.push(match duration {
                        Some(delay) => AppCommand::ScheduleTimer { tag, delay },
                        None => AppCommand::CancelTimer(tag),
                    });
                }
                Effect::OpenSettings => cmds.extend(self.open_settings(None, now)),
                Effect::Notify(msg) => cmds.extend(self.update_notifications(msg, now)),
                Effect::SetBarMode(mode) => {
                    cmds.extend(self.dispatch_event(ShellEvent::SetBarMode(mode), now));
                }
                Effect::Focus(key) => {
                    let id = self
                        .state
                        .panel
                        .as_ref()
                        .and_then(|p| self.surface_id(p.kind().role(), &p.output));
                    cmds.extend(id.map(|id| AppCommand::Focus(id, key)));
                }
            }
        }
        cmds
    }

    /// Open the power menu with `action` focused, on the same output as
    /// whatever asked for it.
    fn open_power(&mut self, action: SessionAction, now: Instant) -> Commands {
        let output = self.state.panel.as_ref().map(|p| p.output.clone());
        let cmds = self.open_panel(PanelKind::PowerMenu, output, now);
        let caps = self.state.system.session;
        if let Some(PanelView::PowerMenu(view)) = self.state.panel.as_mut().map(|p| &mut p.view) {
            view.focus(action, caps);
        }
        cmds
    }

    /// The fake backend greets the same way every time.
    fn greeting(&self, now: Instant) -> Greeting {
        if self.state.backend != BackendMode::RealServices {
            let uptime = Duration::from_hours(3 * 24 + 4);
            return Greeting::new(21, Some(uptime));
        }
        // A small read of a virtual file; nothing that can stall.
        let uptime = std::fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok())
            .map(Duration::from_secs_f64);
        Greeting::new(self.state.clock.local_hour(now), uptime)
    }

    pub(super) fn update_power(&mut self, msg: PowerMsg, now: Instant) -> Commands {
        let effects = match self.state.panel.as_mut().filter(|p| p.is_open()) {
            Some(Panel {
                view: PanelView::PowerMenu(view),
                ..
            }) => view.update(msg, &self.state.system, now),
            _ => Vec::new(),
        };
        let mut cmds = self.run_effects(effects, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn power_elapsed(&mut self, now: Instant) -> Commands {
        let effects = match self.state.panel.as_mut().filter(|p| p.is_open()) {
            Some(Panel {
                view: PanelView::PowerMenu(view),
                ..
            }) => view.elapsed(&self.state.system),
            _ => Vec::new(),
        };
        let mut cmds = self.run_effects(effects, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn update_auth(&mut self, msg: AuthMsg, now: Instant) -> Commands {
        let effects = match self.state.panel.as_mut().filter(|p| p.is_open()) {
            Some(Panel {
                view: PanelView::Auth(view),
                ..
            }) => view.update(msg, self.state.system.prompt()),
            _ => Vec::new(),
        };
        let mut cmds = self.run_effects(effects, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn update_rename(&mut self, msg: RenameMsg, now: Instant) -> Commands {
        let effects = match self.state.panel.as_mut().filter(|p| p.is_open()) {
            Some(Panel {
                view: PanelView::Rename(view),
                ..
            }) => view.update(msg),
            _ => Vec::new(),
        };
        let mut cmds = self.run_effects(effects, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// Put the password prompt up, keep it, or take it down.
    pub(super) fn auth_changed(&mut self, now: Instant) -> Commands {
        let prompt = self.state.system.prompt().map(|r| r.id);
        let showing = match self.state.panel.as_mut().filter(|p| p.is_open()) {
            Some(Panel {
                view: PanelView::Auth(view),
                ..
            }) => Some(view),
            _ => None,
        };
        match (showing, prompt) {
            (Some(view), None) => {
                // Over already: closing must not refuse it.
                view.prompt = None;
                self.close_panel(now)
            }
            // The next one in line takes the same card.
            (Some(view), Some(id)) if view.prompt != Some(id) => {
                *view = crate::panel::auth::State::default();
                view.prompt = Some(id);
                Vec::new()
            }
            (None, Some(_)) => self.open_panel(PanelKind::Auth, None, now),
            (Some(view), Some(_)) => {
                let effects = view.asked(self.state.system.prompt());
                self.run_effects(effects, now)
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn update_launcher(&mut self, msg: LauncherMsg, now: Instant) -> Commands {
        // Taken out so the launcher can read the rest of the state.
        let Some(mut panel) = self.state.panel.take() else {
            return Vec::new();
        };
        // A leaving launcher takes no more input.
        let mut reveal = None;
        let effects = match &mut panel.view {
            PanelView::Launcher(view) if panel.open => {
                let effects = view.update(msg, &self.state);
                reveal = Some(view.reveal(&self.state));
                effects
            }
            _ => Vec::new(),
        };
        let reveal = self.reveal(&panel, reveal);
        self.state.panel = Some(panel);
        let mut cmds = self.run_effects(effects, now);
        cmds.extend(reveal);
        self.refresh_pictures();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn update_clipboard(&mut self, msg: ClipMsg, now: Instant) -> Commands {
        let Some(mut panel) = self.state.panel.take() else {
            return Vec::new();
        };
        let mut reveal = None;
        let effects = match &mut panel.view {
            PanelView::Clipboard(view) if panel.open => {
                let effects = view.update(msg, &self.state);
                reveal = Some(view.reveal(&self.state));
                effects
            }
            _ => Vec::new(),
        };
        let reveal = self.reveal(&panel, reveal);
        self.state.panel = Some(panel);
        let mut cmds = self.run_effects(effects, now);
        cmds.extend(reveal);
        self.refresh_pictures();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn update_tray(&mut self, msg: TrayMsg, now: Instant) -> Commands {
        self.with_tray(now, |view, state| view.update(msg, state))
    }

    /// The tray's apps changed under an open popover.
    pub(super) fn tray_changed(&mut self, now: Instant) -> Commands {
        self.with_tray(now, tray::State::apps_changed)
    }

    fn with_tray(
        &mut self,
        now: Instant,
        act: impl FnOnce(&mut tray::State, &ShellState) -> Vec<Effect>,
    ) -> Commands {
        let Some(mut panel) = self.state.panel.take() else {
            return Vec::new();
        };
        let effects = match &mut panel.view {
            PanelView::Tray(view) if panel.open => act(view, &self.state),
            _ => Vec::new(),
        };
        self.state.panel = Some(panel);
        let mut cmds = self.run_effects(effects, now);
        self.refresh_pictures();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn update_wallpapers(&mut self, msg: WallpaperMsg, now: Instant) -> Commands {
        let Some(mut panel) = self.state.panel.take() else {
            return Vec::new();
        };
        // Only a new selection moves the shelf: the wheel may have it elsewhere.
        let mut moved = false;
        let effects = match &mut panel.view {
            PanelView::Wallpapers(view) if panel.open => {
                let before = view.selected;
                let effects = view.update(msg, &self.state);
                moved = before != view.selected;
                effects
            }
            _ => Vec::new(),
        };
        self.state.panel = Some(panel);
        let mut cmds = self.run_effects(effects, now);
        self.refresh_pictures();
        if moved {
            cmds.extend(self.centre_wallpaper());
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// The picker has let go of the keyboard: paste into what has it now.
    pub(super) fn paste_keys(&mut self, now: Instant) -> Commands {
        let app = self
            .state
            .focused_window
            .as_ref()
            .and_then(|w| w.app_id.as_deref());
        let Some(app) = app else {
            return Vec::new();
        };
        let terminal = TERMINALS.contains(&app.to_lowercase().as_str());
        self.send(Command::PasteKeys { terminal }, now)
    }

    pub(super) fn update_quick_settings(&mut self, msg: QsMessage, now: Instant) -> Commands {
        if msg == QsMessage::Settings {
            return self.open_settings(None, now);
        }
        match msg {
            QsMessage::ToggleKeepAwake => return self.toggle_keep_awake(now),
            QsMessage::KeepAwakeFor(minutes) => return self.keep_awake_for(minutes, now),
            QsMessage::KeepAwakeLid(on) => return self.set_keep_awake_lid(on),
            QsMessage::ToggleAutoRotate => {
                return self.set_rotation_lock(!self.state.prefs.rotation_lock);
            }
            _ => {}
        }
        if msg == QsMessage::ToggleDarkMode {
            let variant = match self.state.theme.variant {
                Variant::Dark => Variant::Light,
                Variant::Light => Variant::Dark,
            };
            let event = ShellEvent::ApplyTheme {
                scheme: None,
                variant: Some(variant),
                mean_luminance: None,
            };
            return self.dispatch_event(event, now);
        }
        if msg == QsMessage::Power {
            let mut cmds = self.open_power(SessionAction::Lock, now);
            cmds.push(AppCommand::RedrawAll);
            return cmds;
        }
        let Some(Panel {
            view: PanelView::QuickSettings(view),
            ..
        }) = self.state.panel.as_mut()
        else {
            return Vec::new();
        };
        let effects = view.update(msg, &self.state.system);
        let mut cmds = self.run_effects(effects, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }
}
