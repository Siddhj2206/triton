//! Night light's hours, who may notify, locking, window layout, and the
//! applications that open things and start with the session.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use jiff::Zoned;
use tracing::warn;
use triton_engine::AppCommand;
use triton_services::defaults::{self, Kind};
use triton_services::{Command, xdg};

use super::events::redraw;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::fs_util;
use crate::housekeeping::Purge;
use crate::locker::LockState;
use crate::niri::layout::Layout;
use crate::niri::owned;
use crate::notice_apps::NoticeApp;
use crate::schedule::Schedule;
use crate::state::BackendMode;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// One choice on the Privacy page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Privacy {
    AutoLock(bool),
    /// Seconds after the screen turns off.
    LockDelay(u32),
    LockOnSuspend(bool),
    LockNotifications(bool),
    /// Empty what has been in the trash this long.
    EmptyTrash(bool),
    DeleteTempFiles(bool),
    /// Days, 0 being an hour.
    DeleteAfter(u32),
}

/// One choice on the Apps page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppChoice {
    Default(Kind, String),
    Autostart(String, bool),
    AddAutostart(String),
    RemoveAutostart(String),
}

impl TritonShell {
    // ── Night light ──────────────────────────────────────────────────────────

    /// Warm the screen, or stop, as the switch and the hours say.
    pub(super) fn follow_night(&mut self) {
        if self.state.system.night_light.is_none() {
            return;
        }
        let night = match self.state.prefs.night_schedule {
            Schedule::Off => true,
            hours => hours.is_day(&Zoned::now()) == Some(false),
        };
        let wanted = self.state.prefs.night_light && night;
        if wanted == self.night_applied {
            return;
        }
        self.night_applied = wanted;
        if wanted {
            let kelvin = self.state.prefs.night_temperature;
            self.tell(Command::SetNightLightTemperature(kelvin));
        }
        self.tell(Command::SetNightLight(wanted));
    }

    /// The user's switch; the screen follows within its hours.
    pub(super) fn switch_night(&mut self, on: bool) -> Commands {
        if self.state.system.night_light.is_none() {
            return Vec::new();
        }
        self.state.prefs.night_light = on;
        self.state.system.night_light = Some(on);
        self.remember_prefs();
        self.follow_night();
        redraw()
    }

    pub(super) fn set_night_schedule(&mut self, schedule: Schedule) -> Commands {
        self.state.prefs.night_schedule = schedule;
        self.remember_prefs();
        self.follow_night();
        Vec::new()
    }

    pub(super) fn set_night_temperature(&mut self, kelvin: u32) -> Commands {
        self.state.prefs.night_temperature = kelvin;
        self.remember_prefs();
        self.tell(Command::SetNightLightTemperature(kelvin));
        Vec::new()
    }

    // ── Notifications and locking ────────────────────────────────────────────

    /// Turned off, what the application has waiting goes too, as GNOME's
    /// switch does.
    pub(super) fn set_notice_app(&mut self, choice: NoticeApp, now: Instant) -> Commands {
        let off = !choice.enabled;
        let name = choice.name.clone();
        self.state.notice_apps.set(choice);
        self.save_notice_apps();
        if off {
            let commands = self.state.inbox.clear(&name, now);
            return self.after_inbox(commands, now);
        }
        vec![AppCommand::RedrawAll]
    }

    /// What is deleted by itself, passed on to the thread that deletes it.
    pub(super) fn set_purge(&mut self, purge: Purge) {
        if purge != self.state.prefs.purge
            && let Some(housekeeper) = &self.housekeeper
        {
            housekeeper.set(purge);
        }
        self.state.prefs.purge = purge;
    }

    pub(super) fn set_privacy(&mut self, choice: Privacy) -> Commands {
        match choice {
            Privacy::AutoLock(on) => self.state.prefs.auto_lock = on,
            Privacy::LockDelay(seconds) => self.state.prefs.lock_delay = seconds,
            Privacy::LockOnSuspend(on) => self.state.prefs.lock_on_suspend = on,
            Privacy::LockNotifications(on) => {
                self.state.prefs.lock_notifications = on;
                self.tell_lock_screen();
            }
            Privacy::EmptyTrash(on) => self.set_purge(Purge {
                trash: on,
                ..self.state.prefs.purge
            }),
            Privacy::DeleteTempFiles(on) => self.set_purge(Purge {
                temp: on,
                ..self.state.prefs.purge
            }),
            Privacy::DeleteAfter(days) => self.set_purge(Purge {
                after_days: days,
                ..self.state.prefs.purge
            }),
        }
        self.remember_prefs();
        Vec::new()
    }

    /// Where the lock screen reads what is waiting from.
    pub fn set_lock_notes(&mut self, file: PathBuf) {
        self.files.lock_notes = Some(file);
    }

    /// While locked, leave the lock screen a count per application.
    pub(super) fn tell_lock_screen(&mut self) {
        let Some(file) = &self.files.lock_notes else {
            return;
        };
        let file = file.clone();
        let locked = self.lock.state() != LockState::Unlocked;
        if !locked {
            let gone = file.clone();
            let work = move || match std::fs::remove_file(&gone) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
                _ => Ok(()),
            };
            self.write(Target::Other, file, "Could not tell the lock screen", work);
            return;
        }
        // Written empty rather than removed: the lock watches for writes.
        let mut counts = BTreeMap::<&str, usize>::new();
        if self.state.prefs.lock_notifications {
            for entry in self.state.inbox.history() {
                *counts.entry(entry.app()).or_default() += 1;
            }
        }
        let lines: String = counts
            .iter()
            .map(|(app, n)| format!("{n}\t{}\n", app.replace(['\n', '\t'], " ")))
            .collect();
        let to = file.clone();
        let work = move || {
            fs_util::atomic_write(&to, &lines, "locknotes")
                .map_err(|(op, _, err)| format!("{op}: {err}"))
        };
        self.write(Target::Other, file, "Could not tell the lock screen", work);
    }

    // ── Windows ──────────────────────────────────────────────────────────────

    /// niri takes the new file up by itself.
    pub(super) fn keep_layout(&mut self, layout: Layout) -> Commands {
        if layout == self.state.window_layout {
            return Vec::new();
        }
        self.state.window_layout = layout.clone();
        let write = move |dir: PathBuf| owned::write_layout(&dir, &layout);
        let failed = "Could not save the window setting";
        self.write_niri(Target::Niri, "layout.kdl", failed, write);
        Vec::new()
    }

    // ── Applications ─────────────────────────────────────────────────────────

    /// The user's configuration directory, only when this is the real session.
    fn app_config(&self) -> Option<PathBuf> {
        if self.state.backend != BackendMode::RealServices {
            return None;
        }
        Some(self.theme_sync.as_ref()?.config_root.clone())
    }

    pub(super) fn read_default_apps(&mut self) {
        let Some(config) = self.app_config() else {
            return;
        };
        let lists = defaults::lists(&config, &xdg::data_dirs());
        self.state.default_apps = Kind::ALL
            .map(|kind| (kind, defaults::chosen(kind, &lists)))
            .to_vec();
        self.state.autostart = defaults::autostart(&config);
    }

    pub(super) fn choose_app(&mut self, choice: AppChoice, now: Instant) -> Commands {
        let Some(config) = self.app_config() else {
            return Vec::new();
        };
        let apps = self.state.apps.clone();
        let find = |id: &str| apps.iter().find(|app| app.id == id);
        let done = match &choice {
            AppChoice::Default(kind, id) => {
                find(id).map(|app| defaults::choose(&config, *kind, app))
            }
            AppChoice::Autostart(id, on) => Some(defaults::set_autostart(&config, id, *on)),
            AppChoice::AddAutostart(id) => {
                find(id).map(|app| defaults::add_autostart(&config, &xdg::data_dirs(), app))
            }
            AppChoice::RemoveAutostart(id) => Some(defaults::remove_autostart(&config, id)),
        };
        self.read_default_apps();
        match done {
            Some(Err(err)) => {
                warn!(%err, ?choice, "could not change the applications");
                self.system_note("Could not save the app setting", now)
            }
            _ => Vec::new(),
        }
    }
}
