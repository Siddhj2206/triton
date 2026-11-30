//! Running `triton lock` and keeping it running: the lock screen is its own
//! process, so a crash in either leaves the other alone.

use std::io::{self, BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tracing::warn;

/// What the locker prints once the compositor has locked the session.
pub const LOCKED_LINE: &str = "locked";
/// The locker's exit status when the compositor would not lock, usually
/// because something else already has.
pub const REFUSED_EXIT: u8 = 3;

/// A crashed locker is started again this many times within [`CRASH_WINDOW`].
const RESTARTS: usize = 3;
const CRASH_WINDOW: Duration = Duration::from_secs(60);

/// How to start the lock screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl LockerCommand {
    /// `lock` on this binary. Ask at startup: the path of a binary replaced
    /// while running can no longer be read.
    pub fn this_binary(fake_auth: bool) -> std::io::Result<Self> {
        let mut args = vec!["lock".to_owned()];
        if fake_auth {
            args.push("--fake-auth".to_owned());
        }
        Ok(Self {
            program: std::env::current_exe()?,
            args,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockerEvent {
    /// The session is locked.
    Locked,
    /// The process ended; `None` when a signal ended it.
    Exited(Option<i32>),
}

/// Start the locker and report on it from a thread of its own.
pub(crate) fn spawn(
    command: LockerCommand,
    report: impl Fn(LockerEvent) + Send + 'static,
) -> io::Result<()> {
    thread::Builder::new()
        .name("triton-locker".to_owned())
        .spawn(move || {
            let code = run(&command, &report).unwrap_or_else(|err| {
                warn!(%err, "the lock screen did not run");
                None
            });
            report(LockerEvent::Exited(code));
        })
        .map(drop)
}

fn run(command: &LockerCommand, report: &impl Fn(LockerEvent)) -> io::Result<Option<i32>> {
    let mut child = Command::new(&command.program)
        .args(&command.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // Whatever stops the shell's process group must not unlock the screen.
        .process_group(0)
        .spawn()?;
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines() {
            if line? == LOCKED_LINE {
                report(LockerEvent::Locked);
            }
        }
    }
    Ok(child.wait()?.code())
}

/// What is known about the locker.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LockState {
    #[default]
    Unlocked,
    /// Started, not yet holding the session.
    Locking,
    Locked,
}

/// What to do after the locker ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// The password was accepted.
    Unlocked,
    Restart,
    /// Nothing more to try. A session that was locked stays locked until
    /// another locker is asked for.
    Stop,
}

#[derive(Debug, Default)]
pub(crate) struct Watch {
    state: LockState,
    crashes: Vec<Instant>,
}

impl Watch {
    pub(crate) fn state(&self) -> LockState {
        self.state
    }

    /// Someone asked for the lock. `true` when a locker should be started.
    pub(crate) fn request(&mut self) -> bool {
        if self.state != LockState::Unlocked {
            return false;
        }
        self.state = LockState::Locking;
        self.crashes.clear();
        true
    }

    pub(crate) fn locked(&mut self) {
        self.state = LockState::Locked;
    }

    /// The locker could not be started at all.
    pub(crate) fn failed(&mut self) {
        self.state = LockState::Unlocked;
    }

    pub(crate) fn exited(&mut self, code: Option<i32>, now: Instant) -> After {
        let after = match code {
            Some(0) => After::Unlocked,
            Some(code) if code == i32::from(REFUSED_EXIT) => After::Stop,
            _ => {
                self.crashes
                    .retain(|&at| now.duration_since(at) < CRASH_WINDOW);
                self.crashes.push(now);
                if self.crashes.len() > RESTARTS {
                    After::Stop
                } else {
                    After::Restart
                }
            }
        };
        self.state = if after == After::Restart {
            LockState::Locking
        } else {
            LockState::Unlocked
        };
        after
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_locker_at_a_time() {
        let mut watch = Watch::default();
        assert!(watch.request());
        assert!(!watch.request());
        watch.locked();
        assert!(!watch.request());
        assert_eq!(watch.exited(Some(0), Instant::now()), After::Unlocked);
        assert!(watch.request());
    }

    #[test]
    fn a_crashing_locker_is_restarted_a_few_times() {
        let mut watch = Watch::default();
        let start = Instant::now();
        assert!(watch.request());
        for _ in 0..RESTARTS {
            assert_eq!(watch.exited(None, start), After::Restart);
        }
        assert_eq!(watch.exited(Some(101), start), After::Stop);
        // Crashes long apart are not a loop, and asking again starts over.
        assert!(watch.request());
        assert_eq!(watch.exited(None, start + CRASH_WINDOW * 2), After::Restart);
    }

    #[test]
    fn a_refusal_is_final() {
        let mut watch = Watch::default();
        assert!(watch.request());
        let refused = Some(i32::from(REFUSED_EXIT));
        assert_eq!(watch.exited(refused, Instant::now()), After::Stop);
        assert_eq!(watch.state(), LockState::Unlocked);
    }
}
