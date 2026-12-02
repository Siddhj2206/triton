//! Intake of external [`ShellEvent`]s, output hotplug and the OSD.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use tracing::warn;
use triton_design::color::{Scheme, Variant};
use triton_engine::{AppCommand, OutputInfo, Theme};

use super::{SurfaceId, TritonShell};
use crate::osd::{OsdPayload, OsdState};
use crate::state::{BarMode, OutputKey, ShellEvent};
use crate::timer::TimerTag;

pub(super) type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Handle an external [`ShellEvent`] and return resulting [`AppCommand`]s.
    pub fn handle_event(&mut self, event: ShellEvent, now: Instant) -> Commands {
        let mut cmds = self.dispatch_event(event, now);
        cmds.extend(self.say_failures(now));
        cmds.extend(self.sync_bar_clearance(now));
        cmds
    }

    /// Tell each Autohide bar whether a window wants its place: any tiled one on
    /// the workspace shown, or a floating one reaching under it.
    fn sync_bar_clearance(&mut self, now: Instant) -> Commands {
        if self.state.bar_mode != BarMode::Autohide {
            return Vec::new();
        }
        let state = &self.state;
        let clear: Vec<_> = state
            .outputs
            .iter()
            .filter_map(|output| {
                let key = *self.name_to_key.get(&output.name)?;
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

    fn dispatch_event(&mut self, event: ShellEvent, now: Instant) -> Commands {
        match event {
            ShellEvent::NotSaved(what) => self.system_note(what, now),
            ShellEvent::LocalesRead(locales) => {
                self.state.locales = *locales;
                redraw()
            }
            ShellEvent::PrefsEdited => self.reload_prefs(now),
            ShellEvent::NiriConfigLoaded => self.reread_niri(),
            ShellEvent::Ipc { command, reply } => {
                let (response, cmds) = self.handle_ipc_command(command, now);
                let _ = reply.send(response);
                cmds
            }
            ShellEvent::SetBarMode(mode) => self.set_bar_mode(mode, now),
            ShellEvent::ToggleBarHidden => {
                let previous = self.state.bar_mode;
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
            ShellEvent::OutputsChanged(outputs) => {
                let mut cmds = self.reconcile_outputs(&outputs, now);
                cmds.extend(self.outputs_changed(now));
                cmds
            }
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
                self.state.focused_window = window;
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
            ShellEvent::Locker(event) => {
                self.locker_event(event, now);
                Vec::new()
            }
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
                    crate::accessibility::screen_reader(true);
                }
                self.state.a11y = a11y;
                vec![AppCommand::RedrawAll]
            }
            ShellEvent::PictureReady(decoded) => {
                self.state.pictures.finish(decoded);
                redraw()
            }
            ShellEvent::Quit => vec![AppCommand::Quit],
        }
    }

    pub(super) fn set_bar_mode(&mut self, mode: BarMode, now: Instant) -> Commands {
        let changed = mode != self.state.bar_mode;
        self.state.set_bar_mode(mode);
        self.bar_mode_changed(changed, now)
    }

    fn bar_mode_changed(&mut self, changed: bool, now: Instant) -> Commands {
        if changed {
            self.sync_layer_rules();
        }
        let mut cmds = self.close_preview(now);
        cmds.extend(self.bar.on_mode_changed(self.state.bar_mode, now));
        cmds.push(AppCommand::RedrawAll);
        self.remember_prefs();
        cmds
    }

    pub(super) fn set_reduce_motion(&mut self, enabled: bool, now: Instant) -> Commands {
        self.state.reduce_motion = enabled;
        self.remember_prefs();
        if self.state.backend == crate::BackendMode::RealServices {
            crate::accessibility::animations(!enabled);
        }
        self.wallpapers.set_reduce_motion(enabled);
        self.bar.set_reduce_motion(enabled, now);
        self.state.inbox.set_reduce_motion(enabled, now);
        vec![AppCommand::SetReduceMotion(enabled), AppCommand::RedrawAll]
    }

    fn apply_theme(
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

        // Keep active OSD bound to a connected output (or clear if none left).
        if let Some(osd) = &mut self.state.osd
            && !connected.contains(osd.output.as_str())
        {
            if let Some(fallback) = &self.state.focused_output {
                osd.output.clone_from(fallback);
            } else {
                self.state.osd = None;
            }
        }

        // A panel goes away with its output.
        if self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| !connected.contains(p.output.as_str()))
        {
            cmds.extend(self.drop_panel(now));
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
        self.name_to_key
            .retain(|name, _| active_names.contains(name.as_str()));
        self.key_to_name
            .retain(|_, name| active_names.contains(name.as_str()));

        for output in outputs {
            if !self.name_to_key.contains_key(&output.name) {
                let key = OutputKey(self.next_output_key);
                self.next_output_key += 1;
                self.name_to_key.insert(output.name.clone(), key);
                self.key_to_name.insert(key, output.name.clone());
            }
        }

        let active_keys: HashSet<OutputKey> = self.key_to_name.keys().copied().collect();
        self.wallpapers.retain_outputs(|k| active_keys.contains(k));
        self.bar
            .sync_outputs(&active_keys, self.state.reduce_motion, now)
    }
}

pub(super) fn redraw() -> Commands {
    vec![AppCommand::RedrawAll]
}
