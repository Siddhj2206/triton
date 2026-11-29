//! Checking the password with PAM, off the UI thread.

use std::ffi::{CStr, CString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::thread;

use pam_client2::{Context, ConversationHandler, ErrorCode, Flag};
use tracing::error;
use triton_engine::EventSender;
use triton_services::Secret;

use super::LockEvent;

/// What became of one attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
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

/// The PAM stack to ask: the locker's own where one is installed, else
/// `login`. A missing file must never leave no way back in.
pub(super) fn service() -> &'static str {
    if Path::new("/etc/pam.d/triton-lock").exists() {
        "triton-lock"
    } else {
        "login"
    }
}

/// Answers PAM's questions with what was typed.
struct Typed {
    login: CString,
    password: CString,
}

impl ConversationHandler for Typed {
    fn prompt_echo_on(&mut self, _prompt: &CStr) -> Result<CString, ErrorCode> {
        Ok(self.login.clone())
    }

    fn prompt_echo_off(&mut self, _prompt: &CStr) -> Result<CString, ErrorCode> {
        Ok(self.password.clone())
    }

    fn text_info(&mut self, _msg: &CStr) {}

    fn error_msg(&mut self, _msg: &CStr) {}
}

fn check(service: &str, login: &str, password: &Secret) -> Verdict {
    let (Ok(name), Ok(typed)) = (CString::new(login), CString::new(password.expose())) else {
        return Verdict::Refused;
    };
    let conversation = Typed {
        login: name,
        password: typed,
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
            let verdict = check(service(), &login, &password);
            if events.send(LockEvent::Verdict(verdict)).is_err() {
                error!("the lock screen is gone");
            }
        });
    if let Err(err) = spawned {
        error!(%err, "cannot start the password check");
    }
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
