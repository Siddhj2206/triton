//! Locking the session: starting the lock screen, keeping one running for as
//! long as the session is locked, and telling logind how it went.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use tracing::{error, info, warn};
use triton_engine::AppCommand;
use triton_services::{Command, SessionAction};

use super::TritonShell;
use super::writes::Target;
use crate::SurfaceId;
use crate::session::locker::{self, Adopted, After, Found, LockState, LockerCommand, LockerEvent};
use crate::state::ShellEvent;
use crate::timer::TimerTag;
use crate::util::fs_util;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Lock with `command` when asked to. Without one the request goes to the
    /// services like any other.
    pub fn set_locker(&mut self, command: LockerCommand) {
        self.locker = Some(command);
    }

    pub fn lock_state(&self) -> LockState {
        self.lock.state()
    }

    /// Take up the lock screen named in `pid_file` that held the session
    /// before this shell started (the shell crashed or was restarted): watch
    /// one that runs, and put one back if it died without unlocking. Call
    /// after [`Self::set_locker`].
    pub fn resume_lock(&mut self, pid_file: PathBuf) {
        let found = locker::find(&pid_file);
        self.files.lock_pid = Some(pid_file);
        match found {
            Found::Nothing => {}
            Found::Running(adopted) => self.adopt_locker(adopted),
            Found::Dead => {
                warn!("the lock screen ended without unlocking; starting it again");
                if self.locker.is_none() {
                    return;
                }
                self.lock.died_before(Instant::now());
                // Before the loop runs: a retry, if it will not start, waits
                // for the loop.
                let cmds = self.start_locker();
                self.at_start.extend(cmds);
            }
        }
    }

    fn adopt_locker(&mut self, adopted: Adopted) {
        let (Some(file), Some(events)) = (self.files.lock_pid.clone(), self.event_sender.clone())
        else {
            return;
        };
        let report = move |event| {
            let _ = events.send(ShellEvent::Locker(event));
        };
        match locker::watch(adopted, file, report) {
            Ok(()) => {
                info!("the session is locked; watching its lock screen");
                self.lock.adopt();
                self.tell(Command::Locked(true));
            }
            Err(err) => warn!(%err, "cannot watch the lock screen that holds the session"),
        }
    }

    /// Start the lock screen, unless one is already up. `None` when this
    /// shell has none to start.
    pub(super) fn lock_screen(&mut self) -> Option<Commands> {
        self.locker.as_ref()?;
        if !self.lock.request() {
            return Some(Vec::new());
        }
        Some(self.start_locker())
    }

    /// Lock, suspend, log out, restart or shut down. Locking is the shell's
    /// own lock screen when it has one; the rest go to the session service.
    pub(super) fn session(&mut self, action: SessionAction, now: Instant) -> Commands {
        if action == SessionAction::Lock
            && let Some(cmds) = self.lock_screen()
        {
            return cmds;
        }
        self.send(Command::Session(action), now)
    }

    fn start_locker(&mut self) -> Commands {
        let started = match (self.locker.clone(), self.event_sender.clone()) {
            (Some(command), Some(events)) => {
                let report = move |event| {
                    let _ = events.send(ShellEvent::Locker(event));
                };
                locker::spawn(command, report)
            }
            _ => Err(std::io::Error::other("nothing to run the lock screen with")),
        };
        let Err(err) = started else {
            return Vec::new();
        };
        warn!(%err, "failed to start the lock screen");
        self.lock
            .failed()
            .map(|delay| AppCommand::ScheduleTimer {
                tag: TimerTag::LockerRetry,
                delay,
            })
            .into_iter()
            .collect()
    }

    /// The pause after a crashing lock screen is over.
    pub(super) fn retry_locker(&mut self, _now: Instant) -> Commands {
        if self.lock.retry() {
            info!("trying the lock screen again");
            return self.start_locker();
        }
        Vec::new()
    }

    pub(super) fn locker_event(&mut self, event: LockerEvent, now: Instant) -> Commands {
        match event {
            LockerEvent::Locked => {
                self.lock.locked();
                // Nothing to switch to behind a lock.
                let cmds = self.close_switcher(now);
                self.tell(Command::Locked(true));
                self.tell_lock_screen();
                cmds
            }
            LockerEvent::Exited(code) => match self.lock.exited(code, now) {
                After::Unlocked => {
                    info!("unlocked");
                    self.tell(Command::Locked(false));
                    self.tell_lock_screen();
                    Vec::new()
                }
                After::Restart => {
                    warn!(?code, "the lock screen died; starting it again");
                    self.start_locker()
                }
                After::Refused => {
                    // Perhaps one started by a key while this shell ran.
                    warn!("the compositor would not lock: another lock screen holds the session");
                    if let Some(file) = &self.files.lock_pid
                        && let Found::Running(adopted) = locker::find(file)
                    {
                        self.adopt_locker(adopted);
                    }
                    Vec::new()
                }
                After::RetryIn(delay) => {
                    error!(
                        ?code,
                        ?delay,
                        "the lock screen keeps crashing; the session stays locked until it starts"
                    );
                    vec![AppCommand::ScheduleTimer {
                        tag: TimerTag::LockerRetry,
                        delay,
                    }]
                }
            },
        }
    }

    /// The machine is about to sleep and logind is waiting for the lock.
    pub(super) fn sleep_pending(&mut self) -> Commands {
        if !self.state.prefs.lock_on_suspend && self.lock.state() == LockState::Unlocked {
            self.tell(Command::ReleaseSleep);
        } else if self.lock.state().is_locked() {
            self.tell(Command::Locked(true));
        } else {
            return self.lock_screen().unwrap_or_default();
        }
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
}
