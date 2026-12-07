//! Shared fingerprint reader operations for Settings and initial setup.

use futures_util::StreamExt as _;
use tracing::debug;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, message};

use crate::{Enroll, dbus};

const FPRINT: &str = "net.reactivated.Fprint";
const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
const MANAGER: &str = "net.reactivated.Fprint.Manager";
const DEVICE: &str = "net.reactivated.Fprint.Device";

pub async fn has_reader(conn: &Connection) -> bool {
    default_reader(conn).await.is_some()
}

/// Probe for a default fingerprint reader synchronously.
pub fn has_reader_blocking() -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    rt.block_on(async {
        let Ok(conn) = Connection::system().await else {
            return false;
        };
        has_reader(&conn).await
    })
}

/// Handle to a background fingerprint enrollment thread; dropping cancels it.
pub struct EnrollHandle {
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
}

impl EnrollHandle {
    pub fn cancel(mut self) {
        if let Some(tx) = self.cancel.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for EnrollHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.cancel.take() {
            let _ = tx.send(());
        }
    }
}

/// Run a fingerprint enrollment session on a background thread, delivering
/// progress updates and errors to the provided callbacks.
pub fn spawn_enroll(
    username: String,
    finger: String,
    on_update: impl Fn(Enroll) + Send + 'static,
    on_error: impl Fn(String) + Send + 'static,
) -> EnrollHandle {
    let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            on_error("Failed to start async runtime for fingerprint reader.".into());
            return;
        };
        rt.block_on(async {
            let Ok(conn) = Connection::system().await else {
                on_error("System bus unavailable for fingerprint reader.".into());
                return;
            };
            let mut session = match EnrollSession::start(&conn, &username, &finger).await {
                Ok(session) => session,
                Err(err) => {
                    on_error(format!("Could not start fingerprint enrollment: {err}"));
                    return;
                }
            };
            on_update(session.current().clone());
            loop {
                tokio::select! {
                    _ = &mut cancel_rx => {
                        session.stop().await;
                        return;
                    }
                    next = session.next() => {
                        let Some(status) = next else {
                            session.stop().await;
                            return;
                        };
                        let done = status.done;
                        on_update(status);
                        if done {
                            session.stop().await;
                            return;
                        }
                    }
                }
            }
        });
    });
    EnrollHandle {
        cancel: Some(cancel_tx),
    }
}

pub async fn default_reader(conn: &Connection) -> Option<OwnedObjectPath> {
    dbus::call(conn, FPRINT, MANAGER_PATH, MANAGER, "GetDefaultDevice", &())
        .await
        .inspect_err(|err| debug!(%err, "no fingerprint reader"))
        .ok()
}

/// The enrolled fingers, or `None` without a reader. An empty username
/// selects the caller's account.
pub async fn list_enrolled(conn: &Connection, username: &str) -> Option<Vec<String>> {
    let reader = default_reader(conn).await?;
    let listed = dbus::call(
        conn,
        FPRINT,
        reader.as_str(),
        DEVICE,
        "ListEnrolledFingers",
        &(username,),
    )
    .await;
    // It is an error to have none.
    Some(listed.unwrap_or_default())
}

/// One go at enrolling a finger, with the reader claimed while it lasts.
pub struct EnrollSession {
    conn: Connection,
    reader: OwnedObjectPath,
    statuses: MessageStream,
    at: Enroll,
}

impl EnrollSession {
    pub async fn start(conn: &Connection, username: &str, finger: &str) -> zbus::Result<Self> {
        let reader = default_reader(conn)
            .await
            .ok_or_else(|| zbus::Error::Failure("no reader".to_owned()))?;
        let rule = MatchRule::builder()
            .msg_type(message::Type::Signal)
            .sender(FPRINT)
            .path(reader.as_str())
            .interface(DEVICE)
            .member("EnrollStatus")
            .build()?;
        let statuses = MessageStream::for_match_rule(rule, conn, None).await?;
        let stages = dbus::get_all(conn, FPRINT, reader.as_str(), DEVICE)
            .await
            .ok()
            .and_then(|p| {
                p.get("num-enroll-stages")
                    .and_then(|v| v.downcast_ref::<i32>().ok())
            })
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0);
        dbus::call::<_, ()>(conn, FPRINT, reader.as_str(), DEVICE, "Claim", &(username,)).await?;
        let started = dbus::call::<_, ()>(
            conn,
            FPRINT,
            reader.as_str(),
            DEVICE,
            "EnrollStart",
            &(finger,),
        )
        .await;
        if let Err(err) = started {
            release(conn, reader.as_str()).await;
            return Err(err);
        }
        Ok(Self {
            conn: conn.clone(),
            reader,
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

    pub async fn next(&mut self) -> Option<Enroll> {
        let signal = self.statuses.next().await?.ok()?;
        let (status, done): (String, bool) = signal.body().deserialize().ok()?;
        heard(&mut self.at, &status, done);
        Some(self.at.clone())
    }

    pub async fn stop(self) {
        release(&self.conn, self.reader.as_str()).await;
    }

    pub fn current(&self) -> &Enroll {
        &self.at
    }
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

pub async fn delete_all(conn: &Connection, username: &str) -> zbus::Result<()> {
    let Some(reader) = default_reader(conn).await else {
        return Ok(());
    };
    let reader = reader.as_str();
    let claimed: zbus::Result<()> =
        dbus::call(conn, FPRINT, reader, DEVICE, "Claim", &(username,)).await;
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
