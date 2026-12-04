//! Thunderbolt authorisation against a stand-in `boltd` and polkit on a
//! private bus.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, Event};
use zbus::connection::Builder;
use zbus::{OwnedObjectPath, OwnedVariant, interface};

const DEVICE: &str = "/org/freedesktop/bolt/devices/dock";

struct Manager(Arc<Mutex<Vec<String>>>);

#[interface(name = "org.freedesktop.bolt1.Manager")]
impl Manager {
    #[zbus(property)]
    fn auth_mode(&self) -> String {
        "enabled".to_owned()
    }

    fn enroll_device(&self, uid: String, policy: String, flags: String) -> OwnedObjectPath {
        assert_eq!((policy.as_str(), flags.as_str()), ("default", "none"));
        self.0.lock().unwrap().push(uid);
        OwnedObjectPath::try_from(DEVICE).unwrap()
    }
}

struct Device;

#[interface(name = "org.freedesktop.bolt1.Device")]
impl Device {
    #[zbus(property)]
    fn status(&self) -> String {
        "connected".to_owned()
    }
    #[zbus(property)]
    fn uid(&self) -> String {
        "dock-uid".to_owned()
    }
    #[zbus(property)]
    fn name(&self) -> String {
        "Dock".to_owned()
    }
}

struct Authority;

#[interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Authority {
    fn check_authorization(
        &self,
        _subject: (String, HashMap<String, OwnedVariant>),
        action: String,
        _details: HashMap<String, String>,
        _flags: u32,
        _cancel: String,
    ) -> (bool, bool, HashMap<String, String>) {
        (
            action == "org.freedesktop.bolt.enroll",
            false,
            HashMap::new(),
        )
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_is_offered_and_enrolled() {
    let Some(bus) = Bus::start() else { return };
    let enrolled = Arc::new(Mutex::new(Vec::new()));
    let bolt = Builder::address(bus.address.as_str())
        .name("org.freedesktop.bolt")
        .serve_at("/org/freedesktop/bolt", Manager(enrolled.clone()))
        .serve_at(DEVICE, Device)
        .build()
        .await
        .unwrap();
    let _polkit = Builder::address(bus.address.as_str())
        .name("org.freedesktop.PolicyKit1")
        .serve_at("/org/freedesktop/PolicyKit1/Authority", Authority)
        .build()
        .await
        .unwrap();
    let (services, mut collector) = common::start(bus.config());
    // Said until heard: the service may not be listening yet.
    // Kept here: the announcer stops, boltd must not.
    let _bolt = bolt.clone();
    let announcing = tokio::spawn(async move {
        let path = OwnedObjectPath::try_from(DEVICE).unwrap();
        loop {
            bolt.emit_signal(
                None::<()>,
                "/org/freedesktop/bolt",
                "org.freedesktop.bolt1.Manager",
                "DeviceAdded",
                &(&path,),
            )
            .await
            .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    });
    tokio::task::block_in_place(|| {
        collector.until_event("the device", |e| {
            matches!(e, Event::ThunderboltAdded { uid, name, allowed: true }
                if uid == "dock-uid" && name == "Dock")
        });
    });
    announcing.abort();
    services.send(Command::EnrollThunderbolt("dock-uid".to_owned()));
    tokio::task::block_in_place(|| {
        eventually("enrolled", || {
            enrolled.lock().unwrap().as_slice() == ["dock-uid"]
        });
    });
}
