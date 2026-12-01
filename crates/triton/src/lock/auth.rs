//! Checking the password with PAM, off the UI thread.

use std::ffi::{CStr, CString};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use pam_client2::{Context, ConversationHandler, ErrorCode, Flag};
use tracing::error;
use triton_engine::EventSender;
use triton_services::Secret;

use super::LockEvent;

/// A fingerprint wait that ends sooner than this failed rather than timed out.
const GAVE_UP_AT_ONCE: Duration = Duration::from_secs(5);
/// Readers on USB drop off the bus now and then. Each failure in a row waits
/// this much longer before the next try, up to [`LONGEST_PAUSE`].
const PAUSE_STEP: u32 = 1;
const LONGEST_PAUSE: u32 = 10;

/// What the fingerprint reader reports while the password stays open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finger {
    /// What PAM says to do.
    Says(String),
    /// What went wrong: a finger it did not know.
    Missed(String),
    Accepted,
    /// No longer waiting.
    Over,
    /// Stopped for a sleep; it can be asked again on waking.
    Paused,
}
/// What became of one attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    Refused,
    /// The password could not be checked at all.
    Broken,
}

/// Who the lock is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// The account PAM checks.
    pub login: String,
    /// What the card calls them.
    pub name: String,
}

impl User {
    /// The owner of this process.
    pub fn current() -> Option<Self> {
        let uid = fs::metadata("/proc/self").ok()?.uid();
        let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
        Self::in_passwd(&passwd, uid).or_else(|| {
            // Accounts kept elsewhere (systemd-homed, LDAP).
            let login = std::env::var("USER").ok().filter(|u| !u.is_empty())?;
            Some(Self {
                name: login.clone(),
                login,
            })
        })
    }

    fn in_passwd(passwd: &str, uid: u32) -> Option<Self> {
        passwd.lines().find_map(|line| {
            let mut fields = line.split(':');
            let login = fields.next()?;
            let _password = fields.next()?;
            if fields.next()?.parse::<u32>().ok()? != uid {
                return None;
            }
            let _group = fields.next()?;
            let full = fields.next()?.split(',').next().unwrap_or_default();
            let name = if full.is_empty() { login } else { full };
            Some(Self {
                login: login.to_owned(),
                name: name.to_owned(),
            })
        })
    }

    /// Up to two initials for the avatar.
    pub fn initials(&self) -> String {
        self.name
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect()
    }
}

fn installed(name: &str) -> bool {
    ["/etc/pam.d", "/usr/lib/pam.d"]
        .iter()
        .any(|dir| Path::new(dir).join(name).exists())
}

/// The PAM stack that checks the password: the locker's own where one is
/// installed, else Fedora's password-only stack, so that a fingerprint wait
/// never holds up what was typed. A missing file must never leave no way
/// back in.
pub(crate) fn service() -> &'static str {
    ["triton-lock", "password-auth"]
        .into_iter()
        .find(|name| installed(name))
        .unwrap_or("login")
}

/// The PAM stack that waits for a finger, if there is one.
pub(crate) fn finger_service() -> Option<&'static str> {
    ["triton-fingerprint", "fingerprint-auth"]
        .into_iter()
        .find(|name| installed(name))
}

/// Takes PAM's words, and whether they report that something went wrong.
type Say = Box<dyn Fn(&str, bool)>;

/// Answers PAM's questions with what was typed.
struct Typed {
    login: CString,
    password: CString,
    say: Say,
}

impl ConversationHandler for Typed {
    fn prompt_echo_on(&mut self, _prompt: &CStr) -> Result<CString, ErrorCode> {
        Ok(self.login.clone())
    }

    fn prompt_echo_off(&mut self, _prompt: &CStr) -> Result<CString, ErrorCode> {
        Ok(self.password.clone())
    }

    // "Touch your security key" and the like.
    fn text_info(&mut self, msg: &CStr) {
        (self.say)(&msg.to_string_lossy(), false);
    }

    fn error_msg(&mut self, msg: &CStr) {
        (self.say)(&msg.to_string_lossy(), true);
    }
}

fn check(service: &str, login: &str, password: &Secret, say: Say) -> Verdict {
    let (Ok(name), Ok(typed)) = (CString::new(login), CString::new(password.expose())) else {
        return Verdict::Refused;
    };
    let conversation = Typed {
        login: name,
        password: typed,
        say,
    };
    let mut context = match Context::new(service, Some(login), conversation) {
        Ok(context) => context,
        Err(err) => {
            error!(%err, service, "cannot start PAM");
            return Verdict::Broken;
        }
    };
    // Authentication only: an expired account must not be shut out of a
    // session it already has.
    match context.authenticate(Flag::NONE) {
        Ok(()) => Verdict::Accepted,
        Err(err) => match err.code() {
            ErrorCode::AUTH_ERR | ErrorCode::MAXTRIES | ErrorCode::CRED_INSUFFICIENT => {
                Verdict::Refused
            }
            _ => {
                error!(%err, service, "PAM could not check the password");
                Verdict::Broken
            }
        },
    }
}

/// Check `password` on a worker thread and send the verdict to `events`.
pub(super) fn verify(login: String, password: Secret, events: EventSender<LockEvent>) {
    let spawned = thread::Builder::new()
        .name("triton-lock-auth".to_owned())
        .spawn(move || {
            let says = events.clone();
            let say = Box::new(move |words: &str, _wrong: bool| {
                let _ = says.send(LockEvent::Says(words.trim().to_owned()));
            });
            let verdict = check(service(), &login, &password, say);
            if events.send(LockEvent::Verdict(verdict)).is_err() {
                error!("the lock screen is gone");
            }
        });
    if let Err(err) = spawned {
        error!(%err, "cannot start the password check");
    }
}

/// A line the waiting process prints, and what it means.
const SAYS: &str = "says ";
const MISSED: &str = "missed ";
const ACCEPTED: &str = "accepted";

fn tell(line: &str) {
    // Nobody listening means the lock is gone.
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// One wait for a finger.
fn scan(service: &str, login: &str) -> Result<(), ErrorCode> {
    let say = Box::new(|words: &str, wrong: bool| {
        let kind = if wrong { MISSED } else { SAYS };
        tell(&format!("{kind}{}", words.trim()));
    });
    let conversation = Typed {
        login: CString::new(login).map_err(|_| ErrorCode::ABORT)?,
        password: CString::default(),
        say,
    };
    let mut context = Context::new(service, Some(login), conversation).map_err(|err| err.code())?;
    context.authenticate(Flag::NONE).map_err(|err| err.code())
}

/// A reader that is not back yet is given longer each time: a backoff in the
/// waiting process, which does nothing else.
#[expect(
    clippy::disallowed_methods,
    reason = "a retry backoff in a process that only waits"
)]
fn pause(time: Duration) {
    thread::sleep(time);
}

/// `triton finger-wait`: wait for this user's finger and print what happens.
/// A process of its own, because the PAM module can hold up whatever else its
/// process is doing. Ends when stdin closes: when the lock goes, and before
/// the machine sleeps, as a reader in use as it suspends can be left open for
/// good, which nothing but restarting fprintd clears.
pub fn finger_wait(service: &str) {
    let Some(user) = User::current() else {
        return;
    };
    thread::spawn(|| {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        std::process::exit(0);
    });
    let mut failures = 0;
    loop {
        let began = Instant::now();
        match scan(service, &user.login) {
            Ok(()) => return tell(ACCEPTED),
            Err(ErrorCode::AUTH_ERR | ErrorCode::MAXTRIES) => {
                return tell(&format!(
                    "{MISSED}Fingerprint not recognized. Use your password."
                ));
            }
            // It timed out with nobody there, or the reader went away.
            Err(_) if began.elapsed() > GAVE_UP_AT_ONCE => failures = 0,
            // Not back yet, say after a suspend.
            Err(_) => {
                failures = (failures + PAUSE_STEP).min(LONGEST_PAUSE);
                pause(Duration::from_secs(failures.into()));
            }
        }
    }
}

/// A wait in progress: dropping what it reads from ends it.
#[derive(Debug, Default)]
struct Held {
    stdin: Option<ChildStdin>,
    stopped: bool,
}

/// Ends a fingerprint wait early.
#[derive(Debug, Clone, Default)]
pub(super) struct FingerWait(Arc<Mutex<Held>>);

impl FingerWait {
    /// End the wait; it reports [`Finger::Paused`] once it has.
    pub(super) fn stop(&self) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.stopped = true;
        held.stdin = None;
    }

    fn stopped(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stopped
    }
}

/// Run [`finger_wait`] and pass on what it prints.
fn follow(
    program: &Path,
    service: &str,
    events: &EventSender<LockEvent>,
    wait: &FingerWait,
) -> std::io::Result<()> {
    let mut child = Command::new(program)
        .args(["finger-wait", service])
        // Held open for as long as the wait is wanted.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    {
        let mut held = wait.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.stopped {
            drop(child.stdin.take());
        } else {
            held.stdin = child.stdin.take();
        }
    }
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines() {
            let line = line?;
            let finger = if line == ACCEPTED {
                Finger::Accepted
            } else if let Some(words) = line.strip_prefix(SAYS) {
                Finger::Says(words.to_owned())
            } else if let Some(words) = line.strip_prefix(MISSED) {
                Finger::Missed(words.to_owned())
            } else {
                continue;
            };
            let _ = events.send(LockEvent::Finger(finger));
        }
    }
    child.wait().map(drop)
}

/// Wait for a finger beside the password, in a process of its own: `program`
/// is this binary.
pub(super) fn watch_finger(
    program: PathBuf,
    service: &'static str,
    events: EventSender<LockEvent>,
) -> FingerWait {
    let wait = FingerWait::default();
    let held = wait.clone();
    let spawned = thread::Builder::new()
        .name("triton-lock-finger".to_owned())
        .spawn(move || {
            if let Err(err) = follow(&program, service, &events, &held) {
                error!(%err, "cannot wait for a finger");
            }
            let end = if held.stopped() {
                Finger::Paused
            } else {
                Finger::Over
            };
            let _ = events.send(LockEvent::Finger(end));
        });
    if let Err(err) = spawned {
        error!(%err, "cannot wait for a finger");
    }
    wait
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\n\
        ada:x:1000:1000:Ada Lovelace,,,:/home/ada:/bin/fish\n\
        bare:x:1001:1001::/home/bare:/bin/sh\n";

    #[test]
    fn the_user_is_named_from_passwd() {
        let ada = User::in_passwd(PASSWD, 1000).expect("listed");
        assert_eq!(
            (ada.login.as_str(), ada.name.as_str()),
            ("ada", "Ada Lovelace")
        );
        assert_eq!(ada.initials(), "AL");
        let bare = User::in_passwd(PASSWD, 1001).expect("listed");
        assert_eq!(
            (bare.name.as_str(), bare.initials().as_str()),
            ("bare", "B")
        );
        assert_eq!(User::in_passwd(PASSWD, 42), None);
    }
}
