//! The notification server, driven the way a client drives it.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::collections::HashMap;

use common::{Bus, start};
use futures_util::StreamExt;
use triton_services::{
    CloseReason, Command, Event, NotificationImage, NotificationTimeout, Urgency,
};
use zbus::connection::Builder;
use zbus::{Connection, MessageStream, Variant};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

type Hints<'a> = HashMap<&'a str, Variant<'a>>;

async fn notify(
    client: &Connection,
    replaces: u32,
    summary: &str,
    actions: &[&str],
    hints: Hints<'_>,
    timeout: i32,
) -> u32 {
    client
        .call_method(
            Some(NAME),
            PATH,
            Some(NAME),
            "Notify",
            &(
                "Mail",
                replaces,
                "mail-unread",
                summary,
                "<b>Hello</b> &amp; bye",
                actions,
                hints,
                timeout,
            ),
        )
        .await
        .expect("Notify")
        .body()
        .deserialize()
        .expect("id")
}

/// The next signal from the server as `(member, id, argument)`.
async fn signal(stream: &mut MessageStream) -> (String, u32, String) {
    let message = tokio::time::timeout(std::time::Duration::from_secs(10), stream.next())
        .await
        .expect("a signal in time")
        .expect("open stream")
        .expect("a message");
    let member = message.header().member().expect("member").to_string();
    let body = message.body();
    if member == "NotificationClosed" {
        let (id, reason): (u32, u32) = body.deserialize().expect("body");
        (member, id, reason.to_string())
    } else {
        let (id, text): (u32, String) = body.deserialize().expect("body");
        (member, id, text)
    }
}

#[test]
fn notify_replace_act_and_close() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (services, mut seen) = start(bus.config());

    runtime.block_on(async {
        let client = Builder::address(bus.address.as_str())
            .build()
            .await
            .unwrap();
        // Wait until the server has claimed its name.
        let dbus = zbus::fdo::DBusProxy::new(&client).await.unwrap();
        while !dbus.name_has_owner(NAME.try_into().unwrap()).await.unwrap() {
            tokio::task::yield_now().await;
        }
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(NAME)
            .build()
            .unwrap();
        let mut signals = MessageStream::for_match_rule(rule, &client, None)
            .await
            .unwrap();

        let pixels = (2, 1, 8, true, 8, 4, vec![255_u8, 0, 0, 255, 0, 255, 0, 128]);
        let hints = Hints::from([
            ("urgency", Variant::from(2_u8)),
            ("desktop-entry", Variant::from("org.example.Mail")),
            ("value", Variant::from(140_i32)),
            ("transient", Variant::from(true)),
            ("image-data", Variant::from(zbus::Structure::from(pixels))),
        ]);
        let actions = [
            "default",
            "Open",
            "archive",
            "Archive",
            "inline-reply",
            "Reply",
        ];
        let first = notify(&client, 0, "New mail", &actions, hints, 0).await;
        let second = notify(&client, 0, "Other", &[], Hints::new(), 2500).await;
        assert_ne!(first, second);
        let replaced = notify(&client, second, "Other, again", &[], Hints::new(), -1).await;
        assert_eq!(replaced, second);

        let services = services.clone();
        services.send(Command::InvokeAction(first, "archive".into()));
        assert_eq!(
            signal(&mut signals).await,
            ("ActionInvoked".into(), first, "archive".into())
        );
        services.send(Command::ReplyToNotification(first, "ok".into()));
        assert_eq!(
            signal(&mut signals).await,
            ("NotificationReplied".into(), first, "ok".into())
        );
        services.send(Command::CloseNotification(first, CloseReason::Dismissed));
        assert_eq!(
            signal(&mut signals).await,
            ("NotificationClosed".into(), first, "2".into())
        );
        // Already closed: nothing more is said about it.
        services.send(Command::CloseNotification(first, CloseReason::Expired));

        client
            .call_method(
                Some(NAME),
                PATH,
                Some(NAME),
                "CloseNotification",
                &(second,),
            )
            .await
            .expect("CloseNotification");
        assert_eq!(
            signal(&mut signals).await,
            ("NotificationClosed".into(), second, "3".into())
        );
        // Replacing one that is gone posts a new one under a new id.
        let fresh = notify(&client, second, "Other, back", &[], Hints::new(), -1).await;
        assert_ne!(fresh, second);
    });

    // Drain events: three posts, then the withdrawal.
    seen.until_event("the withdrawal", |e| {
        matches!(e, Event::NotificationWithdrawn(_))
    });
    let posted: Vec<_> = seen
        .others
        .iter()
        .filter_map(|e| match e {
            Event::Notified(n) => Some(n.as_ref()),
            _ => None,
        })
        .collect();
    assert!(posted.len() >= 3);
    let mail = posted[0];
    assert_eq!(mail.app_name, "Mail");
    assert_eq!(mail.body, "Hello & bye");
    assert_eq!(mail.urgency, Urgency::Critical);
    assert_eq!(mail.timeout, NotificationTimeout::Never);
    assert_eq!(mail.desktop_entry.as_deref(), Some("org.example.Mail"));
    assert_eq!(mail.actions, [("archive".to_owned(), "Archive".to_owned())]);
    assert!(mail.default_action && mail.transient);
    assert_eq!(mail.reply_placeholder.as_deref(), Some("Reply"));
    assert_eq!(mail.progress, Some(100), "clamped");
    assert!(matches!(
        &mail.image,
        Some(NotificationImage::Pixels { width: 2, height: 1, rgba })
            if rgba.as_ref() == [255, 0, 0, 255, 0, 255, 0, 128]
    ));
    assert_eq!(posted[1].timeout, NotificationTimeout::Millis(2500));
    assert_eq!(posted[2].timeout, NotificationTimeout::Default);
}
