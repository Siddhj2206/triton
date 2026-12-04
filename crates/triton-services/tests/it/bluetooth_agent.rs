//! The pairing agent against a stand-in `BlueZ` on a private bus.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, PromptKind, Secret};
use zbus::connection::Builder;
use zbus::message::Header;
use zbus::{Connection, OwnedObjectPath, interface};

type Registered = Arc<Mutex<Option<String>>>;

struct AgentManager(Registered);

#[interface(name = "org.bluez.AgentManager1")]
impl AgentManager {
    fn register_agent(
        &self,
        _agent: OwnedObjectPath,
        capability: String,
        #[zbus(header)] header: Header<'_>,
    ) {
        assert_eq!(capability, "KeyboardDisplay");
        *self.0.lock().unwrap() = header.sender().map(ToString::to_string);
    }

    fn request_default_agent(&self, _agent: OwnedObjectPath) {}
}

async fn confirm(conn: &Connection, agent: &str) -> zbus::Result<()> {
    let device = OwnedObjectPath::try_from("/org/bluez/hci0/dev_AA")?;
    conn.call_method(
        Some(agent),
        "/org/triton/bluez_agent",
        Some("org.bluez.Agent1"),
        "RequestConfirmation",
        &(device, 4217u32),
    )
    .await
    .map(drop)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_number_to_compare_is_put_up_and_the_answer_goes_back() {
    let Some(bus) = Bus::start() else { return };
    let registered = Registered::default();
    let bluez = Builder::address(bus.address.as_str())
        .name("org.bluez")
        .serve_at("/org/bluez", AgentManager(registered.clone()))
        .build()
        .await
        .unwrap();
    let (services, mut collector) = common::start(bus.config());
    eventually("registration", || registered.lock().unwrap().is_some());
    let agent = registered.lock().unwrap().clone().unwrap();

    for yes in [true, false] {
        let (conn, agent) = (bluez.clone(), agent.clone());
        let call = tokio::spawn(async move { confirm(&conn, &agent).await });
        tokio::task::block_in_place(|| {
            collector.until("the question", |s| s.bluetooth_auth.is_some());
            let request = collector.state.bluetooth_auth.clone().unwrap();
            let number = PromptKind::Confirm(Some("004217".to_owned()));
            assert_eq!(request.kind, number);
            services.send(if yes {
                Command::AuthRespond(request.id, Secret::new(""))
            } else {
                Command::AuthCancel(request.id)
            });
            collector.until("the prompt closing", |s| s.bluetooth_auth.is_none());
        });
        assert_eq!(call.await.unwrap().is_ok(), yes);
    }
}
