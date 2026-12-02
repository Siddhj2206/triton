//! The choices that outlast the session, and the colours they decide.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use triton_design::color::{Scheme, Variant};
use triton_engine::AppCommand;

use super::events::redraw;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::notice_apps::NoticeApps;
use crate::prefs::{Accent, Prefs, SuspendAfter, seed_color};
use crate::state::ShellEvent;
use crate::theme_pipeline;
use triton_services::Command;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    fn prefs(&self) -> Prefs {
        Prefs {
            variant: self.state.theme.variant,
            accent: self.state.accent,
            reduce_motion: self.state.reduce_motion,
            bar_mode: self.state.bar_mode,
            reveal_delay: self.state.reveal_delay,
            key_hints: self.state.key_hints,
            bar_stats: self.state.bar_stats,
            bar_layout: self.state.bar_layout,
            qs_tiles: self.state.qs_tiles,
            suspend: self.state.suspend,
            dim_after: self.state.dim_after,
            blank_after: self.state.blank_after,
            lid_suspends: self.state.lid_suspends,
            rotation_lock: self.state.rotation_lock,
            theme_schedule: self.state.theme_schedule,
            night_light: self.state.night_light_wanted,
            night_schedule: self.state.night_schedule,
            night_temperature: self.state.night_temperature,
            auto_lock: self.state.auto_lock,
            lock_delay: self.state.lock_delay,
            lock_on_suspend: self.state.lock_on_suspend,
            lock_notifications: self.state.lock_notifications,
            purge: self.state.purge,
            twelve_hour: self.state.twelve_hour,
            auto_zone: self.state.auto_zone,
            over_amplify: self.state.over_amplify,
            settings_page: self.state.settings_page,
            low_battery_saver: self.state.low_battery_saver,
            locked_off: self.state.locked_off,
            keep_awake: self.state.keep_awake,
            keep_awake_lid: self.state.keep_awake_lid,
            sounds: self.state.sounds,
        }
    }

    /// Keep the user's choices in `file`, and start with what it holds.
    pub fn set_prefs_file(&mut self, file: PathBuf) {
        let prefs = Prefs::load(&file);
        // There is nothing on screen yet for these to move.
        let _ = self.use_prefs(&prefs, Instant::now());
        self.load_notice_apps(&file);
        if let Some(profiles) = crate::display_profiles::file_beside(&file) {
            match crate::display_profiles::Profiles::load(profiles) {
                Some(profiles) => self.state.display_profiles = profiles,
                None => self
                    .unsaid
                    .push("display-profiles.kdl has a mistake; arrangements are not kept"),
            }
        }
        self.prefs_saved = Arc::new(Mutex::new(prefs));
        self.prefs_file = Some((file, prefs));
    }

    fn load_notice_apps(&mut self, prefs_file: &Path) {
        if let Some(dir) = prefs_file.parent() {
            self.state.notice_apps = NoticeApps::load(dir.join("notifications.kdl"));
        }
    }

    /// One of the shell's own files was written: take up what it now says,
    /// once the shell's own write to it is done.
    pub(super) fn prefs_edited(&mut self, now: Instant) -> Commands {
        if self.writes.prefs_pending() {
            self.writes.reload_prefs = true;
            return Vec::new();
        }
        self.reload_prefs(now)
    }

    pub(super) fn reload_prefs(&mut self, now: Instant) -> Commands {
        // Out of the way, so that nothing applied here is written back.
        let Some((file, held)) = self.prefs_file.take() else {
            return Vec::new();
        };
        self.load_notice_apps(&file);
        let Some(prefs) = Prefs::reload(&file) else {
            self.prefs_file = Some((file, held));
            return self.system_note("config.kdl has a mistake; nothing was changed", now);
        };
        let mut cmds = redraw();
        if prefs != held {
            cmds.extend(self.use_prefs(&prefs, now));
            cmds.extend(self.follow_schedule(now));
            self.follow_night();
            if prefs.night_temperature != held.night_temperature {
                self.tell(Command::SetNightLightTemperature(prefs.night_temperature));
            }
            self.hold_keys();
        }
        if let Ok(mut saved) = self.prefs_saved.lock() {
            *saved = prefs;
        }
        self.prefs_file = Some((file, prefs));
        cmds.extend(self.follow_monitor(now));
        cmds
    }

    /// Put `prefs` in force. The caller keeps them from being written back.
    fn use_prefs(&mut self, prefs: &Prefs, now: Instant) -> Commands {
        self.state.accent = prefs.accent;
        let scheme = self.scheme_for(prefs.variant);
        let mut cmds = self.handle_event(
            ShellEvent::ApplyTheme {
                scheme: Some(Box::new(scheme)),
                variant: Some(prefs.variant),
                mean_luminance: None,
            },
            now,
        );
        cmds.extend(self.set_reduce_motion(prefs.reduce_motion, now));
        cmds.extend(self.set_bar_mode(prefs.bar_mode, now));
        self.state.reveal_delay = prefs.reveal_delay;
        self.bar.set_reveal_delay(prefs.reveal_delay);
        self.state.key_hints = prefs.key_hints;
        self.state.bar_stats = prefs.bar_stats;
        self.state.bar_layout = prefs.bar_layout;
        self.state.qs_tiles = prefs.qs_tiles;
        self.state.suspend = prefs.suspend;
        self.state.dim_after = prefs.dim_after;
        self.state.blank_after = prefs.blank_after;
        self.state.lid_suspends = prefs.lid_suspends;
        self.state.rotation_lock = prefs.rotation_lock;
        if self.state.theme_schedule != prefs.theme_schedule {
            self.state.theme_schedule = prefs.theme_schedule;
            self.was_day = None;
        }
        self.state.night_light_wanted = prefs.night_light;
        self.state.night_schedule = prefs.night_schedule;
        self.state.night_temperature = prefs.night_temperature;
        self.state.auto_lock = prefs.auto_lock;
        self.state.lock_delay = prefs.lock_delay;
        self.state.lock_on_suspend = prefs.lock_on_suspend;
        self.state.lock_notifications = prefs.lock_notifications;
        self.set_purge(prefs.purge);
        self.use_twelve_hour(prefs.twelve_hour);
        self.state.auto_zone = prefs.auto_zone;
        self.state.over_amplify = prefs.over_amplify;
        self.state.settings_page = prefs.settings_page;
        self.state.low_battery_saver = prefs.low_battery_saver;
        self.state.locked_off = prefs.locked_off;
        self.state.keep_awake_lid = prefs.keep_awake_lid;
        self.state.sounds = prefs.sounds;
        cmds.extend(self.set_keep_awake(prefs.keep_awake, now));
        cmds
    }

    /// Write the choices down if any has changed. The writer writes what
    /// differs from what it last wrote, so a choice that could not be written
    /// goes with the next one.
    pub(super) fn remember_prefs(&mut self) {
        let prefs = self.prefs();
        let Some((file, held)) = &mut self.prefs_file else {
            return;
        };
        if *held == prefs {
            return;
        }
        *held = prefs;
        let file = file.clone();
        let saved = Arc::clone(&self.prefs_saved);
        let to = file.clone();
        let work = move || {
            let mut saved = saved.lock().map_err(|err| err.to_string())?;
            prefs.save(&saved, &to).map_err(|err| err.to_string())?;
            *saved = prefs;
            Ok(())
        };
        self.write(Target::Prefs, file, "Could not save the settings", work);
    }

    /// The scheme the accent and the wallpaper give in `variant`.
    pub(super) fn scheme_for(&self, variant: Variant) -> Scheme {
        match self.state.accent {
            Accent::Seed(seed) => theme_pipeline::scheme_from_seed(seed_color(seed), variant),
            Accent::Wallpaper => self.state.wallpaper.active_image.as_ref().map_or_else(
                || Scheme::reference(variant),
                |image| theme_pipeline::scheme_from_seed(image.seed, variant),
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

    #[test]
    fn a_hand_edit_is_taken_up_and_a_broken_one_is_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.kdl");
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.set_prefs_file(file.clone());
        let now = Instant::now();
        assert!(shell.state.key_hints);

        std::fs::write(&file, "bar {\n    key-hints #false\n}\n").expect("write");
        let _ = shell.reload_prefs(now);
        assert!(!shell.state.key_hints);
        assert_eq!(
            std::fs::read_to_string(&file).expect("read"),
            "bar {\n    key-hints #false\n}\n",
            "nothing is written back"
        );

        std::fs::write(&file, "bar {{{").expect("write");
        let _ = shell.reload_prefs(now);
        assert!(!shell.state.key_hints);
        assert_eq!(shell.state().inbox.toasts().count(), 1);
    }
}
