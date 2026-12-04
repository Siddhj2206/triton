//! The `NetworkManager` secret agent against a stand-in on a private bus.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, Secret};
use zbus::connection::Builder;
use zbus::message::Header;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant, interface};

type Registered = Arc<Mutex<Option<String>>>;
type Settings = HashMap<&'static str, HashMap<&'static str, Variant<'static>>>;
type Reply = HashMap<String, HashMap<String, OwnedVariant>>;

struct AgentManager(Registered);

#[interface(name = "org.freedesktop.NetworkManager.AgentManager")]
impl AgentManager {
    fn register(&self, _identifier: String, #[zbus(header)] header: Header<'_>) {
        *self.0.lock().unwrap() = header.sender().map(ToString::to_string);
    }
}

/// Ask for a Wi-Fi password, as `NetworkManager` would.
async fn ask(conn: &Connection, agent: &str, flags: u32) -> zbus::Result<Reply> {
    let connection: Settings = HashMap::from([
        ("connection", HashMap::from([("id", Variant::from("Home"))])),
        (
            "802-11-wireless-security",
            HashMap::from([("key-mgmt", Variant::from("wpa-psk"))]),
        ),
    ]);
    let path = OwnedObjectPath::try_from("/org/freedesktop/NetworkManager/Settings/1")?;
    let reply = conn
        .call_method(
            Some(agent),
            "/org/freedesktop/NetworkManager/SecretAgent",
            Some("org.freedesktop.NetworkManager.SecretAgent"),
            "GetSecrets",
            &(
                connection,
                path,
                "802-11-wireless-security",
                Vec::<String>::new(),
                flags,
            ),
        )
        .await?;
    reply.body().deserialize()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_networkmanager_lacks_is_asked_for_and_handed_back() {
    let Some(bus) = Bus::start() else { return };
    let registered = Registered::default();
    let manager = Builder::address(bus.address.as_str())
        .name("org.freedesktop.NetworkManager")
        .serve_at(
            "/org/freedesktop/NetworkManager/AgentManager",
            AgentManager(registered.clone()),
        )
        .build()
        .await
        .unwrap();
    let (services, mut collector) = common::start(bus.config());
    eventually("registration", || registered.lock().unwrap().is_some());
    let agent = registered.lock().unwrap().clone().unwrap();

    // Nobody else may raise a prompt, and none comes when it must stay quiet.
    let stranger = Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap();
    assert!(ask(&stranger, &agent, 1).await.is_err());
    assert!(ask(&manager, &agent, 0).await.is_err());

    let call = tokio::spawn(async move { ask(&manager, &agent, 1).await });
    tokio::task::block_in_place(|| {
        collector.until("the question", |s| s.network_auth.is_some());
        let request = collector.state.network_auth.clone().unwrap();
        assert!(request.message.contains("Home"));
        services.send(Command::AuthRespond(request.id, Secret::new("hunter22")));
        collector.until("the prompt closing", |s| s.network_auth.is_none());
    });
    let reply = call.await.unwrap().unwrap();
    let psk = &reply["802-11-wireless-security"]["psk"];
    assert_eq!(psk.downcast_ref::<&str>().unwrap(), "hunter22");
}
