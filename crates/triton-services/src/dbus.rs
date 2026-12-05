//! Shared D-Bus plumbing: snapshot an object tree, read typed properties, and
//! wait for a service to change without polling.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::time::Duration;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::{DynamicType, ObjectPath, OwnedObjectPath, OwnedVariant, Type, Variant};

use futures_util::stream::{SelectAll, select_all};
use futures_util::{Stream, StreamExt};
use serde::de::DeserializeOwned;
use zbus::proxy::MethodFlags;
use zbus::{Connection, MatchRule, Message, MessageStream, message};

/// Properties of one interface.
pub(crate) type Props = HashMap<String, OwnedVariant>;
/// Interfaces of one object.
pub(crate) type Interfaces = HashMap<String, Props>;
/// `org.freedesktop.DBus.ObjectManager.GetManagedObjects` reply.
pub(crate) type Objects = HashMap<OwnedObjectPath, Interfaces>;

/// How long a burst of signals takes to die down: one re-read covers it.
pub(crate) const SETTLE: Duration = Duration::from_millis(80);

/// Call `interface.method` on `destination` and decode the reply.
pub(crate) async fn call<B, R>(
    conn: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: serde::Serialize + DynamicType,
    R: DeserializeOwned + Type,
{
    let reply = conn
        .call_method(Some(destination), path, Some(interface), method, body)
        .await?;
    reply.body().deserialize::<R>()
}

pub(crate) async fn managed_objects(
    conn: &Connection,
    destination: &str,
    root: &str,
) -> zbus::Result<Objects> {
    call(
        conn,
        destination,
        root,
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        &(),
    )
    .await
}

pub(crate) async fn get_all(
    conn: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
) -> zbus::Result<Props> {
    call(
        conn,
        destination,
        path,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        &(interface,),
    )
    .await
}

pub(crate) async fn set_property(
    conn: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
    name: &str,
    value: Variant<'_>,
) -> zbus::Result<()> {
    conn.call_method(
        Some(destination),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &(interface, name, value),
    )
    .await
    .map(drop)
}

pub(crate) fn boolean(props: &Props, name: &str) -> bool {
    props
        .get(name)
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(false)
}

pub(crate) fn string(props: &Props, name: &str) -> Option<String> {
    props
        .get(name)
        .and_then(|v| v.downcast_ref::<&str>().ok().map(str::to_owned))
}

pub(crate) fn unsigned(props: &Props, name: &str) -> Option<u32> {
    props.get(name).and_then(|v| v.downcast_ref::<u32>().ok())
}

pub(crate) fn byte(props: &Props, name: &str) -> Option<u8> {
    props.get(name).and_then(|v| v.downcast_ref::<u8>().ok())
}

pub(crate) fn int64(props: &Props, name: &str) -> Option<i64> {
    props.get(name).and_then(|v| v.downcast_ref::<i64>().ok())
}

pub(crate) fn double(props: &Props, name: &str) -> Option<f64> {
    props.get(name).and_then(|v| v.downcast_ref::<f64>().ok())
}

pub(crate) fn object_path(props: &Props, name: &str) -> Option<String> {
    props.get(name).and_then(|v| {
        v.downcast_ref::<ObjectPath<'_>>()
            .ok()
            .map(|p| p.as_str().to_owned())
            // `/` is D-Bus for "none".
            .filter(|p| p != "/")
    })
}

pub(crate) fn bytes(props: &Props, name: &str) -> Option<Vec<u8>> {
    let value = props.get(name)?.try_clone().ok()?;
    Vec::<u8>::try_from(value).ok()
}

/// Take `name`, or wait in line for it: another daemon may hold it now and
/// leave later. Once held it is kept: a daemon started after the shell waits
/// in line instead of quietly taking over.
pub(crate) async fn claim(conn: &Connection, name: &str) -> zbus::Result<()> {
    let reply = conn
        .request_name_with_flags(name, RequestNameFlags::REPLACE_EXISTING)
        .await?;
    if reply == RequestNameReply::InQueue {
        tracing::warn!(
            name,
            "another daemon holds this name; waiting for it to leave"
        );
    }
    Ok(())
}

/// Signals a watcher holds before the connection waits for it to take them.
/// The connection reads for every watcher at once, so one busy re-reading a
/// service (zbus's default holds 64) would hold back the rest; this leaves
/// room for a burst.
const QUEUED: NonZeroUsize = NonZeroUsize::new(256).expect("not zero");

/// Each time `service` comes (back) onto the bus. What it was told before, it
/// has forgotten.
pub(crate) async fn arrivals(conn: &Connection, service: &str) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, service)
        // An empty old owner: it was not there before.
        .arg(1, "")
        .build()?;
    MessageStream::for_match_rule(rule, conn, Some(QUEUED)).await
}

/// Signals that mean "re-read these services": anything they emit, plus
/// their names appearing or vanishing.
pub(crate) struct Changes {
    streams: SelectAll<MessageStream>,
    filter: Owners,
    /// Deadline of an in-progress settle burst, kept across cancellation so a
    /// `select!` branch winning mid-settle never drops the burst.
    settling: Option<tokio::time::Instant>,
}

/// Which signals count for a [`Changes`]. zbus routes signals locally without
/// looking at a well-known sender, so every signal on the connection reaches
/// every watcher; only those from the current owner of a watched name, or
/// about a watched name, count.
#[derive(Debug, Default)]
struct Owners {
    /// Well-known name -> unique name holding it, for the watched names.
    held: HashMap<String, Option<String>>,
    /// Services that exit when idle and start again when called: their name
    /// leaving changes nothing they said.
    idle: Vec<String>,
}

impl Owners {
    /// Whether `message` counts, following owner changes of watched names.
    fn counts(&mut self, message: &Message) -> bool {
        if let Some((name, new)) = owner_change(message) {
            let Some(owner) = self.held.get_mut(&name) else {
                return false;
            };
            let left = new.is_empty();
            *owner = (!left).then_some(new);
            return !(left && self.idle.contains(&name));
        }
        let header = message.header();
        let Some(sender) = header.sender() else {
            return false;
        };
        self.held_by(sender.as_str())
    }

    fn held_by(&self, sender: &str) -> bool {
        self.held
            .values()
            .any(|owner| owner.as_deref() == Some(sender))
    }
}

impl Changes {
    pub(crate) async fn watch(conn: &Connection, service: &str) -> zbus::Result<Self> {
        Self::watch_all(conn, &[service]).await
    }

    pub(crate) async fn watch_all(conn: &Connection, services: &[&str]) -> zbus::Result<Self> {
        let mut streams = Vec::with_capacity(services.len() * 2);
        for service in services {
            let emitted = MatchRule::builder()
                .msg_type(message::Type::Signal)
                .sender(*service)
                .build()?;
            let owner = MatchRule::builder()
                .msg_type(message::Type::Signal)
                .sender("org.freedesktop.DBus")
                .member("NameOwnerChanged")
                .arg(0, *service)
                .build()?;
            streams.push(MessageStream::for_match_rule(emitted, conn, Some(QUEUED)).await?);
            streams.push(MessageStream::for_match_rule(owner, conn, Some(QUEUED)).await?);
        }
        // Asked after subscribing: an owner change in between is queued and
        // applied in order.
        let mut held = HashMap::with_capacity(services.len());
        for service in services {
            held.insert((*service).to_owned(), name_owner(conn, service).await);
        }
        Ok(Self {
            streams: select_all(streams),
            filter: Owners {
                held,
                idle: Vec::new(),
            },
            settling: None,
        })
    }

    /// A service that exits when idle and is started by the next call to it,
    /// such as `systemd-timedated`. Its leaving is not a change: re-reading
    /// then would start it again, and it would leave again, for ever. Read
    /// it after a change with [`get_all_running`].
    pub(crate) async fn on_demand(conn: &Connection, service: &str) -> zbus::Result<Self> {
        let mut changes = Self::watch(conn, service).await?;
        changes.filter.idle.push(service.to_owned());
        Ok(changes)
    }

    /// Wait for the next burst of signals and let it settle. Returns `false`
    /// once the connection is gone. Cancel-safe across both waiting and settle.
    pub(crate) async fn next(&mut self) -> bool {
        self.next_with(|_| {}).await
    }

    /// [`Changes::next`], handing `seen` each signal of the burst.
    pub(crate) async fn next_with(&mut self, mut seen: impl FnMut(&Message)) -> bool {
        let deadline = match self.settling {
            Some(deadline) => deadline,
            None => {
                loop {
                    match self.streams.next().await {
                        None => return false,
                        Some(Ok(message)) if self.filter.counts(&message) => {
                            seen(&message);
                            break;
                        }
                        Some(_) => {}
                    }
                }
                let deadline = tokio::time::Instant::now() + SETTLE;
                self.settling = Some(deadline);
                deadline
            }
        };
        while let Ok(Some(item)) = tokio::time::timeout_at(deadline, self.streams.next()).await {
            if let Ok(message) = item
                && self.filter.counts(&message)
            {
                seen(&message);
            }
        }
        self.settling = None;
        true
    }
}

/// The unique name holding `service` now, if any.
async fn name_owner(conn: &Connection, service: &str) -> Option<String> {
    call(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetNameOwner",
        &(service,),
    )
    .await
    .ok()
}

/// The name and new owner (empty when it left) of a `NameOwnerChanged`.
fn owner_change(message: &Message) -> Option<(String, String)> {
    let header = message.header();
    if header.member()?.as_str() != "NameOwnerChanged"
        || header.interface()?.as_str() != "org.freedesktop.DBus"
    {
        return None;
    }
    let (name, _, new): (String, String, String) = message.body().deserialize().ok()?;
    Some((name, new))
}

/// The name of a `NameOwnerChanged` signal, and whether it has an owner now.
pub(crate) fn owner_changed(message: &Message) -> Option<(String, bool)> {
    owner_change(message).map(|(name, new)| (name, !new.is_empty()))
}

/// `GetAll` that does not start `destination` when it is not running: for
/// following a service that exits when idle.
pub(crate) async fn get_all_running(
    conn: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
) -> zbus::Result<Props> {
    let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(conn)
        .destination(destination)
        .path(path)
        .interface("org.freedesktop.DBus.Properties")
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    proxy
        .call_with_flags("GetAll", MethodFlags::NO_AUTO_START, &(interface,))
        .await?
        .ok_or_else(|| zbus::Error::Failure("no reply".to_owned()))
}

/// After the first of a burst: hand `seen` everything else that arrives within
/// [`SETTLE`] of it, so the burst costs one re-read.
pub(crate) async fn settle<S: Stream + Unpin>(stream: &mut S, mut seen: impl FnMut(S::Item)) {
    let deadline = tokio::time::Instant::now() + SETTLE;
    while let Ok(Some(item)) = tokio::time::timeout_at(deadline, stream.next()).await {
        seen(item);
    }
}

/// Whether the caller of a method is whoever holds the name `service`.
pub(crate) async fn from_owner(
    conn: &Connection,
    header: &zbus::message::Header<'_>,
    service: &str,
) -> bool {
    let owner = name_owner(conn, service).await;
    matches!((owner, header.sender()), (Some(owner), Some(sender)) if sender.as_str() == owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owners(names: &[(&str, Option<&str>)], idle: &[&str]) -> Owners {
        Owners {
            held: names
                .iter()
                .map(|(name, owner)| ((*name).to_owned(), owner.map(str::to_owned)))
                .collect(),
            idle: idle.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn emitted(sender: &str) -> Message {
        Message::signal("/a", "org.example.A", "Changed")
            .sender(sender)
            .build(&())
            .unwrap()
    }

    fn renamed(name: &str, old: &str, new: &str) -> Message {
        Message::signal(
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameOwnerChanged",
        )
        .build(&(name, old, new))
        .unwrap()
    }

    #[test]
    fn only_the_watched_owner_counts() {
        let mut filter = owners(&[("org.example.A", Some(":1.5"))], &[]);
        assert!(filter.counts(&emitted(":1.5")));
        assert!(!filter.counts(&emitted(":1.9")));
    }

    #[test]
    fn owner_changes_follow_watched_names_only() {
        let mut filter = owners(&[("org.example.A", Some(":1.5"))], &[]);
        assert!(!filter.counts(&renamed("org.example.B", "", ":1.9")));
        assert!(!filter.counts(&emitted(":1.9")));

        assert!(filter.counts(&renamed("org.example.A", ":1.5", "")));
        assert!(!filter.counts(&emitted(":1.5")));

        assert!(filter.counts(&renamed("org.example.A", "", ":1.7")));
        assert!(filter.counts(&emitted(":1.7")));
        assert!(!filter.counts(&emitted(":1.5")));
    }

    #[test]
    fn an_idle_service_leaving_is_not_a_change() {
        let mut filter = owners(&[("org.example.A", Some(":1.5"))], &["org.example.A"]);
        assert!(!filter.counts(&renamed("org.example.A", ":1.5", "")));
        assert!(!filter.counts(&emitted(":1.5")));
        assert!(filter.counts(&renamed("org.example.A", "", ":1.6")));
        assert!(filter.counts(&emitted(":1.6")));
    }
}
