//! `NetworkManager`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;

use crate::dbus::{self, Changes, Objects};
use crate::model::{AccessPoint, Command, LinkState, Network, Secret, Update, Vpn, WifiSecurity};
use crate::runtime::{Event, Failure, Sink};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const ROOT: &str = "/org/freedesktop";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const SETTINGS_CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";

const DEVICE_ETHERNET: u32 = 1;
const DEVICE_WIFI: u32 = 2;
const STATE_PREPARE: u32 = 40;
const STATE_ACTIVATED: u32 = 100;
const ACTIVE_ACTIVATING: u32 = 1;
const ACTIVE_ACTIVATED: u32 = 2;
const ACTIVE_DEACTIVATED: u32 = 4;

/// Longest a join may take before it counts as failed.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);
/// A scan that never reports back stops being shown after this.
const SCAN_TIMEOUT: Duration = Duration::from_secs(15);

/// A saved Wi-Fi profile.
#[derive(Debug, Clone)]
struct Profile {
    path: String,
    ssid: String,
}

/// What was read from `NetworkManager`, plus the paths commands need.
#[derive(Debug, Default)]
struct Snapshot {
    network: Network,
    wifi_device: Option<String>,
    last_scan: i64,
    /// SSID to the strongest access point carrying it.
    access_points: HashMap<String, String>,
    profiles: Vec<Profile>,
}

/// The saved connections that matter: Wi-Fi networks and VPNs.
#[derive(Debug, Default)]
struct Saved {
    wifi: Vec<Profile>,
    /// Path and name.
    vpns: Vec<(String, String)>,
}

fn is_enterprise(props: &dbus::Props) -> bool {
    // The 802.1X key management bit.
    let flags = dbus::unsigned(props, "WpaFlags").unwrap_or(0)
        | dbus::unsigned(props, "RsnFlags").unwrap_or(0);
    flags & 0x200 != 0
}

/// Each VPN, and whether it is up.
fn vpns(objects: &Objects, saved: &[(String, String)]) -> Vec<Vpn> {
    let mut vpns: Vec<Vpn> = saved
        .iter()
        .map(|(path, name)| {
            let state = objects
                .values()
                .filter_map(|interfaces| interfaces.get(ACTIVE))
                .filter(|a| dbus::object_path(a, "Connection").as_deref() == Some(path))
                .find_map(|a| match dbus::unsigned(a, "State") {
                    Some(ACTIVE_ACTIVATED) => Some(LinkState::Connected),
                    Some(ACTIVE_ACTIVATING) => Some(LinkState::Connecting),
                    _ => None,
                });
            Vpn {
                id: path.clone(),
                name: name.clone(),
                state: state.unwrap_or(LinkState::Idle),
            }
        })
        .collect();
    vpns.sort_by(|a, b| a.name.cmp(&b.name));
    vpns
}

fn is_secure(props: &dbus::Props) -> bool {
    let privacy = dbus::unsigned(props, "Flags").unwrap_or(0) & 1 != 0;
    privacy
        || dbus::unsigned(props, "WpaFlags").unwrap_or(0) != 0
        || dbus::unsigned(props, "RsnFlags").unwrap_or(0) != 0
}

fn parse(manager: &dbus::Props, objects: &Objects, found: Saved) -> Snapshot {
    let profiles = found.wifi;
    let mut snapshot = Snapshot {
        network: Network {
            available: true,
            wifi_enabled: dbus::boolean(manager, "WirelessEnabled"),
            ..Network::default()
        },
        ..Snapshot::default()
    };
    snapshot.network.vpns = vpns(objects, &found.vpns);
    let saved: HashSet<&str> = profiles.iter().map(|p| p.ssid.as_str()).collect();

    let mut active_ap = None;
    let mut device_state = 0;
    for (path, interfaces) in objects {
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
        let state = dbus::unsigned(device, "State").unwrap_or(0);
        match dbus::unsigned(device, "DeviceType") {
            Some(DEVICE_ETHERNET) if state == STATE_ACTIVATED => {
                snapshot.network.wired_connected = true;
            }
            Some(DEVICE_WIFI) => {
                // With several radios, prefer the one in use.
                if snapshot.wifi_device.is_some() && state <= device_state {
                    continue;
                }
                snapshot.network.wifi_present = true;
                snapshot.wifi_device = Some(path.as_str().to_owned());
                device_state = state;
                if let Some(wireless) = interfaces.get(WIRELESS) {
                    active_ap = dbus::object_path(wireless, "ActiveAccessPoint");
                    snapshot.last_scan = dbus::int64(wireless, "LastScan").unwrap_or(0);
                }
            }
            _ => {}
        }
    }

    let mut merged: HashMap<String, (AccessPoint, u8)> = HashMap::new();
    for (path, interfaces) in objects {
        let Some(props) = interfaces.get(ACCESS_POINT) else {
            continue;
        };
        let Some(ssid) = dbus::bytes(props, "Ssid")
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let strength = dbus::byte(props, "Strength").unwrap_or(0);
        let active = active_ap.as_deref() == Some(path.as_str());
        let state = match (active, device_state) {
            (true, STATE_ACTIVATED) => LinkState::Connected,
            (true, STATE_PREPARE..STATE_ACTIVATED) => LinkState::Connecting,
            _ => LinkState::Idle,
        };
        let entry = merged.entry(ssid.clone()).or_insert_with(|| {
            (
                AccessPoint {
                    ssid: ssid.clone(),
                    strength: 0,
                    secure: is_secure(props),
                    saved: saved.contains(ssid.as_str()),
                    enterprise: is_enterprise(props),
                    state: LinkState::Idle,
                },
                0,
            )
        });
        if state != LinkState::Idle {
            entry.0.state = state;
        }
        // The connected access point's signal is the one that matters.
        if active || (entry.0.state == LinkState::Idle && strength >= entry.1) {
            entry.0.strength = strength;
        }
        if strength >= entry.1 {
            entry.1 = strength;
            snapshot
                .access_points
                .insert(ssid, path.as_str().to_owned());
        }
    }
    if snapshot.network.wifi_enabled {
        snapshot.network.access_points = merged.into_values().map(|(ap, _)| ap).collect();
        snapshot.network.sort();
    }
    snapshot.profiles = profiles;
    snapshot
}

type SettingsMap = HashMap<String, HashMap<String, OwnedVariant>>;

fn profile_ssid(settings: &SettingsMap) -> Option<String> {
    let wireless = settings.get("802-11-wireless")?;
    let ssid = dbus::bytes(wireless, "ssid")?;
    Some(String::from_utf8_lossy(&ssid).into_owned())
}

async fn profiles(conn: &Connection) -> Saved {
    let paths: Vec<OwnedObjectPath> = dbus::call(
        conn,
        SERVICE,
        SETTINGS_PATH,
        "org.freedesktop.NetworkManager.Settings",
        "ListConnections",
        &(),
    )
    .await
    .unwrap_or_default();
    let mut saved = Saved::default();
    for path in paths {
        let settings: zbus::Result<SettingsMap> = dbus::call(
            conn,
            SERVICE,
            path.as_str(),
            SETTINGS_CONNECTION,
            "GetSettings",
            &(),
        )
        .await;
        let Ok(settings) = settings else { continue };
        let text = |key: &str| {
            let held = settings.get("connection")?.get(key)?;
            held.downcast_ref::<&str>().ok().map(str::to_owned)
        };
        let path = path.as_str().to_owned();
        if let Some(ssid) = profile_ssid(&settings) {
            saved.wifi.push(Profile { path, ssid });
        } else if matches!(text("type").as_deref(), Some("vpn" | "wireguard")) {
            let name = text("id").unwrap_or_else(|| "VPN".to_owned());
            saved.vpns.push((path, name));
        }
    }
    saved
}

async fn read(conn: &Connection) -> Snapshot {
    let manager = match dbus::get_all(conn, SERVICE, PATH, SERVICE).await {
        Ok(props) => props,
        Err(err) => {
            debug!(%err, "NetworkManager unavailable");
            return Snapshot::default();
        }
    };
    let objects = dbus::managed_objects(conn, SERVICE, ROOT)
        .await
        .unwrap_or_default();
    parse(&manager, &objects, profiles(conn).await)
}

async fn set_wifi(conn: &Connection, on: bool) -> zbus::Result<()> {
    dbus::set_property(
        conn,
        SERVICE,
        PATH,
        SERVICE,
        "WirelessEnabled",
        Variant::from(on),
    )
    .await
}

/// Join a network. Returns `Err(ssid)` when the join did not succeed, having
/// removed any profile it created.
async fn connect(
    conn: &Connection,
    snapshot: &Snapshot,
    ssid: &str,
    password: Option<&Secret>,
) -> zbus::Result<bool> {
    let (Some(device), Some(ap)) = (
        snapshot.wifi_device.as_deref(),
        snapshot.access_points.get(ssid),
    ) else {
        return Ok(false);
    };
    let device = ObjectPath::try_from(device)?;
    let ap = ObjectPath::try_from(ap.as_str())?;
    let saved = snapshot.profiles.iter().find(|p| p.ssid == ssid);

    let (active, created) = if let (Some(profile), None) = (saved, password) {
        let profile = ObjectPath::try_from(profile.path.as_str())?;
        let active: OwnedObjectPath = dbus::call(
            conn,
            SERVICE,
            PATH,
            SERVICE,
            "ActivateConnection",
            &(&profile, &device, &ap),
        )
        .await?;
        (active, None)
    } else {
        // A new password replaces whatever was saved before.
        for profile in snapshot.profiles.iter().filter(|p| p.ssid == ssid) {
            delete(conn, &profile.path).await?;
        }
        let mut settings: HashMap<&str, HashMap<&str, Variant<'_>>> = HashMap::new();
        if let Some(password) = password {
            settings.insert(
                "802-11-wireless-security",
                HashMap::from([("psk", Variant::from(password.expose()))]),
            );
        }
        let (profile, active): (OwnedObjectPath, OwnedObjectPath) = dbus::call(
            conn,
            SERVICE,
            PATH,
            SERVICE,
            "AddAndActivateConnection",
            &(settings, &device, &ap),
        )
        .await?;
        (active, Some(profile))
    };

    let joined = wait_active(conn, active.as_str()).await;
    if !joined && let Some(profile) = created {
        delete(conn, profile.as_str()).await?;
    }
    Ok(joined)
}

/// Follow an active connection until it is up or has given up.
async fn wait_active(conn: &Connection, path: &str) -> bool {
    let Ok(mut changes) = Changes::watch(conn, SERVICE).await else {
        return false;
    };
    let outcome = tokio::time::timeout(CONNECT_TIMEOUT, async {
        loop {
            // A vanished object means the attempt was torn down.
            let Ok(props) = dbus::get_all(conn, SERVICE, path, ACTIVE).await else {
                return false;
            };
            match dbus::unsigned(&props, "State") {
                Some(ACTIVE_ACTIVATED) => return true,
                Some(ACTIVE_DEACTIVATED) | None => return false,
                _ => {}
            }
            if !changes.next().await {
                return false;
            }
        }
    })
    .await;
    outcome.unwrap_or(false)
}

async fn delete(conn: &Connection, profile: &str) -> zbus::Result<()> {
    conn.call_method(
        Some(SERVICE),
        profile,
        Some(SETTINGS_CONNECTION),
        "Delete",
        &(),
    )
    .await
    .map(drop)
}

/// Join a network typed in by hand: hidden, enterprise or both.
async fn join(
    conn: &Connection,
    snapshot: &Snapshot,
    ssid: &str,
    hidden: bool,
    security: &WifiSecurity,
) -> zbus::Result<bool> {
    let Some(device) = snapshot.wifi_device.as_deref() else {
        return Ok(false);
    };
    let device = ObjectPath::try_from(device)?;
    // A network that is not in sight has no access point to name.
    let ap = snapshot.access_points.get(ssid).map_or("/", String::as_str);
    let ap = ObjectPath::try_from(ap)?;
    for profile in snapshot.profiles.iter().filter(|p| p.ssid == ssid) {
        delete(conn, &profile.path).await?;
    }

    let mut settings: HashMap<&str, HashMap<&str, Variant<'_>>> = HashMap::new();
    let mut wireless = HashMap::from([("ssid", Variant::from(ssid.as_bytes().to_vec()))]);
    if hidden {
        wireless.insert("hidden", Variant::from(true));
    }
    settings.insert("802-11-wireless", wireless);
    match security {
        WifiSecurity::Open => {}
        WifiSecurity::Password(password) => {
            settings.insert(
                "802-11-wireless-security",
                HashMap::from([
                    ("key-mgmt", Variant::from("wpa-psk")),
                    ("psk", Variant::from(password.expose())),
                ]),
            );
        }
        WifiSecurity::Enterprise {
            identity,
            password,
            ttls,
        } => {
            let (eap, inner) = if *ttls {
                ("ttls", "pap")
            } else {
                ("peap", "mschapv2")
            };
            settings.insert(
                "802-11-wireless-security",
                HashMap::from([("key-mgmt", Variant::from("wpa-eap"))]),
            );
            settings.insert(
                "802-1x",
                HashMap::from([
                    ("eap", Variant::from(vec![eap.to_owned()])),
                    ("identity", Variant::from(identity.as_str())),
                    ("password", Variant::from(password.expose())),
                    ("phase2-auth", Variant::from(inner)),
                ]),
            );
        }
    }
    let (profile, active): (OwnedObjectPath, OwnedObjectPath) = dbus::call(
        conn,
        SERVICE,
        PATH,
        SERVICE,
        "AddAndActivateConnection",
        &(settings, &device, &ap),
    )
    .await?;
    let joined = wait_active(conn, active.as_str()).await;
    if !joined {
        delete(conn, profile.as_str()).await?;
    }
    Ok(joined)
}

async fn set_vpn(conn: &Connection, id: &str, on: bool) -> zbus::Result<()> {
    if on {
        let profile = ObjectPath::try_from(id)?;
        let any = ObjectPath::try_from("/")?;
        let _: OwnedObjectPath = dbus::call(
            conn,
            SERVICE,
            PATH,
            SERVICE,
            "ActivateConnection",
            &(&profile, &any, &any),
        )
        .await?;
        return Ok(());
    }
    let objects = dbus::managed_objects(conn, SERVICE, ROOT).await?;
    for (path, interfaces) in &objects {
        let held = interfaces
            .get(ACTIVE)
            .and_then(|a| dbus::object_path(a, "Connection"));
        if held.as_deref() == Some(id) {
            conn.call_method(
                Some(SERVICE),
                PATH,
                Some(SERVICE),
                "DeactivateConnection",
                &(path,),
            )
            .await?;
        }
    }
    Ok(())
}

async fn run_command(
    conn: &Connection,
    snapshot: &Snapshot,
    command: &Command,
) -> zbus::Result<()> {
    match command {
        Command::SetWifi(on) => set_wifi(conn, *on).await,
        Command::ScanWifi => {
            let Some(device) = snapshot.wifi_device.as_deref() else {
                return Ok(());
            };
            let options: HashMap<&str, Variant<'_>> = HashMap::new();
            conn.call_method(
                Some(SERVICE),
                device,
                Some(WIRELESS),
                "RequestScan",
                &(options,),
            )
            .await
            .map(drop)
        }
        Command::DisconnectWifi => {
            let Some(device) = snapshot.wifi_device.as_deref() else {
                return Ok(());
            };
            conn.call_method(Some(SERVICE), device, Some(DEVICE), "Disconnect", &())
                .await
                .map(drop)
        }
        Command::ForgetWifi { ssid } => {
            for profile in snapshot.profiles.iter().filter(|p| p.ssid == *ssid) {
                delete(conn, &profile.path).await?;
            }
            Ok(())
        }
        Command::SetVpn(id, on) => set_vpn(conn, id, *on).await,
        _ => Ok(()),
    }
}

/// Publishing state that outlives one snapshot.
struct Publisher {
    sink: Sink,
    last: Option<Network>,
    failed_ssid: Option<String>,
    /// `LastScan` at the moment a scan was requested.
    scan_from: Option<i64>,
}

impl Publisher {
    fn publish(&mut self, snapshot: &Snapshot) {
        if self
            .scan_from
            .is_some_and(|from| snapshot.last_scan != from)
        {
            self.scan_from = None;
        }
        let mut network = snapshot.network.clone();
        network.scanning = self.scan_from.is_some();
        network.failed_ssid.clone_from(&self.failed_ssid);
        if self.last.as_ref() != Some(&network) {
            self.last = Some(network.clone());
            self.sink.update(Update::Network(network));
        }
    }
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut changes = match Changes::watch(&conn, SERVICE).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch NetworkManager");
            return;
        }
    };
    let mut publisher = Publisher {
        sink: sink.clone(),
        last: None,
        failed_ssid: None,
        scan_from: None,
    };
    let (done_tx, mut done_rx) = mpsc::channel::<(String, bool)>(4);
    let mut snapshot = read(&conn).await;
    publisher.publish(&snapshot);

    loop {
        let scanning = publisher.scan_from.is_some();
        tokio::select! {
            alive = changes.next() => {
                if !alive {
                    return;
                }
                snapshot = read(&conn).await;
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                match command {
                    // A join can take seconds; keep serving while it runs.
                    Command::ConnectWifi { ssid, password } => {
                        publisher.failed_ssid = None;
                        let conn = conn.clone();
                        let done = done_tx.clone();
                        let at = snapshot_for_connect(&snapshot);
                        tokio::spawn(async move {
                            let joined = match connect(&conn, &at, &ssid, password.as_ref()).await {
                                Ok(joined) => joined,
                                Err(err) => {
                                    warn!(%err, "Wi-Fi join failed");
                                    false
                                }
                            };
                            let _ = done.send((ssid, joined)).await;
                        });
                    }
                    Command::JoinWifi { ssid, hidden, security } => {
                        publisher.failed_ssid = None;
                        let conn = conn.clone();
                        let done = done_tx.clone();
                        let at = snapshot_for_connect(&snapshot);
                        tokio::spawn(async move {
                            let joined = join(&conn, &at, &ssid, hidden, &security)
                                .await
                                .inspect_err(|err| warn!(%err, "Wi-Fi join failed"))
                                .unwrap_or(false);
                            let _ = done.send((ssid, joined)).await;
                        });
                    }
                    command => {
                        if command == Command::ScanWifi {
                            publisher.scan_from = Some(snapshot.last_scan);
                        }
                        if let Err(err) = run_command(&conn, &snapshot, &command).await {
                            warn!(%err, ?command, "NetworkManager command failed");
                            publisher.scan_from = None;
                            // Scans are also asked for on our own account.
                            if command != Command::ScanWifi {
                                sink.event(Event::Failed(Failure::Network));
                            }
                        }
                        snapshot = read(&conn).await;
                    }
                }
            }
            Some((ssid, joined)) = done_rx.recv() => {
                publisher.failed_ssid = (!joined).then_some(ssid);
                snapshot = read(&conn).await;
            }
            () = tokio::time::sleep(SCAN_TIMEOUT), if scanning => {
                publisher.scan_from = None;
            }
        }
        publisher.publish(&snapshot);
    }
}

/// The parts of a snapshot a spawned join needs.
fn snapshot_for_connect(snapshot: &Snapshot) -> Snapshot {
    Snapshot {
        network: Network::default(),
        wifi_device: snapshot.wifi_device.clone(),
        last_scan: snapshot.last_scan,
        access_points: snapshot.access_points.clone(),
        profiles: snapshot.profiles.clone(),
    }
}
