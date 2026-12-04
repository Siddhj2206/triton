//! The keyring prompter against a stand-in Secret Service on a private bus,
//! speaking gcr's prompter protocol as oo7-daemon does.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, PromptKind, Secret};
use zbus::connection::Builder;
use zbus::{Connection, OwnedObjectPath, Variant, interface};

const PROMPTER: &str = "org.gnome.keyring.SystemPrompter";
const PATH: &str = "/org/gnome/keyring/Prompter";
const IFACE: &str = "org.gnome.keyring.internal.Prompter";
const CALLBACK: &str = "/org/gnome/keyring/Prompt/p0";

#[derive(Default)]
struct Heard {
    ready: Vec<(String, String)>,
    done: bool,
}

struct Callback(Arc<Mutex<Heard>>);

#[interface(name = "org.gnome.keyring.internal.Prompter.Callback")]
impl Callback {
    fn prompt_ready(
        &self,
        reply: String,
        _properties: HashMap<String, Variant<'_>>,
        exchange: String,
    ) {
        self.0.lock().unwrap().ready.push((reply, exchange));
    }

    fn prompt_done(&self) {
        self.0.lock().unwrap().done = true;
    }
}

async fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(
    conn: &Connection,
    method: &str,
    body: &B,
) {
    conn.call_method(Some(PROMPTER), PATH, Some(IFACE), method, body)
        .await
        .unwrap();
}

/// A client's half of the exchange: any valid public number will do here.
const CLIENT: &str = "[sx-aes-1]\npublic=Ag==\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_keyring_is_unlocked_with_a_sealed_password() {
    let Some(bus) = Bus::start() else { return };
    let heard = Arc::new(Mutex::new(Heard::default()));
    let client = Builder::address(bus.address.as_str())
        .serve_at(CALLBACK, Callback(heard.clone()))
        .build()
        .await
        .unwrap();
    let (services, mut collector) = common::start(bus.config());
    let path = OwnedObjectPath::try_from(CALLBACK).unwrap();
    // The prompter takes its name once it starts.
    let mut begun = false;
    for _ in 0..100 {
        let reply = client
            .call_method(
                Some(PROMPTER),
                PATH,
                Some(IFACE),
                "BeginPrompting",
                &(&path,),
            )
            .await;
        if reply.is_ok() {
            begun = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(begun, "the prompter is on the bus");
    eventually("ready", || heard.lock().unwrap().ready.len() == 1);
    let (reply, exchange) = heard.lock().unwrap().ready[0].clone();
    assert_eq!(reply, "");
    assert!(exchange.starts_with("[sx-aes-1]\npublic="));

    let props: HashMap<&str, Variant<'_>> = HashMap::from([
        ("message", Variant::from("Authentication required")),
        (
            "description",
            Variant::from("An application wants access to the keyring “Login”, but it is locked"),
        ),
        ("password-new", Variant::from(false)),
    ]);
    call(
        &client,
        "PerformPrompt",
        &(&path, "password", &props, CLIENT),
    )
    .await;
    tokio::task::block_in_place(|| {
        collector.until("the question", |s| s.keyring_auth.is_some());
    });
    let request = collector.state.keyring_auth.clone().unwrap();
    assert_eq!(request.kind, PromptKind::Password);
    assert_eq!(request.title.as_deref(), Some("Authentication required"));
    assert!(request.message.contains("“Login”"));
    services.send(Command::AuthRespond(request.id, Secret::new("hunter2")));
    eventually("the answer", || heard.lock().unwrap().ready.len() == 2);
    let (reply, exchange) = heard.lock().unwrap().ready[1].clone();
    assert_eq!(reply, "yes");
    assert!(exchange.contains("\nsecret=") && exchange.contains("\niv="));
    assert!(!exchange.contains("hunter2"));

    call(&client, "StopPrompting", &(&path,)).await;
    tokio::task::block_in_place(|| {
        collector.until("the prompt closing", |s| s.keyring_auth.is_none());
    });
    eventually("done", || heard.lock().unwrap().done);
}
