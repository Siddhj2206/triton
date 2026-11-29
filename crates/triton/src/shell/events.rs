//! Intake of external [`ShellEvent`]s, output hotplug and the OSD.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use tracing::warn;
use triton_design::color::{Scheme, Variant};
use triton_engine::{AppCommand, OutputInfo, Theme};

use super::{SurfaceId, TritonShell};
use crate::osd::{self, OsdPayload, OsdState};
use crate::state::{BarMode, OutputKey, ShellEvent};
use crate::theme_pipeline;
use crate::timer::TimerTag;

type Commands = Vec<AppCommand<SurfaceId>>;

impl TritonShell {
    /// Handle an external [`ShellEvent`] and return resulting [`AppCommand`]s.
    pub fn handle_event(&mut self, event: ShellEvent, now: Instant) -> Commands {
        match event {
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
            ShellEvent::ShowOsd { payload, output } => self.show_osd(payload, output, now),
            ShellEvent::HideOsd => {
                self.state.osd = None;
                vec![
                    AppCommand::CancelTimer(TimerTag::OsdHide.to_u32()),
                    AppCommand::CancelTimer(TimerTag::OsdReap.to_u32()),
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
            ShellEvent::OutputsChanged(outputs) => self.reconcile_outputs(&outputs, now),
            ShellEvent::FocusedOutputChanged(output) => {
                self.state.focused_output = output;
                self.refresh_active_wallpaper();
                redraw()
            }
            ShellEvent::WorkspacesUpdated(workspaces) => {
                self.state.workspaces = workspaces;
                redraw()
            }
            ShellEvent::FocusedWindowChanged(window) => {
                self.state.focused_window = window;
                self.refresh_pictures();
                redraw()
            }
            ShellEvent::WindowsUpdated(windows) => {
                self.state.windows = windows;
                self.refresh_pictures();
                redraw()
            }
            ShellEvent::AppsScanned { apps, terminal } => {
                self.state.apps = Arc::new(apps);
                self.state.terminal = terminal;
                self.refresh_pictures();
                redraw()
            }
            ShellEvent::KeyboardLayout(name) => self.keyboard_layout_changed(name, now),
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
            ShellEvent::Panel {
                kind,
                action,
                output,
            } => self.panel_command(kind, action, output, now),
            ShellEvent::PictureReady(decoded) => {
                self.state.pictures.finish(decoded);
                redraw()
            }
            ShellEvent::Quit => vec![AppCommand::Quit],
        }
    }

    fn set_bar_mode(&mut self, mode: BarMode, now: Instant) -> Commands {
        let changed = mode != self.state.bar_mode;
        self.state.set_bar_mode(mode);
        self.bar_mode_changed(changed, now)
    }

    fn bar_mode_changed(&mut self, changed: bool, now: Instant) -> Commands {
        if changed {
            self.sync_layer_rules();
        }
        let mut cmds = self.bar.on_mode_changed(self.state.bar_mode, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn set_reduce_motion(&mut self, enabled: bool, now: Instant) -> Commands {
        self.state.reduce_motion = enabled;
        self.wallpapers.set_reduce_motion(enabled);
        self.bar.set_reduce_motion(enabled, now);
        if let Some(osd) = &mut self.state.osd {
            osd.set_reduce_motion(enabled, now);
        }
        if let Some(panel) = &mut self.state.panel {
            panel.presence.set_reduce_motion(enabled, now);
        }
        if let Some(shot) = &mut self.state.screenshot {
            shot.presence.set_reduce_motion(enabled, now);
        }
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
            None if next_variant != self.state.theme.variant => {
                match self.state.wallpaper.active_image.as_ref() {
                    Some(img) => theme_pipeline::extract_scheme(&img.data, next_variant),
                    None => Scheme::reference(next_variant),
                }
            }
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
        redraw()
    }

    /// `output` if it is connected, otherwise the focused one.
    pub(super) fn resolve_output(&self, output: Option<String>) -> Option<String> {
        output
            .filter(|name| self.state.outputs.iter().any(|o| o.name == *name))
            .or_else(|| self.state.target_output_name().map(str::to_owned))
    }

    pub(super) fn show_osd(
        &mut self,
        payload: OsdPayload,
        output: Option<String>,
        now: Instant,
    ) -> Commands {
        let Some(target) = self.resolve_output(output) else {
            return Vec::new();
        };

        let hold = payload.hold();
        // Payload switches and mid-exit revivals morph in place: the surface id
        // never changes, so the compositor keeps the same layer surface.
        match self.state.osd.as_mut() {
            Some(osd) => osd.show(payload, target, now),
            None => {
                self.state.osd = Some(OsdState::entering(
                    payload,
                    target,
                    self.state.reduce_motion,
                    now,
                ));
            }
        }

        // Re-arming the same tag refreshes the hold deadline on every event.
        let tag = TimerTag::OsdHide.to_u32();
        vec![
            hold.map_or(AppCommand::CancelTimer(tag), |delay| {
                AppCommand::ScheduleTimer { tag, delay }
            }),
            AppCommand::RedrawAll,
        ]
    }

    pub(super) fn hide_osd(&mut self, now: Instant) -> Commands {
        let Some(osd) = self.state.osd.as_mut().filter(|o| !o.is_exiting()) else {
            return Vec::new();
        };
        osd.dismiss(now);
        vec![
            AppCommand::ScheduleTimer {
                tag: TimerTag::OsdReap.to_u32(),
                delay: osd::OSD_REAP_INTERVAL,
            },
            AppCommand::RedrawAll,
        ]
    }

    pub(super) fn reap_osd(&mut self, now: Instant) -> Commands {
        // Revived mid-exit: a stale reap is a no-op.
        let Some(osd) = self.state.osd.as_ref().filter(|o| o.is_exiting()) else {
            return Vec::new();
        };
        if osd.is_settled(now) {
            self.state.osd = None;
            redraw()
        } else {
            vec![AppCommand::ScheduleTimer {
                tag: TimerTag::OsdReap.to_u32(),
                delay: osd::OSD_REAP_INTERVAL,
            }]
        }
    }

    pub(super) fn reconcile_outputs(&mut self, outputs: &[OutputInfo], now: Instant) -> Commands {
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
