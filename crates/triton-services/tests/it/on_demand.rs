//! Services that exit when idle (timedated, GeoClue) are followed without
//! being started again each time they leave.

// Fake D-Bus objects unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use common::Bus;
use zbus::connection::Builder;
use zbus::{Connection, interface};

struct Timedate {
    zone: &'static str,
}

#[interface(name = "org.freedesktop.timedate1")]
impl Timedate {
    #[zbus(property)]
    fn timezone(&self) -> String {
        self.zone.to_owned()
    }
    #[zbus(property, name = "NTP")]
    fn ntp(&self) -> bool {
        true
    }
    #[zbus(property, name = "CanNTP")]
    fn can_ntp(&self) -> bool {
        true
    }
}

struct Manager;

#[interface(name = "org.freedesktop.GeoClue2.Manager")]
impl Manager {
    #[zbus(property)]
    fn in_use(&self) -> bool {
        true
    }
}

async fn timedated(address: &str, zone: &'static str) -> zbus::Result<Connection> {
    let conn = Builder::address(address)
        .serve_at("/org/freedesktop/timedate1", Timedate { zone })
        .name("org.freedesktop.timedate1")
        .build()
        .await?;
    Ok(conn)
}

async fn geoclue(address: &str) -> zbus::Result<Connection> {
    Builder::address(address)
        .serve_at("/org/freedesktop/GeoClue2/Manager", Manager)
        .name("org.freedesktop.GeoClue2")
        .build()
        .await
}

#[test]
fn a_service_leaving_when_idle_is_not_started_again() {
    let Some(bus) = Bus::start() else { return };
    let time_started = bus.activatable("org.freedesktop.timedate1");
    let location_started = bus.activatable("org.freedesktop.GeoClue2");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let time = runtime
        .block_on(timedated(&bus.address, "Europe/Oslo"))
        .unwrap();
    let location = runtime.block_on(geoclue(&bus.address)).unwrap();
    let (_services, mut seen) = common::start(bus.config());

    seen.until("zone", |s| {
        s.time.as_ref().is_some_and(|t| t.zone == "Europe/Oslo")
    });
    seen.until("location in use", |s| s.location_in_use);

    // Both exit, as they do when nobody needs them.
    drop(time);
    drop(location);
    seen.until("location no longer in use", |s| !s.location_in_use);
    // Back because something else asked for it: followed again.
    let _time = runtime
        .block_on(timedated(&bus.address, "Europe/Paris"))
        .unwrap();
    seen.until("zone again", |s| {
        s.time.as_ref().is_some_and(|t| t.zone == "Europe/Paris")
    });

    assert!(!time_started.exists(), "timedated was started again");
    assert!(!location_started.exists(), "GeoClue was started again");
}
