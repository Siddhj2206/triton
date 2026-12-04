//! BlueZ, UPower, power profiles and logind clients against fakes.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{
    Command, DeviceKind, Event, Failure, Inhibitor, LinkState, PowerProfile, SessionAction,
};
use zbus::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, Variant, fdo, interface};

type Log = Arc<Mutex<Vec<String>>>;

fn push(log: &Log, entry: impl Into<String>) {
    log.lock().unwrap().push(entry.into());
}

struct Adapter {
    powered: bool,
    log: Log,
}

#[interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn powered(&self) -> bool {
        self.powered
    }

    #[zbus(property)]
    fn set_powered(&mut self, on: bool) {
        push(&self.log, format!("powered={on}"));
        self.powered = on;
    }

    #[zbus(property)]
    fn discovering(&self) -> bool {
        false
    }

    fn start_discovery(&self) {
        push(&self.log, "discover");
    }
}

struct Device {
    name: Option<&'static str>,
    icon: &'static str,
    paired: bool,
    connected: bool,
    log: Log,
}

#[interface(name = "org.bluez.Device1")]
impl Device {
    #[zbus(property)]
    fn name(&self) -> fdo::Result<String> {
        self.name
            .map(str::to_owned)
            .ok_or_else(|| fdo::Error::UnknownProperty("no name".into()))
    }

    #[zbus(property)]
    fn alias(&self) -> String {
        self.name.unwrap_or("AA:BB").to_owned()
    }

    #[zbus(property)]
    fn icon(&self) -> String {
        self.icon.to_owned()
    }

    #[zbus(property)]
    fn paired(&self) -> bool {
        self.paired
    }

    #[zbus(property)]
    fn connected(&self) -> bool {
        self.connected
    }

    #[zbus(property)]
    fn set_trusted(&mut self, on: bool) {
        push(&self.log, format!("trusted={on}"));
    }

    #[zbus(property)]
    fn trusted(&self) -> bool {
        false
    }

    fn pair(&mut self) {
        push(&self.log, "pair");
        self.paired = true;
    }

    async fn connect(
        &mut self,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        push(&self.log, "connect");
        self.connected = true;
        self.connected_changed(&emitter).await?;
        Ok(())
    }

    fn disconnect(&mut self) {
        push(&self.log, "disconnect");
        self.connected = false;
    }
}

struct DisplayDevice;

#[interface(name = "org.freedesktop.UPower.Device")]
impl DisplayDevice {
    #[zbus(property)]
    fn is_present(&self) -> bool {
        true
    }
    #[zbus(property, name = "Type")]
    fn kind(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn percentage(&self) -> f64 {
        41.6
    }
    #[zbus(property)]
    fn time_to_empty(&self) -> i64 {
        5400
    }
    #[zbus(property)]
    fn time_to_full(&self) -> i64 {
        0
    }
}

struct Profiles {
    active: String,
    log: Log,
}

#[interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl Profiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.active.clone()
    }

    #[zbus(property)]
    fn set_active_profile(&mut self, profile: String) {
        push(&self.log, format!("profile={profile}"));
        self.active = profile;
    }

    #[zbus(property)]
    fn profiles(&self) -> Vec<HashMap<String, Variant<'_>>> {
        ["power-saver", "balanced"]
            .map(|name| HashMap::from([("Profile".to_owned(), Variant::from(name))]))
            .to_vec()
    }
}

/// Where the delay inhibitor's lifetime can be watched from.
type Delay = Arc<Mutex<Option<std::io::PipeReader>>>;

struct Logind {
    log: Log,
    delay: Delay,
}

#[interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn can_suspend(&self) -> String {
        "inhibited".into()
    }
    fn can_reboot(&self) -> String {
        "challenge".into()
    }
    fn can_power_off(&self) -> String {
        "no".into()
    }
    fn list_inhibitors(&self) -> Vec<(String, String, String, String, u32, u32)> {
        let row = |what: &str, who: &str, why: &str, mode: &str| {
            (what.into(), who.into(), why.into(), mode.into(), 1000, 1)
        };
        vec![
            row("shutdown:sleep", "Updater", "Installing", "block"),
            row("shutdown", "Player", "Saving", "delay"),
            row("handle-lid-switch", "Dock", "Docked", "block"),
        ]
    }
    fn inhibit(
        &self,
        what: String,
        who: String,
        _why: String,
        mode: String,
    ) -> fdo::Result<zbus::OwnedFd> {
        let (reader, writer) = std::io::pipe().map_err(|e| fdo::Error::Failed(e.to_string()))?;
        *self.delay.lock().unwrap() = Some(reader);
        push(&self.log, format!("inhibit {what} {who} {mode}"));
        Ok(std::os::fd::OwnedFd::from(writer).into())
    }
    #[zbus(signal)]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
    fn suspend(&self, interactive: bool) {
        push(&self.log, format!("suspend {interactive}"));
    }
    /// Waits as if polkit were asking for a password nobody types.
    async fn set_reboot_to_boot_loader_entry(&self, id: String) {
        push(&self.log, format!("boot {id}"));
        std::future::pending::<()>().await;
    }
    fn reboot(&self, _interactive: bool) -> fdo::Result<()> {
        Err(fdo::Error::AccessDenied("inhibited".into()))
    }
}

struct Session {
    log: Log,
}

#[interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(signal)]
    async fn lock(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        // A shell starting into a locked session.
        true
    }
    fn set_locked_hint(&self, locked: bool) {
        push(&self.log, format!("locked-hint {locked}"));
    }
    fn set_brightness(&self, subsystem: String, name: String, value: u32) {
        push(&self.log, format!("brightness {subsystem}/{name}={value}"));
    }
}

async fn fake(address: &str, log: Log, delay: Delay) -> zbus::Result<Connection> {
    let conn = Builder::address(address).build().await?;
    let server = conn.object_server();
    server.at("/", fdo::ObjectManager).await?;
    server
        .at(
            "/org/bluez/hci0",
            Adapter {
                powered: true,
                log: log.clone(),
            },
        )
        .await?;
    for (path, name, icon, paired) in [
        ("/org/bluez/hci0/dev_1", Some("Buds"), "audio-headset", true),
        ("/org/bluez/hci0/dev_2", Some("Mouse"), "input-mouse", false),
        ("/org/bluez/hci0/dev_3", None, "", false),
    ] {
        server
            .at(
                path,
                Device {
                    name,
                    icon,
                    paired,
                    connected: false,
                    log: log.clone(),
                },
            )
            .await?;
    }
    server
        .at(
            "/org/freedesktop/UPower/devices/DisplayDevice",
            DisplayDevice,
        )
        .await?;
    server
        .at(
            "/org/freedesktop/UPower/PowerProfiles",
            Profiles {
                active: "balanced".into(),
                log: log.clone(),
            },
        )
        .await?;
    server
        .at(
            "/org/freedesktop/login1",
            Logind {
                log: log.clone(),
                delay,
            },
        )
        .await?;
    server
        .at("/org/freedesktop/login1/session/auto", Session { log })
        .await?;
    for name in [
        "org.bluez",
        "org.freedesktop.UPower",
        "org.freedesktop.UPower.PowerProfiles",
        "org.freedesktop.login1",
    ] {
        conn.request_name(name).await?;
    }
    Ok(conn)
}

#[test]
fn bluetooth_power_and_session() {
    let Some(bus) = Bus::start() else { return };
    let backlight = bus.dir.path().join("backlight/panel0");
    std::fs::create_dir_all(&backlight).unwrap();
    std::fs::write(backlight.join("max_brightness"), "200\n").unwrap();
    std::fs::write(backlight.join("brightness"), "100\n").unwrap();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let _service = runtime
        .block_on(fake(&bus.address, log.clone(), Delay::default()))
        .expect("fake services");
    let (services, mut seen) = common::start(bus.config());
    let logged = |entry: &str| log.lock().unwrap().iter().any(|e| e == entry);

    seen.until("devices", |s| s.bluetooth.devices.len() == 2);
    assert!(seen.state.bluetooth.present && seen.state.bluetooth.powered);
    let mouse = seen.state.bluetooth.devices[1].clone();
    assert_eq!(
        (mouse.name.as_str(), mouse.kind),
        ("Mouse", DeviceKind::Mouse)
    );
    assert!(!mouse.paired, "anonymous radios are not listed");

    seen.until("battery", |s| s.power.battery.is_some());
    let battery = seen.state.power.battery.unwrap();
    assert_eq!(
        (battery.percent, battery.charging, battery.seconds_left),
        (42, false, Some(5400))
    );
    assert_eq!(
        seen.state.power.active_profile,
        Some(PowerProfile::Balanced)
    );
    assert_eq!(seen.state.power.profiles.len(), 2);

    seen.until("session", |s| s.session.suspend);
    assert!(seen.state.session.restart, "challenge still counts");
    assert!(!seen.state.session.power_off);
    assert!(!seen.state.session.lock, "no locker installed");
    assert_eq!(seen.state.brightness, Some(50));

    services.send(Command::ConnectDevice(mouse.id.clone()));
    seen.until("mouse connected", |s| {
        s.bluetooth
            .devices
            .iter()
            .any(|d| d.id == mouse.id && d.state == LinkState::Connected)
    });
    for step in ["pair", "trusted=true", "connect"] {
        assert!(logged(step), "{step}");
    }

    services.send(Command::SetDiscovery(true));
    services.send(Command::SetBluetooth(false));
    eventually("adapter off", || logged("powered=false"));
    assert!(logged("discover"));

    services.send(Command::SetPowerProfile(PowerProfile::PowerSaver));
    eventually("profile", || logged("profile=power-saver"));

    services.send(Command::SetBrightness(25));
    seen.until("brightness", |s| s.brightness == Some(25));
    assert!(logged("brightness backlight/panel0=50"));

    services.send(Command::Session(SessionAction::Suspend));
    eventually("suspend", || logged("suspend true"));

    services.send(Command::Session(SessionAction::Restart));
    services.send(Command::Session(SessionAction::LogOut));
    // Any update folds into state; the two non-update events are collected.
    std::fs::write(backlight.join("brightness"), "200\n").unwrap();
    services.send(Command::Refresh);
    seen.until("refresh", |s| s.brightness == Some(100));
    seen.until("blockers", |s| {
        s.blockers
            == [Inhibitor {
                who: "Updater".to_owned(),
                why: "Installing".to_owned(),
            }]
    });
    seen.until_event("the refused restart", |e| {
        *e == Event::Failed(Failure::Session(SessionAction::Restart))
    });
    assert!(seen.others.contains(&Event::LogOut));
}

/// `true` once every holder of the inhibitor has let go of it.
fn released(delay: &Delay) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let held = delay.lock().unwrap();
    let Some(reader) = held.as_ref() else {
        return false;
    };
    let mut fds = [PollFd::new(reader, PollFlags::IN)];
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut fds, Some(&now)).is_ok() && fds[0].revents().contains(PollFlags::HUP)
}

#[test]
fn logind_can_lock_and_waits_for_the_lock_before_sleeping() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let delay = Delay::default();
    let service = runtime
        .block_on(fake(&bus.address, log.clone(), delay.clone()))
        .expect("fake services");
    let config = triton_services::Config {
        has_locker: true,
        ..bus.config()
    };
    let (services, mut seen) = common::start(config);
    let logged = |entry: &str| log.lock().unwrap().iter().any(|e| e == entry);
    let count = |entry: &str| log.lock().unwrap().iter().filter(|e| *e == entry).count();

    seen.until("a locker", |s| s.session.lock);
    seen.until_event("the lock put back", |e| *e == Event::LockRequested);
    eventually("delay held", || logged("inhibit sleep Triton delay"));

    let session = runtime
        .block_on(
            service
                .object_server()
                .interface::<_, Session>("/org/freedesktop/login1/session/auto"),
        )
        .unwrap();
    runtime
        .block_on(Session::lock(session.signal_emitter()))
        .unwrap();
    seen.until_event("lock request", |e| *e == Event::LockRequested);

    let manager = runtime
        .block_on(
            service
                .object_server()
                .interface::<_, Logind>("/org/freedesktop/login1"),
        )
        .unwrap();
    let sleep = |start| {
        runtime
            .block_on(Logind::prepare_for_sleep(manager.signal_emitter(), start))
            .unwrap();
    };
    sleep(true);
    seen.until_event("sleep", |e| *e == Event::SleepPending);
    assert!(!released(&delay), "still waiting for the screen to lock");
    services.send(Command::Locked(true));
    eventually("delay released", || released(&delay));
    assert!(logged("locked-hint true"));

    sleep(false);
    seen.until_event("waking", |e| *e == Event::Woke);
    eventually("delay taken again", || {
        count("inhibit sleep Triton delay") == 2
    });
    services.send(Command::Locked(false));
    eventually("hint cleared", || logged("locked-hint false"));
}

struct HeldProfiles {
    log: Log,
}

#[interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl HeldProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        "balanced".into()
    }

    fn hold_profile(&self, profile: String, _reason: String, _id: String) -> u32 {
        push(&self.log, format!("hold {profile}"));
        7
    }
}

async fn profiles_daemon(address: &str, log: Log) -> zbus::Result<Connection> {
    Builder::address(address)
        .serve_at(
            "/org/freedesktop/UPower/PowerProfiles",
            HeldProfiles { log },
        )
        .name("org.freedesktop.UPower.PowerProfiles")
        .build()
        .await
}

#[test]
fn power_saver_is_held_again_when_the_daemon_restarts() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let daemon = runtime
        .block_on(profiles_daemon(&bus.address, log.clone()))
        .unwrap();
    let (services, mut seen) = common::start(bus.config());
    let holds = || {
        log.lock()
            .unwrap()
            .iter()
            .filter(|e| *e == "hold power-saver")
            .count()
    };
    seen.until("profiles", |s| s.power.active_profile.is_some());

    services.send(Command::HoldPowerSaver(true));
    seen.until("held", |s| s.power.saver_held);
    assert_eq!(holds(), 1);

    drop(daemon);
    let _daemon = runtime
        .block_on(profiles_daemon(&bus.address, log.clone()))
        .unwrap();
    eventually("held again", || holds() == 2);
    seen.until("still held", |s| s.power.saver_held);
}

#[test]
fn a_restart_waiting_on_a_password_does_not_hold_up_locking() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let _service = runtime
        .block_on(fake(&bus.address, log.clone(), Delay::default()))
        .expect("fake services");
    let config = triton_services::Config {
        has_locker: true,
        ..bus.config()
    };
    let (services, mut seen) = common::start(config);
    let logged = |entry: &str| log.lock().unwrap().iter().any(|e| e == entry);
    seen.until("a locker", |s| s.session.lock);

    services.send(Command::RestartInto(triton_services::RestartInto::Loader(
        "windows.conf".to_owned(),
    )));
    eventually("asked", || logged("boot windows.conf"));
    services.send(Command::Locked(true));
    eventually("locked meanwhile", || logged("locked-hint true"));
}
