//! The signed-in user, managed by systemd-homed or AccountsService and passwd.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::AsyncWriteExt as _;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::{Connection, OwnedObjectPath};

use crate::autologin::AutoLogin;
use crate::dbus::{self, Changes};
use crate::model::{Account, Command, Enroll, Secret, Update};
use crate::model::{Event, Failure};
use crate::runtime::{Shown, Sink};
use crate::{fprintd, homed};

const ACCOUNTS: &str = "org.freedesktop.Accounts";
const USER: &str = "org.freedesktop.Accounts.User";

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

    async fn home(&self) -> Option<homed::HomedUser> {
        match homed::get_user_by_uid(&self.conn, self.uid).await {
            Ok(home) => home,
            Err(_) => homed::list_identity_files(Path::new(homed::IDENTITY_DIR))
                .into_iter()
                .find(|home| home.uid == Some(self.uid)),
        }
    }

    async fn read(&self, fingerprints: Option<Vec<String>>) -> Option<Account> {
        if let Some(home) = self.home().await {
            return Some(Account {
                name: home.real_name,
                icon: home.icon_name.and_then(|name| {
                    let path = PathBuf::from(&name);
                    if path.is_file() {
                        Some(path)
                    } else {
                        crate::icons::Theme::current().lookup(&name, 96)
                    }
                }),
                auto_login: self.auto_login.read(&home.user_name),
                user: home.user_name,
                fingerprints,
            });
        }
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

    async fn set_real_name(&self, name: &str) -> zbus::Result<()> {
        if let Some(home) = self.home().await {
            homed::update_profile(&self.conn, &home.user_name, Some(name), None).await
        } else {
            self.set("SetRealName", name).await
        }
    }

    async fn set_avatar(&self, path: &str) -> zbus::Result<()> {
        if let Some(home) = self.home().await {
            let icon = (!path.is_empty()).then_some(path);
            homed::update_profile(&self.conn, &home.user_name, None, Some(icon)).await
        } else {
            self.set("SetIconFile", path).await
        }
    }

    async fn change_password(&self, old: &Secret, new: &Secret) -> bool {
        if let Some(home) = self.home().await {
            homed::change_password(&self.conn, &home.user_name, old, new)
                .await
                .inspect_err(|_| warn!("systemd-homed could not change the password"))
                .is_ok()
        } else {
            self.change_passwd(old, new)
                .await
                .inspect_err(|err| warn!(%err, "cannot run passwd"))
                .unwrap_or(false)
        }
    }

    /// `passwd` asks for the old password, then the new one twice.
    async fn change_passwd(&self, old: &Secret, new: &Secret) -> std::io::Result<bool> {
        if [old, new]
            .iter()
            .any(|s| s.expose().contains(['\n', '\r', '\0']))
        {
            return Ok(false);
        }
        let mut child = tokio::process::Command::new(&self.passwd)
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("missing passwd input"))?;
        for line in [old, new, new] {
            stdin.write_all(line.expose().as_bytes()).await?;
            stdin.write_all(b"\n").await?;
        }
        drop(stdin);
        Ok(child.wait().await?.success())
    }
}

async fn next_status(enrolling: &mut Option<fprintd::EnrollSession>) -> Option<Enroll> {
    match enrolling {
        Some(session) => session.next().await,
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
    let mut changes = match Changes::watch_all(&user.conn, &[ACCOUNTS, homed::SERVICE]).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch account services");
            return;
        }
    };
    let mut enrolling = None;
    let mut fingerprints = fprintd::list_enrolled(&user.conn, "").await;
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
                let status = status.unwrap_or_else(|| Enroll {
                    status: "enroll-disconnected".to_owned(),
                    done: true,
                    ..e.current().clone()
                });
                let done = status.done;
                sink.update(Update::Enroll(Some(status)));
                if done {
                    if let Some(session) = enrolling.take() {
                        session.stop().await;
                    }
                    fingerprints = fprintd::list_enrolled(&user.conn, "").await;
                    shown.show(user.read(fingerprints.clone()).await);
                }
            }
            command = commands.recv() => {
                let Some(command) = command else {
                    if let Some(session) = enrolling.take() {
                        session.stop().await;
                    }
                    return;
                };
                match command {
                    Command::SetRealName(name) => {
                        if let Err(err) = user.set_real_name(&name).await {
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
                        if let Err(err) = user.set_avatar(&path).await {
                            warn!(%err, "cannot set the picture");
                            sink.event(Event::Failed(Failure::Account));
                        }
                    }
                    Command::ChangePassword { old, new } => {
                        let changed = user.change_password(&old, &new).await;
                        sink.event(Event::PasswordChanged(changed));
                    }
                    Command::EnrollFinger(finger) => {
                        if let Some(old) = enrolling.take() {
                            old.stop().await;
                        }
                        match fprintd::EnrollSession::start(&user.conn, "", &finger).await {
                            Ok(started) => {
                                sink.update(Update::Enroll(Some(started.current().clone())));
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
                            old.stop().await;
                        }
                        sink.update(Update::Enroll(None));
                    }
                    Command::DeleteFingers => {
                        if let Err(err) = fprintd::delete_all(&user.conn, "").await {
                            warn!(%err, "cannot delete fingerprints");
                            sink.event(Event::Failed(Failure::Fingerprint));
                        }
                        fingerprints = fprintd::list_enrolled(&user.conn, "").await;
                    }
                    other => debug!(?other, "not an account command"),
                }
                shown.show(user.read(fingerprints.clone()).await);
            }
        }
    }
}
