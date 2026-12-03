//! The signed-in user: `AccountsService` for the name and picture, `passwd`
//! for the password, and fprintd for fingerprints.

use std::path::PathBuf;
use std::process::Stdio;

use futures_util::StreamExt as _;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::OwnedObjectPath;
use zbus::{Connection, MatchRule, MessageStream, message};

use crate::autologin::AutoLogin;
use crate::dbus::{self, Changes};
use crate::model::{Account, Command, Enroll, Secret, Update};
use crate::model::{Event, Failure};
use crate::runtime::{Shown, Sink};

const ACCOUNTS: &str = "org.freedesktop.Accounts";
const USER: &str = "org.freedesktop.Accounts.User";
const FPRINT: &str = "net.reactivated.Fprint";
const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
const MANAGER: &str = "net.reactivated.Fprint.Manager";
const DEVICE: &str = "net.reactivated.Fprint.Device";

struct User {
    conn: Connection,
    uid: u32,
    passwd: PathBuf,
    auto_login: AutoLogin,
}

impl User {
    async fn path(&self) -> zbus::Result<OwnedObjectPath> {
        let body = (i64::from(self.uid),);
        dbus::call(
            &self.conn,
            ACCOUNTS,
            "/org/freedesktop/Accounts",
            ACCOUNTS,
            "FindUserById",
            &body,
        )
        .await
    }

    async fn reader(&self) -> Option<OwnedObjectPath> {
        dbus::call(
            &self.conn,
            FPRINT,
            MANAGER_PATH,
            MANAGER,
            "GetDefaultDevice",
            &(),
        )
        .await
        .inspect_err(|err| debug!(%err, "no fingerprint reader"))
        .ok()
    }

    /// The fingers enrolled; `None` without a reader. fprintd exits when
    /// idle, so this is read only when they may have changed.
    async fn fingerprints(&self) -> Option<Vec<String>> {
        let reader = self.reader().await?;
        // An empty name is the caller's own.
        let listed = dbus::call(
            &self.conn,
            FPRINT,
            reader.as_str(),
            DEVICE,
            "ListEnrolledFingers",
            &("",),
        )
        .await;
        // It is an error to have none.
        Some(listed.unwrap_or_default())
    }

    async fn read(&self, fingerprints: Option<Vec<String>>) -> Option<Account> {
        let path = self.path().await.ok()?;
        let props = dbus::get_all(&self.conn, ACCOUNTS, path.as_str(), USER)
            .await
            .ok()?;
        let user = dbus::string(&props, "UserName")?;
        let icon = dbus::string(&props, "IconFile")
            .map(PathBuf::from)
            .filter(|p| p.is_file());
        Some(Account {
            name: dbus::string(&props, "RealName").unwrap_or_default(),
            auto_login: self.auto_login.read(&user),
            user,
            icon,
            fingerprints,
        })
    }

    async fn set(&self, method: &str, value: &str) -> zbus::Result<()> {
        let path = self.path().await?;
        dbus::call(&self.conn, ACCOUNTS, path.as_str(), USER, method, &(value,)).await
    }

    /// `passwd` asks for the old password, then the new one twice.
    async fn change_password(&self, old: &Secret, new: &Secret) -> std::io::Result<bool> {
        let mut child = tokio::process::Command::new(&self.passwd)
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let said = format!("{}\n{n}\n{n}\n", old.expose(), n = new.expose());
            // It may give up before reading it all.
            let _ = stdin.write_all(said.as_bytes()).await;
        }
        Ok(child.wait().await?.success())
    }
}

/// One go at enrolling a finger, with the reader claimed while it lasts.
struct Enrolling {
    reader: String,
    statuses: MessageStream,
    at: Enroll,
}

async fn enroll(user: &User, finger: &str) -> zbus::Result<Enrolling> {
    let reader = user
        .reader()
        .await
        .ok_or_else(|| zbus::Error::Failure("no reader".to_owned()))?;
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(FPRINT)
        .path(reader.as_str())
        .member("EnrollStatus")
        .build()?;
    let statuses = MessageStream::for_match_rule(rule, &user.conn, None).await?;
    let stages = dbus::get_all(&user.conn, FPRINT, reader.as_str(), DEVICE)
        .await
        .ok()
        .and_then(|p| {
            p.get("num-enroll-stages")
                .and_then(|v| v.downcast_ref::<i32>().ok())
        })
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let call = |method, body: &'static str| {
        let conn = user.conn.clone();
        let reader = reader.as_str().to_owned();
        let body = body.to_owned();
        async move { dbus::call::<_, ()>(&conn, FPRINT, &reader, DEVICE, method, &(body,)).await }
    };
    call("Claim", "").await?;
    let started = dbus::call::<_, ()>(
        &user.conn,
        FPRINT,
        reader.as_str(),
        DEVICE,
        "EnrollStart",
        &(finger,),
    )
    .await;
    if let Err(err) = started {
        release(&user.conn, reader.as_str()).await;
        return Err(err);
    }
    Ok(Enrolling {
        reader: reader.as_str().to_owned(),
        statuses,
        at: Enroll {
            finger: finger.to_owned(),
            passed: 0,
            stages,
            status: String::new(),
            done: false,
        },
    })
}

async fn release(conn: &Connection, reader: &str) {
    for method in ["EnrollStop", "Release"] {
        let result: zbus::Result<()> = dbus::call(conn, FPRINT, reader, DEVICE, method, &()).await;
        if let Err(err) = result {
            debug!(%err, method, "fingerprint reader");
        }
    }
}

/// Fold in what the reader says.
fn heard(at: &mut Enroll, status: &str, done: bool) {
    if status == "enroll-stage-passed" {
        at.passed += 1;
    }
    status.clone_into(&mut at.status);
    at.done = done;
}

async fn next_status(enrolling: &mut Option<Enrolling>) -> Option<(String, bool)> {
    match enrolling {
        Some(e) => {
            let signal = e.statuses.next().await?.ok()?;
            signal.body().deserialize().ok()
        }
        None => std::future::pending().await,
    }
}

pub(crate) async fn run(
    conn: Connection,
    uid: u32,
    passwd: PathBuf,
    auto_login: AutoLogin,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let user = User {
        conn,
        uid,
        passwd,
        auto_login,
    };
    // Another tool changing the name or picture, or AccountsService
    // starting again, comes as a signal.
    let mut changes = match Changes::watch(&user.conn, ACCOUNTS).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch AccountsService");
            return;
        }
    };
    let mut enrolling: Option<Enrolling> = None;
    let mut fingerprints = user.fingerprints().await;
    let mut shown = Shown::new(sink.clone(), Update::Account);
    shown.show(user.read(fingerprints.clone()).await);
    loop {
        tokio::select! {
            alive = changes.next() => {
                if !alive {
                    return;
                }
                shown.show(user.read(fingerprints.clone()).await);
            }
            status = next_status(&mut enrolling) => {
                let Some(e) = enrolling.as_mut() else { continue };
                match status {
                    Some((status, done)) => heard(&mut e.at, &status, done),
                    None => heard(&mut e.at, "enroll-disconnected", true),
                }
                sink.update(Update::Enroll(Some(e.at.clone())));
                if e.at.done {
                    release(&user.conn, &e.reader).await;
                    enrolling = None;
                    fingerprints = user.fingerprints().await;
                    shown.show(user.read(fingerprints.clone()).await);
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                match command {
                    Command::SetRealName(name) => {
                        if let Err(err) = user.set("SetRealName", &name).await {
                            warn!(%err, "cannot set the name");
                            sink.event(Event::Failed(Failure::Account));
                        }
                    }
                    Command::SetAutoLogin(on) => {
                        let name = user.read(None).await.map(|a| a.user);
                        let set = match name {
                            Some(name) => user.auto_login.write(&name, on).await,
                            None => false,
                        };
                        if !set {
                            sink.event(Event::Failed(Failure::Account));
                        }
                    }
                    Command::SetAvatar(path) => {
                        if let Err(err) = user.set("SetIconFile", &path).await {
                            warn!(%err, "cannot set the picture");
                            sink.event(Event::Failed(Failure::Account));
                        }
                    }
                    Command::ChangePassword { old, new } => {
                        let changed = user.change_password(&old, &new).await;
                        let changed = changed.inspect_err(|err| warn!(%err, "cannot run passwd"));
                        sink.event(Event::PasswordChanged(changed.unwrap_or(false)));
                    }
                    Command::EnrollFinger(finger) => {
                        if let Some(old) = enrolling.take() {
                            release(&user.conn, &old.reader).await;
                        }
                        match enroll(&user, &finger).await {
                            Ok(started) => {
                                sink.update(Update::Enroll(Some(started.at.clone())));
                                enrolling = Some(started);
                            }
                            Err(err) => {
                                warn!(%err, "cannot enroll a finger");
                                sink.event(Event::Failed(Failure::Fingerprint));
                            }
                        }
                    }
                    Command::StopEnroll => {
                        if let Some(old) = enrolling.take() {
                            release(&user.conn, &old.reader).await;
                        }
                        sink.update(Update::Enroll(None));
                    }
                    Command::DeleteFingers => {
                        if let Some(reader) = user.reader().await {
                            let deleted = delete_fingers(&user.conn, reader.as_str()).await;
                            if let Err(err) = deleted {
                                warn!(%err, "cannot delete fingerprints");
                                sink.event(Event::Failed(Failure::Fingerprint));
                            }
                        }
                        fingerprints = user.fingerprints().await;
                    }
                    other => debug!(?other, "not an account command"),
                }
                shown.show(user.read(fingerprints.clone()).await);
            }
        }
    }
}

async fn delete_fingers(conn: &Connection, reader: &str) -> zbus::Result<()> {
    let claimed: zbus::Result<()> = dbus::call(conn, FPRINT, reader, DEVICE, "Claim", &("",)).await;
    claimed?;
    let deleted = dbus::call(conn, FPRINT, reader, DEVICE, "DeleteEnrolledFingers2", &()).await;
    release(conn, reader).await;
    deleted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passed_stages_are_counted_until_done() {
        let mut at = Enroll::default();
        heard(&mut at, "enroll-stage-passed", false);
        heard(&mut at, "enroll-swipe-too-short", false);
        heard(&mut at, "enroll-completed", true);
        assert_eq!((at.passed, at.done), (1, true));
        assert_eq!(at.status, "enroll-completed");
    }
}
