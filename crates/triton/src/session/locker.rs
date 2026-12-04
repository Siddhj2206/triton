//! Running `triton lock` and keeping it running: the lock screen is its own
//! process, so a crash in either leaves the other alone.

use std::io::{self, BufRead, BufReader};
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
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
    /// The compositor holds the session locked but no lock screen runs: it
    /// kept crashing. Another is tried after a pause.
    Orphaned,
}

impl LockState {
    /// The session is locked, whether or not a lock screen shows it.
    pub fn is_locked(self) -> bool {
        matches!(self, Self::Locked | Self::Orphaned)
    }
}

/// What to do after the locker ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// The password was accepted.
    Unlocked,
    Restart,
    /// The compositor would not lock: something else holds the session.
    Refused,
    /// It keeps crashing: start another after this long, and meanwhile the
    /// session stays locked with nothing on it.
    RetryIn(Duration),
}

/// The pauses before each further try once a locker keeps crashing. The last
/// one repeats: the shell never gives up on a locked session.
const BACKOFF: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(120),
];

#[derive(Debug, Default)]
pub(crate) struct Watch {
    state: LockState,
    crashes: Vec<Instant>,
    /// Tries made since the crashes became a loop.
    retries: usize,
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
        self.retries = 0;
        true
    }

    pub(crate) fn locked(&mut self) {
        self.state = LockState::Locked;
    }

    /// A lock screen this shell did not start holds the session.
    pub(crate) fn adopt(&mut self) {
        if self.state == LockState::Unlocked {
            self.state = LockState::Locked;
        }
    }

    /// A lock screen held the session and died without unlocking it, before
    /// this shell started: the next one is a restart after a crash, so it is
    /// tried again if it will not start, and the session stays locked.
    pub(crate) fn died_before(&mut self, now: Instant) {
        self.state = LockState::Locking;
        self.crashes = vec![now];
        self.retries = 0;
    }

    /// The pause after a crash loop is over. `true` when a locker should be
    /// started.
    pub(crate) fn retry(&mut self) -> bool {
        if self.state != LockState::Orphaned {
            return false;
        }
        self.state = LockState::Locking;
        true
    }

    /// The locker could not be started at all. A first try leaves the
    /// session as it was; a restart leaves it locked, tried again after the
    /// pause this returns.
    pub(crate) fn failed(&mut self) -> Option<Duration> {
        if self.crashes.is_empty() {
            self.state = LockState::Unlocked;
            return None;
        }
        self.state = LockState::Orphaned;
        Some(self.pause())
    }

    fn pause(&mut self) -> Duration {
        let pause = BACKOFF[self.retries.min(BACKOFF.len() - 1)];
        self.retries += 1;
        pause
    }

    pub(crate) fn exited(&mut self, code: Option<i32>, now: Instant) -> After {
        let after = match code {
            Some(0) => After::Unlocked,
            Some(code) if code == i32::from(REFUSED_EXIT) => After::Refused,
            _ => {
                self.crashes
                    .retain(|&at| now.duration_since(at) < CRASH_WINDOW);
                self.crashes.push(now);
                if self.crashes.len() > RESTARTS {
                    After::RetryIn(self.pause())
                } else {
                    After::Restart
                }
            }
        };
        self.state = match after {
            After::Unlocked | After::Refused => LockState::Unlocked,
            After::Restart => LockState::Locking,
            After::RetryIn(_) => LockState::Orphaned,
        };
        if self.state == LockState::Unlocked {
            self.crashes.clear();
            self.retries = 0;
        }
        after
    }
}

/// Where a lock screen that holds the session leaves its process id, so a
/// shell that starts while it runs knows the session is locked.
pub fn pid_file(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("triton-lock.pid")
}

/// Say, in `file`, that this process holds the lock.
pub(crate) fn claim(file: &Path) {
    let pid = std::process::id().to_string();
    if let Err((op, path, err)) = crate::util::fs_util::atomic_write(file, &pid, "lockpid") {
        warn!(op, %err, path = %path.display(), "a restarted shell will not know the session is locked");
    }
}

/// The lock was let go: take this process's claim back.
pub(crate) fn release(file: &Path) {
    if read_pid(file) == Some(std::process::id()) {
        let _ = std::fs::remove_file(file);
    }
}

fn read_pid(file: &Path) -> Option<u32> {
    std::fs::read_to_string(file).ok()?.trim().parse().ok()
}

/// What a shell starting up finds of an earlier lock screen.
#[derive(Debug)]
pub(crate) enum Found {
    /// No lock screen holds the session.
    Nothing,
    /// One runs: watch it rather than start another.
    Running(Adopted),
    /// One held the session and ended without unlocking it: the compositor
    /// still holds it locked with nothing on screen.
    Dead,
}

/// A lock screen another shell, or a key, started.
#[derive(Debug)]
pub(crate) struct Adopted {
    pid: u32,
    process: OwnedFd,
}

/// Look for the lock screen `file` names.
pub(crate) fn find(file: &Path) -> Found {
    let Some(pid) = read_pid(file) else {
        return Found::Nothing;
    };
    // Held open, the process id cannot pass to another process while it
    // is read below.
    let process = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .and_then(|raw| pidfd_open(raw, PidfdFlags::empty()).ok());
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    match process {
        Some(process) if is_locker(&cmdline) => Found::Running(Adopted { pid, process }),
        _ => Found::Dead,
    }
}

/// Whether a process's `/proc/*/cmdline` is a lock screen's.
fn is_locker(cmdline: &[u8]) -> bool {
    cmdline.split(|&b| b == 0).skip(1).any(|arg| arg == b"lock")
}

/// Wait for an adopted lock screen to end, on a thread of its own, and report
/// how: one that took its claim back unlocked; one that left it crashed.
pub(crate) fn watch(
    adopted: Adopted,
    file: PathBuf,
    report: impl Fn(LockerEvent) + Send + 'static,
) -> io::Result<()> {
    thread::Builder::new()
        .name("triton-locker".to_owned())
        .spawn(move || {
            let mut fds = [PollFd::new(&adopted.process, PollFlags::IN)];
            while let Err(err) = poll(&mut fds, None) {
                if err != rustix::io::Errno::INTR {
                    warn!(%err, "cannot wait for the lock screen");
                    break;
                }
            }
            let code = if read_pid(&file) == Some(adopted.pid) {
                None
            } else {
                Some(0)
            };
            report(LockerEvent::Exited(code));
        })
        .map(drop)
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
    fn a_crashing_locker_is_restarted_then_retried_slower_and_slower() {
        let mut watch = Watch::default();
        let start = Instant::now();
        assert!(watch.request());
        for _ in 0..RESTARTS {
            assert_eq!(watch.exited(None, start), After::Restart);
            assert_eq!(watch.state(), LockState::Locking);
        }
        // A loop: the session stays locked with nothing on it, and the
        // pauses grow to a last one that repeats for good.
        for pause in [5, 30, 120, 120, 120] {
            let after = watch.exited(Some(101), start);
            assert_eq!(after, After::RetryIn(Duration::from_secs(pause)));
            assert_eq!(watch.state(), LockState::Orphaned);
            assert!(watch.state().is_locked());
            // Asking for the lock again changes nothing; the pause does.
            assert!(!watch.request());
            assert!(watch.retry());
            assert_eq!(watch.state(), LockState::Locking);
            assert!(!watch.retry());
        }
        // One that works unlocks, and the next lock starts afresh.
        assert_eq!(watch.exited(Some(0), start), After::Unlocked);
        assert!(watch.request());
        assert_eq!(watch.exited(None, start), After::Restart);
    }

    #[test]
    fn crashes_long_apart_are_not_a_loop() {
        let mut watch = Watch::default();
        let start = Instant::now();
        assert!(watch.request());
        for n in 0..10_u32 {
            let at = start + CRASH_WINDOW * n;
            assert_eq!(watch.exited(None, at), After::Restart);
        }
    }

    #[test]
    fn a_refusal_is_final() {
        let mut watch = Watch::default();
        assert!(watch.request());
        let refused = Some(i32::from(REFUSED_EXIT));
        assert_eq!(watch.exited(refused, Instant::now()), After::Refused);
        assert_eq!(watch.state(), LockState::Unlocked);
    }

    #[test]
    fn a_locker_that_cannot_start_again_leaves_the_session_locked() {
        let mut watch = Watch::default();
        assert!(watch.request());
        assert_eq!(watch.failed(), None);
        assert_eq!(watch.state(), LockState::Unlocked);

        assert!(watch.request());
        assert_eq!(watch.exited(None, Instant::now()), After::Restart);
        assert_eq!(watch.failed(), Some(BACKOFF[0]));
        assert_eq!(watch.state(), LockState::Orphaned);
    }

    #[test]
    fn an_adopted_lock_is_locked_until_it_ends() {
        let mut watch = Watch::default();
        watch.adopt();
        assert_eq!(watch.state(), LockState::Locked);
        assert!(!watch.request());
        assert_eq!(watch.exited(None, Instant::now()), After::Restart);
        let mut busy = Watch::default();
        assert!(busy.request());
        busy.adopt();
        assert_eq!(busy.state(), LockState::Locking);
    }

    #[test]
    fn a_lock_screen_is_known_by_its_arguments() {
        assert!(is_locker(b"/usr/local/bin/triton\0lock\0"));
        assert!(is_locker(b"triton\0lock\0--fake-auth\0"));
        assert!(!is_locker(b"triton\0--real-services\0"));
        assert!(!is_locker(b"lock\0"));
        assert!(!is_locker(b""));
    }

    #[test]
    fn a_claim_is_found_running_dead_or_gone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = pid_file(dir.path());
        assert!(matches!(find(&file), Found::Nothing));

        // A claim left by a process that is gone.
        let mut gone = std::process::Command::new("true").spawn().expect("spawn");
        gone.wait().expect("wait");
        std::fs::write(&file, gone.id().to_string()).expect("write");
        assert!(matches!(find(&file), Found::Dead));

        claim(&file);
        assert_eq!(read_pid(&file), Some(std::process::id()));
        release(&file);
        assert!(!file.exists());
        std::fs::write(&file, "1").expect("write");
        release(&file);
        assert!(file.exists(), "another's claim stays");
    }
}
