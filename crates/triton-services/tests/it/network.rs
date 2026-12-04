//! The NetworkManager client against a fake NetworkManager on a private bus.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, LinkState, Secret};
use zbus::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant, fdo, interface};

const SERVICE: &str = "org.freedesktop.NetworkManager";
type Log = Arc<Mutex<Vec<String>>>;
type Settings = HashMap<String, HashMap<String, OwnedVariant>>;

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).expect("valid path")
}

struct Manager {
    wifi: bool,
    log: Log,
}

#[interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        self.wifi
    }

    #[zbus(property)]
    fn set_wireless_enabled(&mut self, on: bool) {
        self.log.lock().unwrap().push(format!("wifi={on}"));
        self.wifi = on;
    }

    async fn activate_connection(
        &self,
        _connection: OwnedObjectPath,
        _device: OwnedObjectPath,
        _ap: OwnedObjectPath,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> fdo::Result<OwnedObjectPath> {
        self.log.lock().unwrap().push("activate-saved".into());
        let active = "/org/freedesktop/NetworkManager/ActiveConnection/1";
        server.at(active, Active { state: 2 }).await?;
        Ok(path(active))
    }

    async fn add_and_activate_connection(
        &self,
        settings: Settings,
        _device: OwnedObjectPath,
        ap: OwnedObjectPath,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
        let psk = settings
            .get("802-11-wireless-security")
            .and_then(|s| s.get("psk"))
            .and_then(|v| v.downcast_ref::<&str>().ok())
            .unwrap_or_default()
            .to_owned();
        self.log
            .lock()
            .unwrap()
            .push(format!("add psk={psk} ap={ap}"));
        let profile = "/org/freedesktop/NetworkManager/Settings/9";
        let active = "/org/freedesktop/NetworkManager/ActiveConnection/2";
        server
            .at(
                profile,
                Profile {
                    ssid: "Nereid".into(),
                    log: self.log.clone(),
                },
            )
            .await?;
        let state = if psk == "right" { 2 } else { 4 };
        server.at(active, Active { state }).await?;
        Ok((path(profile), path(active)))
    }
}

struct Active {
    state: u32,
}

#[interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }
}

struct Device {
    kind: u32,
    state: u32,
    log: Log,
}

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        self.kind
    }

    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }

    fn disconnect(&self) {
        self.log.lock().unwrap().push("disconnect".into());
    }
}

struct Wireless {
    active: &'static str,
    last_scan: i64,
}

#[interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    #[zbus(property)]
    fn active_access_point(&self) -> OwnedObjectPath {
        path(self.active)
    }

    #[zbus(property)]
    fn last_scan(&self) -> i64 {
        self.last_scan
    }

    async fn request_scan(
        &mut self,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.last_scan += 1;
        self.last_scan_changed(&emitter).await?;
        Ok(())
    }
}

struct AccessPoint {
    ssid: &'static str,
    strength: u8,
    secure: bool,
}

#[interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl AccessPoint {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        self.ssid.as_bytes().to_vec()
    }

    #[zbus(property)]
    fn strength(&self) -> u8 {
        self.strength
    }

    #[zbus(property)]
    fn flags(&self) -> u32 {
        u32::from(self.secure)
    }

    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        0
    }

    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        0
    }
}

struct SettingsRoot;

#[interface(name = "org.freedesktop.NetworkManager.Settings")]
impl SettingsRoot {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        vec![path("/org/freedesktop/NetworkManager/Settings/1")]
    }
}

struct Profile {
    ssid: String,
    log: Log,
}

#[interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Profile {
    #[zbus(signal)]
    async fn updated(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    fn get_settings(&self) -> HashMap<String, HashMap<String, Variant<'_>>> {
        self.log
            .lock()
            .unwrap()
            .push(format!("settings {}", self.ssid));
        HashMap::from([(
            "802-11-wireless".to_owned(),
            HashMap::from([(
                "ssid".to_owned(),
                Variant::from(self.ssid.as_bytes().to_vec()),
            )]),
        )])
    }

    fn delete(&self) {
        self.log
            .lock()
            .unwrap()
            .push(format!("delete {}", self.ssid));
    }
}

async fn fake(address: &str, log: Log) -> zbus::Result<Connection> {
    let conn = Builder::address(address).build().await?;
    let server = conn.object_server();
    server.at("/org/freedesktop", fdo::ObjectManager).await?;
    server
        .at(
            "/org/freedesktop/NetworkManager",
            Manager {
                wifi: true,
                log: log.clone(),
            },
        )
        .await?;
    let wifi = "/org/freedesktop/NetworkManager/Devices/1";
    server
        .at(
            wifi,
            Device {
                kind: 2,
                state: 100,
                log: log.clone(),
            },
        )
        .await?;
    server
        .at(
            wifi,
            Wireless {
                active: "/org/freedesktop/NetworkManager/AccessPoint/1",
                last_scan: 10,
            },
        )
        .await?;
    // Neptune twice (two radios), Nereid secure and unsaved, a hidden network.
    for (n, ssid, strength, secure) in [
        (1, "Neptune", 55, true),
        (2, "Neptune", 90, true),
        (3, "Nereid", 70, true),
        (4, "", 99, false),
    ] {
        server
            .at(
                format!("/org/freedesktop/NetworkManager/AccessPoint/{n}"),
                AccessPoint {
                    ssid,
                    strength,
                    secure,
                },
            )
            .await?;
    }
    server
        .at("/org/freedesktop/NetworkManager/Settings", SettingsRoot)
        .await?;
    server
        .at(
            "/org/freedesktop/NetworkManager/Settings/1",
            Profile {
                ssid: "Neptune".into(),
                log,
            },
        )
        .await?;
    conn.request_name(SERVICE).await?;
    Ok(conn)
}

#[test]
fn reads_scans_joins_and_forgets() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let _service = runtime
        .block_on(fake(&bus.address, log.clone()))
        .expect("fake NetworkManager");
    let (services, mut seen) = common::start(bus.config());
    let logged = |entry: &str| log.lock().unwrap().iter().any(|e| e.starts_with(entry));

    seen.until("the network list", |s| s.network.access_points.len() == 2);
    let net = &seen.state.network;
    assert!(net.available && net.wifi_present && net.wifi_enabled);
    let neptune = &net.access_points[0];
    assert_eq!(neptune.ssid, "Neptune");
    assert_eq!(neptune.state, LinkState::Connected);
    assert_eq!(neptune.strength, 55, "the connected radio, not the loudest");
    assert!(neptune.saved && neptune.secure);
    let nereid = &net.access_points[1];
    assert_eq!((nereid.ssid.as_str(), nereid.saved), ("Nereid", false));
    assert!(!net.scanning);

    services.send(Command::ScanWifi);
    // The fake finishes at once, so the flag may only ever be read as false.
    services.send(Command::DisconnectWifi);
    eventually("disconnect", || logged("disconnect"));

    services.send(Command::ConnectWifi {
        ssid: "Nereid".into(),
        password: Some(Secret::new("wrong")),
    });
    seen.until("the failed join", |s| {
        s.network.failed_ssid.as_deref() == Some("Nereid")
    });
    assert!(logged("add psk=wrong"));
    eventually("the rejected profile is removed", || {
        logged("delete Nereid")
    });

    services.send(Command::ConnectWifi {
        ssid: "Neptune".into(),
        password: None,
    });
    seen.until("a join clears the failure", |s| {
        s.network.failed_ssid.is_none()
    });
    eventually("saved profile used", || logged("activate-saved"));

    services.send(Command::ForgetWifi {
        ssid: "Neptune".into(),
    });
    eventually("forget", || logged("delete Neptune"));

    services.send(Command::SetWifi(false));
    seen.until("radio off", |s| !s.network.wifi_enabled);
    assert_eq!(seen.state.network.access_points, []);
}

#[test]
fn a_missing_service_reads_as_unavailable() {
    let Some(bus) = Bus::start() else { return };
    let (_services, mut seen) = common::start(bus.config());
    seen.until("session capabilities", |s| s.session.log_out);
    assert!(!seen.state.network.available);
    assert!(!seen.state.bluetooth.present);
    assert!(seen.state.power.battery.is_none());
    assert!(!seen.state.audio.available);
}

#[test]
fn saved_profiles_are_read_again_only_when_they_change() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let service = runtime
        .block_on(fake(&bus.address, log.clone()))
        .expect("fake NetworkManager");
    let (_services, mut seen) = common::start(bus.config());
    let reads = || {
        log.lock()
            .unwrap()
            .iter()
            .filter(|e| *e == "settings Neptune")
            .count()
    };
    seen.until("the network list", |s| s.network.access_points.len() == 2);
    let before = reads();

    // A background scan moves the signal of the network in use.
    let server = service.object_server();
    let ap = runtime
        .block_on(
            server.interface::<_, AccessPoint>("/org/freedesktop/NetworkManager/AccessPoint/1"),
        )
        .unwrap();
    runtime.block_on(async {
        ap.get_mut().await.strength = 60;
        ap.get()
            .await
            .strength_changed(ap.signal_emitter())
            .await
            .unwrap();
    });
    seen.until("the new strength", |s| {
        s.network
            .access_points
            .first()
            .is_some_and(|ap| ap.strength == 60)
    });
    assert_eq!(
        reads(),
        before,
        "profiles were read again for a signal change"
    );

    let profile = runtime
        .block_on(server.interface::<_, Profile>("/org/freedesktop/NetworkManager/Settings/1"))
        .unwrap();
    runtime
        .block_on(Profile::updated(profile.signal_emitter()))
        .unwrap();
    eventually("profiles read again", || reads() > before);
}
