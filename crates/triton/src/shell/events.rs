//! Intake of external [`ShellEvent`]s, output hotplug and the OSD.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use tracing::warn;
use triton_design::color::{Scheme, Variant};
use triton_engine::{AppCommand, OutputInfo};
use triton_kit::Theme;

use super::{SurfaceId, TritonShell};
use crate::state::{BarMode, OutputKey, ShellEvent, SurfaceRole};
use crate::surfaces::osd::{OsdPayload, OsdState};
use crate::surfaces::panel::PanelKind;
use crate::timer::TimerTag;

pub(super) type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Handle an external [`ShellEvent`] and return resulting [`AppCommand`]s.
    pub fn handle_event(&mut self, event: ShellEvent, now: Instant) -> Commands {
        let cmds = self.dispatch_event(event, now);
        self.after(cmds, now)
    }

    /// The step every entry point (an event, a message, a timer) ends with:
    /// say what failed, then let each Autohide bar follow the windows.
    /// Handlers never call an entry point themselves, so it runs once.
    pub(super) fn after(&mut self, mut cmds: Commands, now: Instant) -> Commands {
        cmds.extend(self.say_failures(now));
        cmds.extend(self.sync_bar_clearance(now));
        self.sync_bar_titles(now);
        cmds
    }

    pub(super) fn sync_bar_titles(&mut self, now: Instant) {
        self.bar
            .sync_titles(&self.state, &self.registry.name_to_key, now);
    }

    /// Tell each Autohide bar whether a window wants its place: any tiled one on
    /// the workspace shown, or a floating one reaching under it.
    fn sync_bar_clearance(&mut self, now: Instant) -> Commands {
        if self.state.prefs.bar_mode != BarMode::Autohide {
            return Vec::new();
        }
        let state = &self.state;
        let clear: Vec<_> = state
            .outputs
            .iter()
            .filter_map(|output| {
                let key = *self.registry.name_to_key.get(&output.name)?;
                // With no workspaces known there is nothing to go by.
                let shown = state
                    .workspaces
                    .iter()
                    .find(|w| w.output == output.name && w.is_active)?
                    .id;
                let taken = state
                    .windows
                    .iter()
                    .any(|w| w.workspace_id == Some(shown) && w.covers_bar);
                Some((key, !taken && !state.overview_open))
            })
            .collect();
        clear
            .into_iter()
            .flat_map(|(key, clear)| self.bar.set_clear(key, clear, now))
            .collect()
    }

    pub(super) fn dispatch_event(&mut self, event: ShellEvent, now: Instant) -> Commands {
        match event {
            ShellEvent::NotSaved(what) => self.system_note(what, now),
            ShellEvent::LocalesRead(locales) => {
                self.state.catalog.locales = *locales;
                redraw()
            }
            ShellEvent::PrefsEdited => self.prefs_edited(now),
            ShellEvent::Written(written) => self.written(written, now),
            ShellEvent::NiriRead { job, files } => {
                self.niri_read(job, *files);
                redraw()
            }
            ShellEvent::NiriConfigLoaded => {
                self.config_reloaded();
                self.read_niri();
                Vec::new()
            }
            ShellEvent::NiriConfigFailed => {
                self.ask_niri_why();
                Vec::new()
            }
            ShellEvent::NiriRefused(reason) => {
                self.read_niri();
                self.system_note(format!("niri kept its old settings: {reason}"), now)
            }
            ShellEvent::NiriLost => Vec::new(),
            // A reload or a hotplug may have come and gone unheard.
            ShellEvent::NiriBack => {
                self.read_displays();
                self.config_reloaded();
                self.read_niri();
                Vec::new()
            }
            ShellEvent::Ipc { command, reply } => {
                let (response, cmds) = self.handle_ipc_command(command, now);
                let _ = reply.send(response);
                cmds
            }
            ShellEvent::SetBarMode(mode) => self.set_bar_mode(mode, now),
            ShellEvent::ToggleBarHidden => {
                let previous = self.state.prefs.bar_mode;
                let mode = self.state.toggle_bar_hidden();
                self.bar_mode_changed(previous != mode, now)
            }
            ShellEvent::ShowOsd { payload, output } => self.show_osd(payload, output),
            ShellEvent::HideOsd => {
                self.state.osd = None;
                vec![
                    AppCommand::CancelTimer(TimerTag::OsdHide),
                    AppCommand::RedrawAll,
                ]
            }
            ShellEvent::SetWallpaper { path, output } => self.set_wallpaper(path, output, now),
            ShellEvent::WallpaperReady { image } => self.wallpaper_ready(image, now),
            ShellEvent::WallpaperFailed { path, error } => {
                warn!(path = %path.display(), "wallpaper decode failed: {error}");
                self.wallpapers.on_decode_failed(&path);
                Vec::new()
            }
            ShellEvent::ApplyTheme {
                scheme,
                variant,
                mean_luminance,
            } => self.apply_theme(scheme, variant, mean_luminance),
            ShellEvent::SetReduceMotion(enabled) => self.set_reduce_motion(enabled, now),
            ShellEvent::Displays(displays) => self.displays_read(displays, now),
            ShellEvent::FocusedOutputChanged(output) => {
                self.state.focused_output = output;
                self.refresh_active_wallpaper();
                redraw()
            }
            ShellEvent::WorkspacesUpdated(workspaces) => {
                self.state.workspaces = workspaces;
                let mut cmds = self.prune_preview(now);
                cmds.extend(redraw());
                cmds
            }
            ShellEvent::FocusedWindowChanged(window) => {
                // A resize changes only the tile: nothing to redraw unless it
                // came to fill its screen or stopped.
                let outputs = &self.state.outputs;
                let shown = |w: &Option<crate::state::FocusedWindow>| {
                    w.as_ref().map(|w| {
                        (
                            w.id,
                            w.title.clone(),
                            w.app_id.clone(),
                            w.output.clone(),
                            w.fills(outputs),
                        )
                    })
                };
                let same = shown(&self.state.focused_window) == shown(&window);
                self.state.focused_window = window;
                if same {
                    return Vec::new();
                }
                self.refresh_pictures();
                redraw()
            }
            ShellEvent::WindowsUpdated(windows) => {
                let mut cmds = self.follow_attention(&windows, now);
                self.state.windows = windows;
                cmds.extend(self.prune_preview(now));
                cmds.extend(self.prune_switcher(now));
                self.refresh_pictures();
                cmds.extend(redraw());
                cmds
            }
            ShellEvent::AppsScanned { apps, terminal } => {
                self.state.apps = Arc::new(apps);
                self.state.terminal = terminal;
                self.refresh_pictures();
                redraw()
            }
            ShellEvent::KeyboardLayout { names, current } => {
                self.keyboard_layout_changed(names, current)
            }
            ShellEvent::WallpapersScanned(wallpapers) => self.wallpapers_scanned(wallpapers),
            ShellEvent::CastsChanged(casts) => {
                self.state.casts = casts;
                redraw()
            }
            ShellEvent::ScreenshotTaken(path) => self.screenshot_taken(path, now),
            ShellEvent::ScreenshotRead { path, details } => self.screenshot_read(&path, details),
            ShellEvent::OverviewChanged(open) => {
                self.state.overview_open = open;
                redraw()
            }
            ShellEvent::Service(event) => self.service_event(event, now),
            ShellEvent::Locker(event) => self.locker_event(event, now),
            ShellEvent::Panel {
                kind,
                action,
                output,
            } => self.panel_command(kind, action, output, now),
            ShellEvent::MiddlePaste(on) => {
                self.state.middle_paste = on;
                vec![AppCommand::RedrawAll]
            }
            ShellEvent::A11yRead(a11y) => {
                // GNOME Shell starts the screen reader at login when it is on.
                if a11y.screen_reader && !self.state.a11y.screen_reader {
                    crate::accessibility::screen_reader();
                }
                self.state.a11y = a11y;
                vec![AppCommand::RedrawAll]
            }
            ShellEvent::PictureReady(decoded) => {
                let key = decoded.key.clone();
                if !self.state.pictures.finish(decoded) {
                    return Vec::new();
                }
                self.redraw_for_picture(&key)
            }
            ShellEvent::Quit => vec![AppCommand::Quit],
        }
    }

    pub(super) fn set_bar_mode(&mut self, mode: BarMode, now: Instant) -> Commands {
        let changed = mode != self.state.prefs.bar_mode;
        self.state.set_bar_mode(mode);
        self.bar_mode_changed(changed, now)
    }

    fn bar_mode_changed(&mut self, changed: bool, now: Instant) -> Commands {
        if changed {
            self.sync_layer_rules();
        }
        let mut cmds = self.close_preview(now);
        cmds.extend(self.bar.on_mode_changed(self.state.prefs.bar_mode, now));
        cmds.push(AppCommand::RedrawAll);
        self.remember_prefs();
        cmds
    }

    pub(super) fn set_reduce_motion(&mut self, enabled: bool, now: Instant) -> Commands {
        self.state.prefs.reduce_motion = enabled;
        self.remember_prefs();
        self.desktop_setting(
            crate::accessibility::INTERFACE,
            "enable-animations",
            (!enabled).to_string(),
        );
        self.bar.set_reduce_motion(enabled, now);
        self.state.inbox.set_reduce_motion(enabled, now);
        vec![AppCommand::SetReduceMotion(enabled), AppCommand::RedrawAll]
    }

    pub(super) fn apply_theme(
        &mut self,
        scheme: Option<Box<Scheme>>,
        variant: Option<Variant>,
        mean_luminance: Option<f32>,
    ) -> Commands {
        let next_variant = variant.unwrap_or(self.state.theme.variant);
        let next_scheme = match scheme {
            Some(boxed) => *boxed,
            None if next_variant != self.state.theme.variant => self.scheme_for(next_variant),
            None => self.state.theme.scheme,
        };
        let scheme_changed = next_scheme != self.state.theme.scheme;
        let variant_changed = next_variant != self.state.theme.variant;
        self.state.theme = Theme {
            scheme: next_scheme,
            variant: next_variant,
        };
        self.state.prefs.variant = next_variant;
        if let Some(lum) = mean_luminance {
            self.state.wallpaper.mean_luminance = lum;
        }
        if scheme_changed || variant_changed {
            self.sync_external_theme();
        }
        if variant_changed {
            self.sync_layer_rules();
        }
        self.remember_prefs();
        redraw()
    }

    /// `output` if it is connected, otherwise the focused one.
    pub(super) fn resolve_output(&self, output: Option<String>) -> Option<String> {
        output
            .filter(|name| self.state.outputs.iter().any(|o| o.name == *name))
            .or_else(|| self.state.target_output_name().map(str::to_owned))
    }

    pub(super) fn show_osd(&mut self, payload: OsdPayload, output: Option<String>) -> Commands {
        let Some(target) = self.resolve_output(output) else {
            return Vec::new();
        };

        let hold = payload.hold();
        // Payload switches and mid-exit revivals morph in place: the surface id
        // never changes, so the compositor keeps the same layer surface.
        match self.state.osd.as_mut() {
            Some(osd) => osd.show(payload, target),
            None => self.state.osd = Some(OsdState::new(payload, target)),
        }

        // Re-arming the same tag refreshes the hold deadline on every event.
        let tag = TimerTag::OsdHide;
        vec![
            hold.map_or(AppCommand::CancelTimer(tag), |delay| {
                AppCommand::ScheduleTimer { tag, delay }
            }),
            AppCommand::RedrawAll,
        ]
    }

    pub(super) fn hide_osd(&mut self) -> Commands {
        let Some(osd) = self.state.osd.as_mut().filter(|o| o.visible) else {
            return Vec::new();
        };
        osd.visible = false;
        redraw()
    }

    pub(super) fn reconcile_outputs(&mut self, outputs: &[OutputInfo], now: Instant) -> Commands {
        // Built-in panels have a backlight; the others are asked over DDC.
        let external = |outputs: &[OutputInfo]| -> Vec<String> {
            let built_in = ["eDP", "LVDS", "DSI"];
            outputs
                .iter()
                .map(|o| o.name.clone())
                .filter(|name| !built_in.iter().any(|kind| name.starts_with(kind)))
                .collect()
        };
        if external(outputs) != external(&self.state.outputs) {
            self.tell(triton_services::Command::DetectMonitors);
        }
        self.state.outputs = outputs.to_vec();
        let mut cmds = self.sync_output_registry(outputs, now);

        let connected: HashSet<&str> = outputs.iter().map(|o| o.name.as_str()).collect();

        // Keep focused_output valid across hotplug removal.
        let focused_valid = self
            .state
            .focused_output
            .as_deref()
            .is_some_and(|name| connected.contains(name));
        if !focused_valid {
            self.state.focused_output = outputs.first().map(|o| o.name.clone());
        }

        // What was on a screen that went: its surface went with it, and
        // `on_surface_removed` can no longer name the output, so each is moved
        // or dropped here. The OSD, the switcher and the screenshot card move
        // to the focused screen; the preview and a panel hang from that
        // screen's bar and go.
        let to = self.state.focused_output.clone();
        let to = to.as_deref();
        rehome(&mut self.state.osd, &connected, to);
        rehome(&mut self.state.switcher, &connected, to);
        if rehome(&mut self.state.screenshot, &connected, to) {
            self.refresh_pictures();
        }
        if gone(self.state.preview.as_ref(), &connected) {
            cmds.extend(self.close_preview(now));
            self.state.preview = None;
        }
        if gone(self.state.panel.as_ref(), &connected) {
            cmds.extend(self.drop_panel(now));
        }
        if self
            .toasts_output
            .as_deref()
            .is_some_and(|name| !connected.contains(name))
        {
            self.toasts_output = to
                .filter(|_| self.state.inbox.has_toasts())
                .map(str::to_owned);
        }

        self.refresh_wallpaper_targets(now);
        self.refresh_active_wallpaper();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn sync_output_registry(
        &mut self,
        outputs: &[OutputInfo],
        now: Instant,
    ) -> Commands {
        let active_names: HashSet<&str> = outputs.iter().map(|o| o.name.as_str()).collect();
        self.registry
            .name_to_key
            .retain(|name, _| active_names.contains(name.as_str()));
        self.registry
            .key_to_name
            .retain(|_, name| active_names.contains(name.as_str()));

        for output in outputs {
            if !self.registry.name_to_key.contains_key(&output.name) {
                let key = OutputKey(self.registry.next_output_key);
                self.registry.next_output_key += 1;
                self.registry.name_to_key.insert(output.name.clone(), key);
                self.registry.key_to_name.insert(key, output.name.clone());
            }
        }

        let active_keys: HashSet<OutputKey> = self.registry.key_to_name.keys().copied().collect();
        self.wallpapers.retain_outputs(|k| active_keys.contains(k));
        self.bar
            .sync_outputs(&active_keys, self.state.prefs.reduce_motion, now)
    }
    pub(super) fn redraw_bars(&self) -> Commands {
        if self.state.prefs.bar_mode == BarMode::Hidden {
            return Vec::new();
        }
        self.state
            .outputs
            .iter()
            .filter_map(|o| self.registry.name_to_key.get(&o.name).copied())
            .map(|output| {
                AppCommand::Redraw(SurfaceId {
                    role: SurfaceRole::Bar,
                    output,
                })
            })
            .collect()
    }

    pub(super) fn redraw_panel(&self, kind: PanelKind) -> Option<AppCommand<SurfaceId, TimerTag>> {
        let panel = self.state.panel.as_ref().filter(|p| p.kind() == kind)?;
        self.surface_id(kind.role(), &panel.output)
            .map(AppCommand::Redraw)
    }

    pub(super) fn redraw_for_clock(&self) -> Commands {
        let mut cmds = self.redraw_bars();
        cmds.extend(self.redraw_panel(PanelKind::Centre));
        cmds
    }

    pub(super) fn redraw_for_media_tick(&self) -> Commands {
        self.redraw_panel(PanelKind::Centre).into_iter().collect()
    }

    pub(super) fn redraw_for_stats(&self) -> Commands {
        let mut cmds = self.redraw_bars();
        cmds.extend(self.redraw_panel(PanelKind::Stats));
        cmds.extend(self.redraw_panel(PanelKind::QuickSettings));
        if self.state.system_monitor.is_some() {
            cmds.push(AppCommand::Redraw(super::system_monitor::WINDOW));
        }
        cmds
    }

    pub(super) fn redraw_for_processes(&self) -> Commands {
        let mut cmds = Vec::new();
        if self.state.system_monitor.is_some() {
            cmds.push(AppCommand::Redraw(super::system_monitor::WINDOW));
        }
        cmds.extend(self.redraw_panel(PanelKind::Stats));
        cmds
    }

    fn redraw_for_picture(&self, key: &crate::pictures::PictureKey) -> Commands {
        use crate::pictures::PictureKey;
        let mut cmds = Vec::new();
        let toasts = || {
            self.toasts_output
                .as_deref()
                .and_then(|out| self.surface_id(SurfaceRole::Toasts, out))
                .map(AppCommand::Redraw)
        };
        match key {
            PictureKey::Thumbnail(_) | PictureKey::Sample(_) => {
                cmds.extend(self.redraw_panel(PanelKind::Wallpapers));
            }
            PictureKey::Hero(_) => {
                if self.state.settings.is_some() {
                    cmds.push(AppCommand::Redraw(super::settings::WINDOW));
                }
            }
            PictureKey::Shot(_) => {
                if let Some(shot) = self.state.screenshot.as_ref()
                    && let Some(id) = self.surface_id(SurfaceRole::Screenshot, &shot.output)
                {
                    cmds.push(AppCommand::Redraw(id));
                }
            }
            PictureKey::Clip(_) => {
                cmds.extend(self.redraw_panel(PanelKind::Clipboard));
            }
            PictureKey::AppIcon { .. } | PictureKey::TrayPixels(..) => {
                cmds.extend(self.redraw_panel(PanelKind::Tray));
                cmds.extend(self.redraw_bars());
            }
            PictureKey::Pixels(..) => {
                cmds.extend(toasts());
                cmds.extend(self.redraw_panel(PanelKind::Notifications));
            }
            PictureKey::File(_) => {
                cmds.extend(self.redraw_bars());
                cmds.extend(self.redraw_panel(PanelKind::Centre));
                cmds.extend(self.redraw_panel(PanelKind::Notifications));
                cmds.extend(toasts());
                if let Some(osd) = self.state.osd.as_ref()
                    && let Some(id) = self.surface_id(SurfaceRole::Osd, &osd.output)
                {
                    cmds.push(AppCommand::Redraw(id));
                }
                if self.state.settings.is_some() {
                    cmds.push(AppCommand::Redraw(super::settings::WINDOW));
                }
            }
            PictureKey::Icon(_) => {
                cmds.extend(self.redraw_bars());
                cmds.extend(self.redraw_panel(PanelKind::Launcher));
                cmds.extend(self.redraw_panel(PanelKind::Tray));
                cmds.extend(self.redraw_panel(PanelKind::Notifications));
                cmds.extend(toasts());
                if let Some(preview) = self.state.preview.as_ref()
                    && let Some(id) = self.surface_id(SurfaceRole::Preview, &preview.output)
                {
                    cmds.push(AppCommand::Redraw(id));
                }
                if let Some(switcher) = self.state.switcher.as_ref()
                    && let Some(id) = self.surface_id(SurfaceRole::Switcher, &switcher.output)
                {
                    cmds.push(AppCommand::Redraw(id));
                }
            }
        }
        cmds
    }
}

pub(super) fn redraw() -> Commands {
    vec![AppCommand::RedrawAll]
}

/// Something on screen for a while on one output: the OSD, the switcher, the
/// screenshot card, the preview or a panel.
trait OnOutput {
    fn output(&self) -> &str;
    fn output_mut(&mut self) -> &mut String;
    /// Still wanted, not leaving.
    fn is_up(&self) -> bool;
}

impl OnOutput for OsdState {
    fn output(&self) -> &str {
        &self.output
    }
    fn output_mut(&mut self) -> &mut String {
        &mut self.output
    }
    fn is_up(&self) -> bool {
        self.visible
    }
}

impl OnOutput for crate::surfaces::switcher::Switcher {
    fn output(&self) -> &str {
        &self.output
    }
    fn output_mut(&mut self) -> &mut String {
        &mut self.output
    }
    fn is_up(&self) -> bool {
        self.open
    }
}

impl OnOutput for crate::surfaces::screenshot::Shot {
    fn output(&self) -> &str {
        &self.output
    }
    fn output_mut(&mut self) -> &mut String {
        &mut self.output
    }
    fn is_up(&self) -> bool {
        self.open
    }
}

impl OnOutput for crate::surfaces::preview::Preview {
    fn output(&self) -> &str {
        &self.output
    }
    fn output_mut(&mut self) -> &mut String {
        &mut self.output
    }
    fn is_up(&self) -> bool {
        self.open
    }
}

impl OnOutput for crate::surfaces::panel::Panel {
    fn output(&self) -> &str {
        &self.output
    }
    fn output_mut(&mut self) -> &mut String {
        &mut self.output
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
}

/// Whether `shown` is on an output that is no longer connected.
fn gone<T: OnOutput>(shown: Option<&T>, connected: &HashSet<&str>) -> bool {
    shown.is_some_and(|t| !connected.contains(t.output()))
}

/// Move what `slot` shows off an output that is gone: if it is still up, to
/// `to`; if it was leaving, or there is nowhere to go, it is dropped. `true`
/// when it was dropped.
fn rehome<T: OnOutput>(slot: &mut Option<T>, connected: &HashSet<&str>, to: Option<&str>) -> bool {
    if !gone(slot.as_ref(), connected) {
        return false;
    }
    match (slot.as_mut(), to) {
        (Some(shown), Some(to)) if shown.is_up() => {
            to.clone_into(shown.output_mut());
            false
        }
        _ => {
            *slot = None;
            true
        }
    }
}
