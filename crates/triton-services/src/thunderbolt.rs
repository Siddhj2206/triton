//! Thunderbolt devices waiting for authorisation, from `boltd`, as GNOME's
//! `status/thunderbolt.js` handles them: a device that arrives unauthorised is
//! enrolled when the user may do so without a password, and the shell says
//! why otherwise.

use futures_util::StreamExt as _;
use std::collections::HashMap;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, Variant, message};

use crate::dbus;
use crate::model::Command;
use crate::model::{Event, Failure};
use crate::runtime::Sink;

const BOLT: &str = "org.freedesktop.bolt";
const PATH: &str = "/org/freedesktop/bolt";
const MANAGER: &str = "org.freedesktop.bolt1.Manager";
const DEVICE: &str = "org.freedesktop.bolt1.Device";
const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
const ENROLL: &str = "org.freedesktop.bolt.enroll";

/// polkit's answer for enrolling without asking: GNOME's
/// `Polkit.Permission.allowed`.
async fn may_enroll(conn: &Connection) -> bool {
    let Some(me) = conn.unique_name() else {
        return false;
    };
    let subject = (
        "system-bus-name",
        HashMap::from([("name", Variant::from(me.as_str()))]),
    );
    let reply: zbus::Result<(bool, bool, HashMap<String, String>)> = dbus::call(
        conn,
        AUTHORITY,
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
        "CheckAuthorization",
        &(subject, ENROLL, HashMap::<&str, &str>::new(), 0u32, ""),
    )
    .await;
    reply
        .inspect_err(|err| debug!(%err, "cannot ask polkit about thunderbolt"))
        .is_ok_and(|(allowed, _, _)| allowed)
}

/// A device just added: whether it waits for authorisation, by uid and name.
async fn waiting(conn: &Connection, path: &str) -> Option<(String, String)> {
    let props = dbus::get_all(conn, BOLT, path, DEVICE).await.ok()?;
    if dbus::string(&props, "Status").as_deref() != Some("connected") {
        return None;
    }
    let manager = dbus::get_all(conn, BOLT, PATH, MANAGER).await.ok()?;
    let enabled = dbus::string(&manager, "AuthMode")
        .is_some_and(|mode| mode.split('|').any(|m| m == "enabled"));
    if !enabled {
        return None;
    }
    let uid = dbus::string(&props, "Uid")?;
    let name = dbus::string(&props, "Name")
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Thunderbolt device".to_owned());
    Some((uid, name))
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(BOLT)
        .interface(MANAGER)
        .member("DeviceAdded")
        .build();
    let mut added = match rule {
        Ok(rule) => match MessageStream::for_match_rule(rule, &conn, None).await {
            Ok(stream) => stream,
            Err(err) => {
                debug!(%err, "cannot watch boltd");
                return;
            }
        },
        Err(err) => {
            warn!(%err, "bad thunderbolt match rule");
            return;
        }
    };
    loop {
        tokio::select! {
            signal = added.next() => {
                let Some(Ok(signal)) = signal else { return };
                let Ok((path,)) = signal.body().deserialize::<(OwnedObjectPath,)>() else {
                    continue;
                };
                if let Some((uid, name)) = waiting(&conn, path.as_str()).await {
                    let allowed = may_enroll(&conn).await;
                    sink.event(Event::ThunderboltAdded { uid, name, allowed });
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                let Command::EnrollThunderbolt(uid) = command else {
                    debug!(?command, "not a thunderbolt command");
                    continue;
                };
                let enrolled: zbus::Result<OwnedObjectPath> = dbus::call(
                    &conn, BOLT, PATH, MANAGER, "EnrollDevice", &(uid.as_str(), "default", "none"),
                )
                .await;
                if let Err(err) = enrolled {
                    warn!(%err, "cannot enroll the thunderbolt device");
                    sink.event(Event::Failed(Failure::Thunderbolt));
                }
            }
        }
    }
}
