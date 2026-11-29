//! The seam to the system: commands go out, updates come back, and changes
//! worth announcing raise the OSD.
//!
//! The fake backend answers its own commands so every control works without a
//! machine behind it.

use std::collections::HashSet;
use std::thread;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;
use triton_services::{Command, Event, SystemState, Update, apps, fake, xdg};

use super::events::redraw;
use super::{SurfaceId, TritonShell};
use crate::niri_ipc::NiriAction;
use crate::osd::OsdPayload;
use crate::panel::{PanelKind, PanelView, quick_settings};
use crate::pictures::{self, PictureKey};
use crate::state::{BackendMode, ShellEvent};

type Commands = Vec<AppCommand<SurfaceId>>;

/// Charge at or below which a discharging battery warns.
const LOW_BATTERY: u8 = 15;

/// Commands whose outcome is certain enough to show before the service
/// confirms it, so sliders and switches follow the finger.
fn is_optimistic(command: &Command) -> bool {
    matches!(
        command,
        Command::SetVolume(_)
            | Command::SetMuted(_)
            | Command::SetMicVolume(_)
            | Command::SetMicMuted(_)
            | Command::SetBrightness(_)
            | Command::SetNightLight(_)
            | Command::SetPowerProfile(_)
            | Command::SetOutput(_)
            | Command::SetInput(_)
    )
}

/// The OSD worth showing for the difference between `old` and `new`. Values
/// appearing for the first time are not news.
fn announcement(old: &SystemState, new: &SystemState) -> Option<OsdPayload> {
    let (was, is) = (&old.audio, &new.audio);
    if was.available && is.available {
        if was.mic_muted != is.mic_muted {
            return Some(OsdPayload::Mic {
                muted: is.mic_muted,
            });
        }
        if (was.volume, was.muted) != (is.volume, is.muted) {
            return Some(OsdPayload::Volume {
                level: f32::from(is.volume) / 100.0,
                muted: is.muted,
            });
        }
    }
    if let (Some(was), Some(is)) = (old.brightness, new.brightness)
        && was != is
    {
        return Some(OsdPayload::Brightness {
            level: f32::from(is) / 100.0,
        });
    }
    if let (Some(was), Some(is)) = (old.power.battery, new.power.battery) {
        let low = |b: triton_services::Battery| !b.charging && b.percent <= LOW_BATTERY;
        if low(is) && !low(was) {
            return Some(OsdPayload::LowBattery {
                percent: is.percent,
            });
        }
    }
    None
}

impl TritonShell {
    /// Ask the system to do something.
    pub(super) fn send(&mut self, command: Command, now: Instant) -> Commands {
        if let Some(services) = self.services.clone() {
            let updates = if is_optimistic(&command) {
                fake::apply(&self.state.system, &command)
            } else {
                Vec::new()
            };
            services.send(command);
            return self.apply_updates(updates, now);
        }
        if self.simulated_services {
            let updates = fake::apply(&self.state.system, &command);
            self.sent_commands.push(command);
            return self.apply_updates(updates, now);
        }
        warn!(?command, "no services to run command");
        Vec::new()
    }

    pub(super) fn niri_action(&mut self, action: NiriAction) {
        if let Some(sink) = &self.niri_sink {
            sink.send(action);
        } else if self.state.backend == BackendMode::Fake {
            self.sent_actions.push(action);
        }
    }

    pub(super) fn service_event(&mut self, event: Event, now: Instant) -> Commands {
        match event {
            Event::Update(update) => self.apply_updates(vec![update], now),
            Event::LogOut => {
                self.niri_action(NiriAction::Quit);
                Vec::new()
            }
            Event::SessionActionFailed(action) => {
                warn!(?action, "session action failed");
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn apply_updates(&mut self, updates: Vec<Update>, now: Instant) -> Commands {
        if updates.is_empty() {
            return Vec::new();
        }
        let before = self.state.system.clone();
        let mut changed = false;
        for update in updates {
            changed |= self.state.system.apply(update);
        }
        if !changed {
            return Vec::new();
        }
        if let Some(panel) = &mut self.state.panel
            && let PanelView::QuickSettings(view) = &mut panel.view
        {
            view.sync(&self.state.system);
        }
        self.refresh_pictures();

        // Quick Settings already shows the level being changed.
        let watching = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.kind() == PanelKind::QuickSettings);
        let payload = announcement(&before, &self.state.system)
            .filter(|p| !watching || matches!(p, OsdPayload::LowBattery { .. }));
        let mut cmds = payload.map_or_else(Vec::new, |p| self.show_osd(p, None, now));
        cmds.extend(redraw());
        cmds
    }

    pub(super) fn keyboard_layout_changed(&mut self, name: String, now: Instant) -> Commands {
        let switched = self
            .keyboard_layout
            .as_ref()
            .is_some_and(|old| *old != name);
        self.keyboard_layout = Some(name.clone());
        if switched {
            self.show_osd(OsdPayload::KeyboardLayout { name }, None, now)
        } else {
            Vec::new()
        }
    }

    /// Read the installed applications off the UI thread. The fake backend
    /// keeps its own set.
    pub(super) fn scan_apps(&self) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let Some(sender) = self.event_sender.clone() else {
            return;
        };
        let spawned = thread::Builder::new()
            .name("triton-apps".to_owned())
            .spawn(move || {
                let env = apps::Environment::current();
                let _ = sender.send(ShellEvent::AppsScanned {
                    apps: apps::scan_in(&xdg::data_dirs(), &env),
                    terminal: env.terminal(),
                    clipboard: env.has_program("wl-copy"),
                });
            });
        if let Err(err) = spawned {
            warn!(%err, "failed to spawn the application scan");
        }
    }

    /// Pictures some surface wants right now.
    fn wanted_pictures(&self) -> HashSet<PictureKey> {
        let mut wanted: HashSet<_> = quick_settings::pictures(&self.state.system)
            .into_iter()
            .collect();
        // The fake backend never reads the host's icon theme.
        if self.state.backend != BackendMode::RealServices {
            return wanted;
        }
        if let Some(app_id) = self
            .state
            .focused_window
            .as_ref()
            .and_then(|w| w.app_id.as_deref())
            && let Some(icon) =
                apps::find_by_app_id(&self.state.apps, app_id).and_then(|a| a.icon.clone())
        {
            wanted.insert(PictureKey::Icon(icon));
        }
        if let Some(panel) = &self.state.panel
            && let PanelView::Launcher(view) = &panel.view
        {
            wanted.extend(view.pictures(&self.state));
        }
        wanted
    }

    /// Decode any picture newly needed: on a worker when there is an event
    /// loop to report to, inline for headless runs.
    pub(super) fn refresh_pictures(&mut self) {
        let wanted = self.wanted_pictures();
        for key in self.state.pictures.retain(wanted) {
            let Some(sender) = self.event_sender.clone() else {
                self.state.pictures.finish(pictures::decode(key));
                continue;
            };
            let spawned = thread::Builder::new()
                .name("triton-picture".to_owned())
                .spawn(move || {
                    let _ = sender.send(ShellEvent::PictureReady(pictures::decode(key)));
                });
            if let Err(err) = spawned {
                warn!(%err, "failed to spawn picture decode");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_readings_are_not_announced() {
        assert_eq!(announcement(&SystemState::default(), &fake::state()), None);
    }

    #[test]
    fn changes_are_announced_once_each() {
        let old = fake::state();
        assert_eq!(announcement(&old, &old), None);

        let mut new = old.clone();
        new.audio.volume = 40;
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::Volume {
                level: 0.4,
                muted: false
            })
        );

        let mut new = old.clone();
        new.brightness = Some(10);
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::Brightness { level: 0.1 })
        );

        let mut new = old.clone();
        if let Some(battery) = &mut new.power.battery {
            battery.percent = 15;
            battery.charging = false;
        }
        assert_eq!(
            announcement(&old, &new),
            Some(OsdPayload::LowBattery { percent: 15 })
        );
        assert_eq!(announcement(&new, &new), None);
    }
}
