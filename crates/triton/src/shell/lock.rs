//! Locking the session: starting the lock screen and telling logind how it
//! went.

use std::time::Instant;

use tracing::{info, warn};
use triton_services::Command;

use super::TritonShell;
use crate::locker::{self, After, LockState, LockerCommand, LockerEvent};
use crate::state::ShellEvent;

impl TritonShell {
    /// Lock with `command` when asked to. Without one the request goes to the
    /// services like any other.
    pub fn set_locker(&mut self, command: LockerCommand) {
        self.locker = Some(command);
    }

    pub fn lock_state(&self) -> LockState {
        self.lock.state()
    }

    /// Start the lock screen, unless one is already up. `false` when this
    /// shell has none to start.
    pub(super) fn lock_screen(&mut self) -> bool {
        if self.locker.is_none() {
            return false;
        }
        if self.lock.request() {
            self.start_locker();
        }
        true
    }

    fn start_locker(&mut self) {
        let (Some(command), Some(events)) = (self.locker.clone(), self.event_sender.clone()) else {
            warn!("nothing to run the lock screen with");
            self.lock.failed();
            return;
        };
        let report = move |event| {
            let _ = events.send(ShellEvent::Locker(event));
        };
        if let Err(err) = locker::spawn(command, report) {
            warn!(%err, "failed to start the lock screen");
            self.lock.failed();
        }
    }

    pub(super) fn locker_event(&mut self, event: LockerEvent, now: Instant) {
        match event {
            LockerEvent::Locked => {
                self.lock.locked();
                // Nothing to switch to behind a lock.
                self.close_switcher(now);
                self.tell(Command::Locked(true));
                self.tell_lock_screen();
            }
            LockerEvent::Exited(code) => match self.lock.exited(code, now) {
                After::Unlocked => {
                    info!("unlocked");
                    self.tell(Command::Locked(false));
                    self.tell_lock_screen();
                }
                After::Restart => {
                    warn!(?code, "the lock screen died; starting it again");
                    self.start_locker();
                }
                After::Stop => warn!(?code, "the lock screen ended without unlocking"),
            },
        }
    }

    /// The machine is about to sleep and logind is waiting for the lock.
    pub(super) fn sleep_pending(&mut self) {
        if !self.state.lock_on_suspend && self.lock.state() == LockState::Unlocked {
            self.tell(Command::ReleaseSleep);
        } else if self.lock.state() == LockState::Locked {
            self.tell(Command::Locked(true));
        } else {
            self.lock_screen();
        }
    }
}
