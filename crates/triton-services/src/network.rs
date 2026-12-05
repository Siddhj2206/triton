//! `NetworkManager`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;
use zbus::{ObjectPath, OwnedObjectPath, Variant};

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;

use crate::dbus::{self, Changes, Objects};
use crate::link::{self, SettingsMap};
use crate::model::Proxy;
use crate::model::{
    AccessPoint, Command, Link, LinkSettings, LinkState, Network, Secret, Update, Vpn, WifiDetails,
    WifiSecurity, WifiShare,
};
use crate::model::{Event, Failure};
use crate::proxy;
use crate::runtime::Sink;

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
/// `NM_CONNECTIVITY_PORTAL`.
const CONNECTIVITY_PORTAL: u32 = 2;
/// `NM_802_11_AP_SEC_KEY_MGMT_802_1X` and `_SAE`.
const KEY_MGMT_8021X: u32 = 0x200;
const KEY_MGMT_SAE: u32 = 0x400;

/// Longest a join may take before it counts as failed.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);
/// A scan that never reports back stops being shown after this.
const SCAN_TIMEOUT: Duration = Duration::from_secs(15);

/// A saved Wi-Fi profile.
#[derive(Debug, Clone)]
struct Profile {
    path: String,
    ssid: String,
    autoconnect: bool,
    /// A hotspot this machine offers, not a network to join.
    hotspot: bool,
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
    wired_device: Option<String>,
    /// Each link's saved connection and device, by its id.
    link_paths: HashMap<String, (String, Option<String>)>,
}

/// The saved connections that matter: Wi-Fi networks and VPNs.
#[derive(Debug, Default)]
struct Saved {
    wifi: Vec<Profile>,
    /// Path and name.
    vpns: Vec<(String, String)>,
    /// Wi-Fi and wired connections by path: UUID, name and settings.
    links: HashMap<String, (String, String, LinkSettings)>,
}

const WIFI_TYPE: &str = "802-11-wireless";
const WIRED_TYPE: &str = "802-3-ethernet";

fn paths(props: &dbus::Props, name: &str) -> Vec<String> {
    props
        .get(name)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<OwnedObjectPath>::try_from(v).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.as_str().to_owned())
        .collect()
}

type LinkPaths = HashMap<String, (String, Option<String>)>;

/// The Wi-Fi and wired connections that are up, with where they live.
fn links(
    objects: &Objects,
    saved: &HashMap<String, (String, String, LinkSettings)>,
) -> (Vec<Link>, LinkPaths) {
    let mut links = Vec::new();
    let mut at = HashMap::new();
    for interfaces in objects.values() {
        let Some(active) = interfaces.get(ACTIVE) else {
            continue;
        };
        let kind = dbus::string(active, "Type").unwrap_or_default();
        if dbus::unsigned(active, "State") != Some(ACTIVE_ACTIVATED)
            || !matches!(kind.as_str(), WIFI_TYPE | WIRED_TYPE)
        {
            continue;
        }
        let Some(profile) = dbus::object_path(active, "Connection") else {
            continue;
        };
        let Some((id, name, settings)) = saved.get(&profile) else {
            continue;
        };
        let addresses = [
            ("Ip4Config", link::IP4_CONFIG),
            ("Ip6Config", link::IP6_CONFIG),
        ]
        .iter()
        .filter_map(|(property, interface)| {
            let config = dbus::object_path(active, property)?;
            let props = objects
                .iter()
                .find(|(path, _)| path.as_str() == config)?
                .1
                .get(*interface)?;
            Some(link::addresses(props, "AddressData"))
        })
        .flatten()
        .collect();
        let device = paths(active, "Devices").into_iter().next();
        at.insert(id.clone(), (profile, device));
        links.push(Link {
            id: id.clone(),
            name: name.clone(),
            wired: kind == WIRED_TYPE,
            addresses,
            settings: settings.clone(),
        });
    }
    // Wired first, as it is the one in use when both are.
    links.sort_by(|a, b| b.wired.cmp(&a.wired).then_with(|| a.name.cmp(&b.name)));
    (links, at)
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

fn parse(manager: &dbus::Props, objects: &Objects, found: &Saved) -> Snapshot {
    let profiles = found.wifi.clone();
    let mut snapshot = Snapshot {
        network: Network {
            available: true,
            wifi_enabled: dbus::boolean(manager, "WirelessEnabled"),
            ..Network::default()
        },
        ..Snapshot::default()
    };
    snapshot.network.vpns = vpns(objects, &found.vpns);
    (snapshot.network.links, snapshot.link_paths) = links(objects, &found.links);
    let saved: HashSet<&str> = profiles
        .iter()
        .filter(|p| !p.hotspot)
        .map(|p| p.ssid.as_str())
        .collect();
    snapshot.network.portal = dbus::unsigned(manager, "Connectivity") == Some(CONNECTIVITY_PORTAL);
    snapshot.network.portal_uri =
        dbus::string(manager, "ConnectivityCheckUri").filter(|uri| !uri.is_empty());

    let mut active_ap = None;
    let mut bitrate = 0;
    let mut device_state = 0;
    for (path, interfaces) in objects {
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
        let state = dbus::unsigned(device, "State").unwrap_or(0);
        match dbus::unsigned(device, "DeviceType") {
            Some(DEVICE_ETHERNET) => {
                snapshot.network.wired_present = true;
                snapshot.wired_device = Some(path.as_str().to_owned());
                snapshot.network.wired_connected |= state == STATE_ACTIVATED;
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
                    bitrate = dbus::unsigned(wireless, "Bitrate").unwrap_or(0);
                }
                // Sharing: the connection in force is a hotspot profile.
                let profile = dbus::object_path(device, "ActiveConnection")
                    .and_then(|active| objects.iter().find(|(p, _)| p.as_str() == active))
                    .and_then(|(_, ifaces)| ifaces.get(ACTIVE))
                    .and_then(|active| dbus::object_path(active, "Connection"));
                snapshot.network.hotspot = profiles
                    .iter()
                    .find(|p| p.hotspot && Some(&p.path) == profile.as_ref())
                    .map(|p| p.ssid.clone());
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
        if active && device_state == STATE_ACTIVATED {
            snapshot.network.wifi_details = Some(WifiDetails {
                frequency_mhz: dbus::unsigned(props, "Frequency").unwrap_or(0),
                bitrate_mbps: bitrate / 1000,
                security: security_label(props).to_owned(),
            });
        }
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
                    autoconnect: profiles
                        .iter()
                        .any(|p| p.ssid == ssid && !p.hotspot && p.autoconnect),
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

/// How an access point is secured, as people know it.
fn security_label(props: &dbus::Props) -> &'static str {
    let rsn = dbus::unsigned(props, "RsnFlags").unwrap_or(0);
    let wpa = dbus::unsigned(props, "WpaFlags").unwrap_or(0);
    if (rsn | wpa) & KEY_MGMT_8021X != 0 {
        "802.1X"
    } else if rsn & KEY_MGMT_SAE != 0 {
        "WPA3"
    } else if rsn != 0 {
        "WPA2"
    } else if wpa != 0 {
        "WPA"
    } else if is_secure(props) {
        "WEP"
    } else {
        "Open"
    }
}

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
        if matches!(text("type").as_deref(), Some(WIFI_TYPE | WIRED_TYPE)) {
            let id = text("uuid").unwrap_or_default();
            let name = text("id").unwrap_or_default();
            saved
                .links
                .insert(path.clone(), (id, name, link::read(&settings)));
        }
        if let Some(ssid) = profile_ssid(&settings) {
            let held = |setting: &str, key: &str| settings.get(setting)?.get(key);
            let autoconnect = held("connection", "autoconnect")
                .and_then(|v| v.downcast_ref::<bool>().ok())
                .unwrap_or(true);
            let hotspot = held("802-11-wireless", "mode")
                .and_then(|v| v.downcast_ref::<&str>().ok())
                == Some("ap");
            saved.wifi.push(Profile {
                path,
                ssid,
                autoconnect,
                hotspot,
            });
        } else if matches!(text("type").as_deref(), Some("vpn" | "wireguard")) {
            let name = text("id").unwrap_or_else(|| "VPN".to_owned());
            saved.vpns.push((path, name));
        }
    }
    saved
}

/// Reads `NetworkManager`, keeping the saved profiles (one call each) until
/// a signal says they changed.
#[derive(Debug, Default)]
struct Reader {
    saved: Option<Saved>,
}

impl Reader {
    /// Whether `signal` can mean a saved profile changed: one came, went or
    /// was edited, or `NetworkManager` itself came or went.
    fn touches_profiles(signal: &zbus::Message) -> bool {
        dbus::owner_changed(signal).is_some_and(|(name, _)| name == SERVICE)
            || signal
                .header()
                .path()
                .is_some_and(|p| p.as_str().starts_with(SETTINGS_PATH))
    }

    fn forget_profiles(&mut self) {
        self.saved = None;
    }

    async fn read(&mut self, conn: &Connection) -> Snapshot {
        let manager = match dbus::get_all(conn, SERVICE, PATH, SERVICE).await {
            Ok(props) => props,
            Err(err) => {
                debug!(%err, "NetworkManager unavailable");
                self.saved = None;
                return Snapshot::default();
            }
        };
        let objects = dbus::managed_objects(conn, SERVICE, ROOT)
            .await
            .unwrap_or_default();
        let saved = match &self.saved {
            Some(saved) => saved,
            None => self.saved.insert(profiles(conn).await),
        };
        parse(&manager, &objects, saved)
    }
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

/// A saved network's name and key, for a QR code.
async fn share(conn: &Connection, profile: &Profile) -> zbus::Result<WifiShare> {
    let settings: SettingsMap = dbus::call(
        conn,
        SERVICE,
        &profile.path,
        SETTINGS_CONNECTION,
        "GetSettings",
        &(),
    )
    .await?;
    let key_mgmt = settings
        .get("802-11-wireless-security")
        .and_then(|s| s.get("key-mgmt"))
        .and_then(|v| v.downcast_ref::<&str>().ok().map(str::to_owned));
    let kind = match key_mgmt.as_deref() {
        None | Some("none") => "nopass",
        Some("sae") => "SAE",
        Some(_) => "WPA",
    };
    let password = if kind == "nopass" {
        None
    } else {
        let secrets: SettingsMap = dbus::call(
            conn,
            SERVICE,
            &profile.path,
            SETTINGS_CONNECTION,
            "GetSecrets",
            &("802-11-wireless-security",),
        )
        .await?;
        secrets
            .get("802-11-wireless-security")
            .and_then(|s| s.get("psk"))
            .and_then(|v| v.downcast_ref::<&str>().ok().map(Secret::new))
    };
    Ok(WifiShare {
        ssid: profile.ssid.clone(),
        kind: kind.to_owned(),
        password,
    })
}

/// Eight letters and digits from the kernel's randomness, as GNOME's
/// hotspot key is.
fn hotspot_key() -> Result<String, getrandom::Error> {
    // 32 signs: each byte picks one evenly.
    const CHARS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0_u8; 8];
    getrandom::fill(&mut bytes)?;
    Ok(bytes
        .iter()
        .map(|b| char::from(CHARS[usize::from(*b) % CHARS.len()]))
        .collect())
}

/// What the machine is called, as GNOME names its hotspot.
async fn device_name(conn: &Connection) -> String {
    const HOSTNAME: &str = "org.freedesktop.hostname1";
    let props = dbus::get_all(conn, HOSTNAME, "/org/freedesktop/hostname1", HOSTNAME)
        .await
        .unwrap_or_default();
    let text = |name| dbus::string(&props, name).filter(|s| !s.trim().is_empty());
    text("PrettyHostname")
        .or_else(|| text("StaticHostname"))
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|h| h.trim().to_owned())
                .filter(|h| !h.is_empty())
        })
        .unwrap_or_else(|| "Triton".to_owned())
}

/// Share the connection on Wi-Fi, reusing the hotspot made before, named
/// after the machine (GNOME's `cc-wifi-hotspot-dialog.c`).
async fn start_hotspot(conn: &Connection, snapshot: &Snapshot) -> zbus::Result<()> {
    let Some(device) = snapshot.wifi_device.as_deref() else {
        return Ok(());
    };
    let device = ObjectPath::try_from(device)?;
    let any = ObjectPath::try_from("/")?;
    if let Some(profile) = snapshot.profiles.iter().find(|p| p.hotspot) {
        let profile = ObjectPath::try_from(profile.path.as_str())?;
        return conn
            .call_method(
                Some(SERVICE),
                PATH,
                Some(SERVICE),
                "ActivateConnection",
                &(&profile, &device, &any),
            )
            .await
            .map(drop);
    }
    let key = hotspot_key().map_err(|err| zbus::Error::Failure(format!("no randomness: {err}")))?;
    let name = device_name(conn).await;
    let settings: HashMap<&str, HashMap<&str, Variant<'_>>> = HashMap::from([
        (
            "connection",
            HashMap::from([
                ("id", Variant::from("Hotspot")),
                ("type", Variant::from(WIFI_TYPE)),
                ("autoconnect", Variant::from(false)),
            ]),
        ),
        (
            "802-11-wireless",
            HashMap::from([
                ("ssid", Variant::from(name.as_bytes().to_vec())),
                ("mode", Variant::from("ap")),
                ("band", Variant::from("bg")),
            ]),
        ),
        (
            "802-11-wireless-security",
            HashMap::from([
                ("key-mgmt", Variant::from("wpa-psk")),
                ("psk", Variant::from(key.as_str())),
                ("proto", Variant::from(vec!["rsn".to_owned()])),
                ("pairwise", Variant::from(vec!["ccmp".to_owned()])),
                ("group", Variant::from(vec!["ccmp".to_owned()])),
            ]),
        ),
        ("ipv4", HashMap::from([("method", Variant::from("shared"))])),
        ("ipv6", HashMap::from([("method", Variant::from("ignore"))])),
    ]);
    conn.call_method(
        Some(SERVICE),
        PATH,
        Some(SERVICE),
        "AddAndActivateConnection",
        &(settings, &device, &any),
    )
    .await
    .map(drop)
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

async fn set_wired(conn: &Connection, snapshot: &Snapshot, on: bool) -> zbus::Result<()> {
    let Some(device) = snapshot.wired_device.as_deref() else {
        return Ok(());
    };
    if !on {
        return conn
            .call_method(Some(SERVICE), device, Some(DEVICE), "Disconnect", &())
            .await
            .map(drop);
    }
    // No connection named: NetworkManager picks the best for the port.
    let device = ObjectPath::try_from(device)?;
    let any = ObjectPath::try_from("/")?;
    let _: OwnedObjectPath = dbus::call(
        conn,
        SERVICE,
        PATH,
        SERVICE,
        "ActivateConnection",
        &(&any, &device, &any),
    )
    .await?;
    Ok(())
}

/// Add the connection a file describes, by the plugin that reads its kind.
async fn import_vpn(path: &std::path::Path) -> std::io::Result<()> {
    let head = std::fs::read_to_string(path)?;
    let kind = if head.contains("[Interface]") {
        "wireguard"
    } else {
        "openvpn"
    };
    let output = tokio::process::Command::new("nmcli")
        .args(["connection", "import", "type", kind, "file"])
        .arg(path)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .await?;
    if output.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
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
        Command::SetAutoconnect { ssid, on } => {
            for profile in snapshot.profiles.iter().filter(|p| p.ssid == *ssid) {
                link::edit(conn, &profile.path, |s| link::set_autoconnect(s, *on)).await?;
            }
            Ok(())
        }
        Command::SetHotspot(true) => start_hotspot(conn, snapshot).await,
        Command::SetHotspot(false) => {
            let Some(device) = snapshot.wifi_device.as_deref() else {
                return Ok(());
            };
            conn.call_method(Some(SERVICE), device, Some(DEVICE), "Disconnect", &())
                .await
                .map(drop)
        }
        Command::SetVpn(id, on) => set_vpn(conn, id, *on).await,
        Command::SetLink(id, settings) => {
            let Some((profile, device)) = snapshot.link_paths.get(id) else {
                return Ok(());
            };
            link::apply(conn, profile, device.as_deref(), settings).await
        }
        Command::SetWired(on) => set_wired(conn, snapshot, *on).await,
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
    /// When to stop showing a scan that never reports back.
    scan_until: Option<tokio::time::Instant>,
    /// Kept in GNOME's settings, not by `NetworkManager`.
    proxy: Proxy,
}

impl Publisher {
    fn stop_scan(&mut self) {
        self.scan_from = None;
        self.scan_until = None;
    }

    fn publish(&mut self, snapshot: &Snapshot) {
        if self
            .scan_from
            .is_some_and(|from| snapshot.last_scan != from)
        {
            self.stop_scan();
        }
        let mut network = snapshot.network.clone();
        network.scanning = self.scan_from.is_some();
        network.failed_ssid.clone_from(&self.failed_ssid);
        network.proxy.clone_from(&self.proxy);
        if self.last.as_ref() != Some(&network) {
            self.last = Some(network.clone());
            self.sink.update(Update::Network(Box::new(network)));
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
        scan_until: None,
        proxy: proxy::read()
            .await
            .inspect_err(|err| debug!(%err, "cannot read the proxy"))
            .unwrap_or_default(),
    };
    let (done_tx, mut done_rx) = mpsc::channel::<(String, bool)>(4);
    let mut reader = Reader::default();
    let mut snapshot = reader.read(&conn).await;
    publisher.publish(&snapshot);

    loop {
        let scan_until = publisher.scan_until;
        tokio::select! {
            alive = changes.next_with(|signal| {
                if Reader::touches_profiles(signal) {
                    reader.forget_profiles();
                }
            }) => {
                if !alive {
                    return;
                }
                snapshot = reader.read(&conn).await;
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
                    Command::SetProxy(proxy) => {
                        match proxy::write(&proxy).await {
                            Ok(()) => publisher.proxy = proxy,
                            Err(err) => {
                                warn!(%err, "cannot set the proxy");
                                sink.event(Event::Failed(Failure::Proxy));
                            }
                        }
                        if let Ok(held) = proxy::read().await {
                            publisher.proxy = held;
                        }
                    }
                    Command::ReadProxy => match proxy::read().await {
                        Ok(held) => publisher.proxy = held,
                        Err(err) => debug!(%err, "cannot read the proxy"),
                    },
                    Command::ShareWifi(ssid) => {
                        let profile = ssid.and_then(|ssid| {
                            snapshot.profiles.iter().find(|p| p.ssid == ssid).cloned()
                        });
                        let shared = match profile {
                            Some(profile) => share(&conn, &profile)
                                .await
                                .inspect_err(|err| warn!(%err, "cannot read the Wi-Fi key"))
                                .ok(),
                            None => None,
                        };
                        sink.update(Update::WifiShare(shared));
                    }
                    Command::ImportVpn(path) => {
                        if let Err(err) = import_vpn(&path).await {
                            warn!(%err, path = %path.display(), "cannot import the VPN");
                            sink.event(Event::Failed(Failure::VpnImport));
                        }
                        snapshot = reader.read(&conn).await;
                    }
                    command => {
                        if command == Command::ScanWifi {
                            publisher.scan_from = Some(snapshot.last_scan);
                            publisher.scan_until =
                                Some(tokio::time::Instant::now() + SCAN_TIMEOUT);
                        }
                        if let Err(err) = run_command(&conn, &snapshot, &command).await {
                            warn!(%err, ?command, "NetworkManager command failed");
                            publisher.stop_scan();
                            // Scans are also asked for on our own account.
                            if command != Command::ScanWifi {
                                sink.event(Event::Failed(Failure::Network));
                            }
                        }
                        snapshot = reader.read(&conn).await;
                    }
                }
            }
            Some((ssid, joined)) = done_rx.recv() => {
                publisher.failed_ssid = (!joined).then_some(ssid);
                snapshot = reader.read(&conn).await;
            }
            () = until(scan_until) => publisher.stop_scan(),
        }
        publisher.publish(&snapshot);
    }
}

/// Never, without a deadline.
async fn until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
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
        wired_device: None,
        link_paths: HashMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hotspot_key_is_eight_unambiguous_signs() {
        let key = hotspot_key().expect("randomness");
        assert_eq!(key.len(), 8);
        assert!(
            key.chars()
                .all(|c| c.is_ascii_alphanumeric() && !"lo01".contains(c))
        );
        assert_ne!(key, hotspot_key().expect("randomness"));
    }
}
