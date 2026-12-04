//! The Privacy page: when the session locks, what the lock screen shows, and
//! what is deleted by itself.

use triton_engine::AppCommand;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::housekeeping::Purge;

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

impl TritonShell {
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
}
