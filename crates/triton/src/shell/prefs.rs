//! The choices that outlast the session, and the colours they decide.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tracing::warn;
use triton_design::color::{Scheme, Variant};
use triton_engine::AppCommand;

use super::events::redraw;
use super::{SurfaceId, TritonShell};
use crate::notice_apps::NoticeApps;
use crate::prefs::{Accent, Prefs, SuspendAfter, seed_color};
use crate::theme_pipeline;

type Commands = Vec<AppCommand<SurfaceId>>;

impl TritonShell {
    fn prefs(&self) -> Prefs {
        Prefs {
            variant: self.state.theme.variant,
            accent: self.state.accent,
            reduce_motion: self.state.reduce_motion,
            bar_mode: self.state.bar_mode,
            reveal_delay: self.state.reveal_delay,
            key_hints: self.state.key_hints,
            suspend: self.state.suspend,
            dim_after: self.state.dim_after,
            blank_after: self.state.blank_after,
            lid_suspends: self.state.lid_suspends,
            theme_schedule: self.state.theme_schedule,
            night_light: self.state.night_light_wanted,
            night_schedule: self.state.night_schedule,
            night_temperature: self.state.night_temperature,
            auto_lock: self.state.auto_lock,
            lock_delay: self.state.lock_delay,
            lock_on_suspend: self.state.lock_on_suspend,
            lock_notifications: self.state.lock_notifications,
            twelve_hour: self.state.twelve_hour,
            auto_zone: self.state.auto_zone,
        }
    }

    /// Keep the user's choices in `file`, and start with what it holds.
    pub fn set_prefs_file(&mut self, file: PathBuf) {
        let prefs = Prefs::load(&file);
        let now = Instant::now();
        self.state.theme.variant = prefs.variant;
        self.state.accent = prefs.accent;
        self.state.theme.scheme = self.scheme_for(prefs.variant);
        // There is nothing on screen yet for these to move.
        let _ = self.set_reduce_motion(prefs.reduce_motion, now);
        let _ = self.set_bar_mode(prefs.bar_mode, now);
        self.state.reveal_delay = prefs.reveal_delay;
        self.bar.set_reveal_delay(prefs.reveal_delay);
        self.state.key_hints = prefs.key_hints;
        self.state.suspend = prefs.suspend;
        self.state.dim_after = prefs.dim_after;
        self.state.blank_after = prefs.blank_after;
        self.state.lid_suspends = prefs.lid_suspends;
        self.state.theme_schedule = prefs.theme_schedule;
        self.state.night_light_wanted = prefs.night_light;
        self.state.night_schedule = prefs.night_schedule;
        self.state.night_temperature = prefs.night_temperature;
        self.state.auto_lock = prefs.auto_lock;
        self.state.lock_delay = prefs.lock_delay;
        self.state.lock_on_suspend = prefs.lock_on_suspend;
        self.state.lock_notifications = prefs.lock_notifications;
        self.use_twelve_hour(prefs.twelve_hour);
        self.state.auto_zone = prefs.auto_zone;
        if let Some(dir) = file.parent() {
            self.state.notice_apps = NoticeApps::load(dir.join("notifications.kdl"));
        }
        self.prefs_file = Some((file, prefs));
    }

    /// Write the choices down if any has changed.
    pub(super) fn remember_prefs(&mut self) {
        let prefs = self.prefs();
        let Some((file, held)) = &mut self.prefs_file else {
            return;
        };
        if *held == prefs {
            return;
        }
        let before = std::mem::replace(held, prefs);
        if let Err(err) = prefs.save(&before, file) {
            warn!(%err, path = %file.display(), "failed to save the settings");
            // Still unwritten, so the next choice writes it too.
            *held = before;
            self.unsaid.push("Could not save the settings");
        }
    }

    /// The scheme the accent and the wallpaper give in `variant`.
    pub(super) fn scheme_for(&self, variant: Variant) -> Scheme {
        match self.state.accent {
            Accent::Seed(seed) => theme_pipeline::scheme_from_seed(seed_color(seed), variant),
            Accent::Wallpaper => self.state.wallpaper.active_image.as_ref().map_or_else(
                || Scheme::reference(variant),
                |image| theme_pipeline::extract_scheme(&image.data, variant),
            ),
        }
    }

    pub(super) fn set_accent(&mut self, accent: Accent) -> Commands {
        self.state.accent = accent;
        let scheme = self.scheme_for(self.state.theme.variant);
        if scheme != self.state.theme.scheme {
            self.state.theme.scheme = scheme;
            self.sync_external_theme();
        }
        self.remember_prefs();
        redraw()
    }

    pub(super) fn set_suspend(&mut self, suspend: SuspendAfter) -> Commands {
        self.state.suspend = suspend;
        self.remember_prefs();
        redraw()
    }

    pub(super) fn set_idle(&mut self, dim_after: u32, blank_after: u32) -> Commands {
        self.state.dim_after = dim_after;
        self.state.blank_after = blank_after;
        self.remember_prefs();
        redraw()
    }

    pub(super) fn set_lid(&mut self, suspends: bool) -> Commands {
        self.state.lid_suspends = suspends;
        self.hold_keys();
        self.remember_prefs();
        redraw()
    }

    pub(super) fn set_reveal(&mut self, delay: Duration) -> Commands {
        self.state.reveal_delay = delay;
        self.bar.set_reveal_delay(delay);
        self.remember_prefs();
        redraw()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::state::BackendMode;

    #[test]
    fn settings_that_cannot_be_written_are_said_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A file where the directory should be.
        std::fs::write(dir.path().join("triton"), "").expect("block");
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut held = shell.prefs();
        held.key_hints = !held.key_hints;
        shell.prefs_file = Some((dir.path().join("triton/config.kdl"), held));
        let now = Instant::now();
        for _ in 0..2 {
            shell.remember_prefs();
            let _ = shell.say_failures(now);
        }
        assert_eq!(shell.state().inbox.toasts().count(), 1);
    }
}
