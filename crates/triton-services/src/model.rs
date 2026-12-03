//! Plain state the shell renders and the commands it issues.
//!
//! Every type here is plain data: no D-Bus, Wayland or runtime types leak out,
//! so the fake and real backends are interchangeable.

use std::fmt;
use std::sync::Arc;

use crate::history::ClipEntry;
use crate::idle::Idle;
use crate::sysmon::{DriveHealth, Process, ProcessDetail, Signal, Stats};

/// A string that must never reach a log (Wi-Fi keys, passwords).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The raw value, for handing to the service that needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Where a network or device is in its connection lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkState {
    #[default]
    Idle,
    Connecting,
    Connected,
}

/// One Wi-Fi network, merged across all access points sharing its SSID.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccessPoint {
    pub ssid: String,
    /// Signal strength, `0..=100`.
    pub strength: u8,
    pub secure: bool,
    /// A saved connection profile exists, so no password prompt is needed.
    pub saved: bool,
    /// Joined with a name and password of one's own (802.1X).
    pub enterprise: bool,
    pub state: LinkState,
    /// Saved, and joined by itself when in range.
    pub autoconnect: bool,
}

/// The Wi-Fi network in use, at length.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WifiDetails {
    pub frequency_mhz: u32,
    /// The rate the link runs at now.
    pub bitrate_mbps: u32,
    /// `WPA3`, `WPA2`, `WPA`, `802.1X` or `Open`.
    pub security: String,
}

/// A Wi-Fi network's name and key, to share as a QR code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiShare {
    pub ssid: String,
    /// `WPA`, `SAE` or `nopass`, as the QR code's `T:` field.
    pub kind: String,
    pub password: Option<Secret>,
}

impl WifiShare {
    /// The `WIFI:` text phones read from a QR code.
    pub fn qr_text(&self) -> String {
        let escape = |text: &str| {
            text.chars().fold(String::new(), |mut out, c| {
                if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                    out.push('\\');
                }
                out.push(c);
                out
            })
        };
        let password = self
            .password
            .as_ref()
            .map_or_else(String::new, |p| format!("P:{};", escape(p.expose())));
        format!("WIFI:T:{};S:{};{password};", self.kind, escape(&self.ssid))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Network {
    /// A network service is answering.
    pub available: bool,
    pub wifi_present: bool,
    pub wifi_enabled: bool,
    pub scanning: bool,
    pub wired_connected: bool,
    /// Connected network first, then saved, then by strength.
    pub access_points: Vec<AccessPoint>,
    /// SSID whose last connection attempt failed (usually a wrong password).
    pub failed_ssid: Option<String>,
    /// The saved VPNs, by name.
    pub vpns: Vec<Vpn>,
    /// An Ethernet port is there, plugged in or not.
    pub wired_present: bool,
    /// The Wi-Fi and wired connections in use, and how each is set up.
    pub links: Vec<Link>,
    pub proxy: Proxy,
    /// A login page stands between here and the internet.
    pub portal: bool,
    /// Where to open to log in: `NetworkManager`'s connectivity check.
    pub portal_uri: Option<String>,
    /// The name of the hotspot this machine is sharing its connection on.
    pub hotspot: Option<String>,
    pub wifi_details: Option<WifiDetails>,
}

/// A Wi-Fi or wired connection in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Its UUID, which names it in commands.
    pub id: String,
    pub name: String,
    pub wired: bool,
    /// The addresses it has now, as `address/prefix`.
    pub addresses: Vec<String>,
    pub settings: LinkSettings,
}

/// What can be changed about a connection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinkSettings {
    pub metered: Metered,
    pub ipv4: IpConfig,
    pub ipv6: IpConfig,
}

impl LinkSettings {
    /// What is wrong with it, if it cannot be saved as it is.
    pub fn problem(&self) -> Option<IpProblem> {
        self.ipv4
            .problem(Family::V4)
            .or_else(|| self.ipv6.problem(Family::V6))
    }
}

/// Whether the connection has a data limit, so updates and the like wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Metered {
    /// As `NetworkManager` guesses it.
    #[default]
    Auto,
    Yes,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

/// How one IP version is set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpConfig {
    pub method: IpMethod,
    /// The address when set by hand, as `address/prefix`.
    pub address: String,
    pub gateway: String,
    /// Name servers of one's own.
    pub dns: Vec<String>,
    /// Also use the name servers the network gives.
    pub auto_dns: bool,
}

impl Default for IpConfig {
    fn default() -> Self {
        Self {
            method: IpMethod::Auto,
            address: String::new(),
            gateway: String::new(),
            dns: Vec::new(),
            auto_dns: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IpMethod {
    #[default]
    Auto,
    Manual,
    Disabled,
}

fn is_ip(text: &str, family: Family) -> bool {
    match family {
        Family::V4 => text.parse::<std::net::Ipv4Addr>().is_ok(),
        Family::V6 => text.parse::<std::net::Ipv6Addr>().is_ok(),
    }
}

/// Why an address setting cannot be saved; the shell words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpProblem {
    /// The address, with its prefix length.
    Address(Family),
    Gateway(Family),
    NameServer(Family),
}

impl IpConfig {
    /// What is wrong with it, if anything.
    pub fn problem(&self, family: Family) -> Option<IpProblem> {
        let bits = match family {
            Family::V4 => 32,
            Family::V6 => 128,
        };
        if self.method == IpMethod::Manual {
            let (address, prefix) = self.address.split_once('/').unwrap_or((&self.address, ""));
            let prefix_ok = prefix
                .trim()
                .parse::<u8>()
                .is_ok_and(|p| (1..=bits).contains(&p));
            if !is_ip(address.trim(), family) || !prefix_ok {
                return Some(IpProblem::Address(family));
            }
            let gateway = self.gateway.trim();
            if !gateway.is_empty() && !is_ip(gateway, family) {
                return Some(IpProblem::Gateway(family));
            }
        }
        if self.method != IpMethod::Disabled && self.dns.iter().any(|d| !is_ip(d, family)) {
            return Some(IpProblem::NameServer(family));
        }
        None
    }
}

/// How applications reach the web, as GNOME keeps it
/// (`org.gnome.system.proxy`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Proxy {
    pub mode: ProxyMode,
    /// The configuration script, in automatic mode.
    pub url: String,
    /// Each by hand, as `host:port`; empty for none.
    pub http: String,
    pub https: String,
    pub ftp: String,
    pub socks: String,
    /// Hosts reached without it.
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProxyMode {
    #[default]
    None,
    Manual,
    Auto,
}

/// A saved VPN, or `WireGuard`, connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vpn {
    /// Names it in commands.
    pub id: String,
    pub name: String,
    pub state: LinkState,
}

/// An external monitor whose brightness can be set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    /// Its I2C bus, which names it in commands.
    pub bus: u8,
    pub name: String,
    pub percent: u8,
}

/// How to get into a network typed in by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiSecurity {
    Open,
    Password(Secret),
    /// 802.1X with a name and password, by PEAP or TTLS.
    Enterprise {
        identity: String,
        password: Secret,
        ttls: bool,
    },
}

impl Network {
    /// The Wi-Fi network currently connected or connecting.
    pub fn active_wifi(&self) -> Option<&AccessPoint> {
        self.access_points
            .iter()
            .find(|ap| ap.state != LinkState::Idle)
    }

    /// `true` when any link carries traffic.
    pub fn online(&self) -> bool {
        self.wired_connected
            || self
                .access_points
                .iter()
                .any(|ap| ap.state == LinkState::Connected)
    }

    /// Order networks the way they are listed.
    pub fn sort(&mut self) {
        self.access_points.sort_by(|a, b| {
            (b.state != LinkState::Idle)
                .cmp(&(a.state != LinkState::Idle))
                .then(b.saved.cmp(&a.saved))
                .then(b.strength.cmp(&a.strength))
                .then_with(|| a.ssid.cmp(&b.ssid))
        });
    }
}

/// What a Bluetooth device is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceKind {
    Audio,
    Phone,
    Computer,
    Keyboard,
    Mouse,
    Gamepad,
    #[default]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BluetoothDevice {
    /// Opaque identifier passed back in commands.
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub paired: bool,
    /// Lets it connect by itself, without asking.
    pub trusted: bool,
    pub state: LinkState,
    pub battery: Option<u8>,
    /// `AA:BB:CC:DD:EE:FF`, which its sound card is known by.
    pub address: Option<String>,
    /// The last attempt to pair or connect failed.
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bluetooth {
    /// An adapter exists.
    pub present: bool,
    pub powered: bool,
    pub discovering: bool,
    /// Connected first, then paired, then by name.
    pub devices: Vec<BluetoothDevice>,
}

impl Bluetooth {
    pub fn connected(&self) -> impl Iterator<Item = &BluetoothDevice> {
        self.devices
            .iter()
            .filter(|d| d.state == LinkState::Connected)
    }

    pub fn sort(&mut self) {
        self.devices.sort_by(|a, b| {
            (b.state != LinkState::Idle)
                .cmp(&(a.state != LinkState::Idle))
                .then(b.paired.cmp(&a.paired))
                .then_with(|| a.name.cmp(&b.name))
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioDevice {
    /// Opaque identifier passed back in commands.
    pub id: String,
    pub label: String,
    pub is_default: bool,
    /// The sound card it belongs to, by name.
    pub card: Option<String>,
    /// Its connectors that can be used now (speakers, headphones, HDMI).
    pub ports: Vec<AudioPort>,
    /// The connector in use, by name.
    pub port: Option<String>,
}

/// One connector of an output or input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPort {
    pub name: String,
    pub label: String,
}

/// A sound card and the ways it can be used (its profiles: for a Bluetooth
/// headset, the codec for music or the headset mode for calls).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioCard {
    pub name: String,
    pub label: String,
    /// The Bluetooth device's address, for a Bluetooth card.
    pub bluetooth: Option<String>,
    /// Those that can be used now, "off" left out.
    pub profiles: Vec<CardProfile>,
    /// The profile in use, by name.
    pub active: String,
    /// A jack that cannot tell what is plugged into it.
    pub jack: Option<ComboJack>,
}

/// Which way up the machine is held, as `iio-sensor-proxy` names it: the
/// edge of the screen that is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Normal,
    BottomUp,
    LeftUp,
    RightUp,
}

/// A jack shared by headphones and a microphone that cannot tell which is
/// plugged in, so the user is asked (gvc's audio device selection).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComboJack {
    /// Something is in it.
    pub plugged: bool,
    /// It takes a headset's microphone.
    pub headset: bool,
    /// It takes a microphone alone.
    pub mic: bool,
}

/// What was plugged into a combo jack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JackUse {
    Headphones,
    Headset,
    Microphone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardProfile {
    pub name: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Audio {
    pub available: bool,
    /// Default output volume in percent; may exceed 100 when boosted.
    pub volume: u8,
    pub muted: bool,
    pub mic_volume: u8,
    pub mic_muted: bool,
    /// The first application capturing from a microphone, by name.
    pub mic_app: Option<String>,
    pub outputs: Vec<AudioDevice>,
    pub inputs: Vec<AudioDevice>,
    /// What is playing, application by application.
    pub streams: Vec<AudioStream>,
    /// The default output's balance, from -100 (left only) to 100 (right only).
    pub balance: i8,
    /// The default output's speakers, by `PulseAudio` position name, such as
    /// `front-left`.
    pub channels: Vec<String>,
    /// How loud alert and event sounds play, in percent.
    pub alert_volume: u8,
    pub cards: Vec<AudioCard>,
}

impl Audio {
    pub fn default_output(&self) -> Option<&AudioDevice> {
        self.outputs.iter().find(|d| d.is_default)
    }

    /// Take in what `command` asks of the sound server, as it will answer.
    pub(crate) fn take(&mut self, command: &Command) {
        match command {
            Command::SetVolume(percent) => {
                self.volume = (*percent).min(150);
                self.muted = false;
            }
            Command::SetMuted(muted) => self.muted = *muted,
            Command::SetMicVolume(percent) => {
                self.mic_volume = (*percent).min(150);
                self.mic_muted = false;
            }
            Command::SetMicMuted(muted) => self.mic_muted = *muted,
            Command::SetBalance(balance) => self.balance = (*balance).clamp(-100, 100),
            Command::SetAlertVolume(percent) => self.alert_volume = (*percent).min(100),
            Command::SetOutput(id) => {
                for device in &mut self.outputs {
                    device.is_default = device.id == *id;
                }
            }
            Command::SetInput(id) => {
                for device in &mut self.inputs {
                    device.is_default = device.id == *id;
                }
            }
            Command::SetStreamVolume(index, volume) => {
                if let Some(s) = self.streams.iter_mut().find(|s| s.index == *index) {
                    s.volume = *volume;
                }
            }
            Command::SetStreamMuted(index, muted) => {
                if let Some(s) = self.streams.iter_mut().find(|s| s.index == *index) {
                    s.muted = *muted;
                }
            }
            Command::SetCardProfile { card, profile } => {
                for c in self.cards.iter_mut().filter(|c| c.name == *card) {
                    c.active.clone_from(profile);
                }
            }
            Command::SetPort {
                input,
                device,
                port,
            } => {
                let devices = if *input {
                    &mut self.inputs
                } else {
                    &mut self.outputs
                };
                for d in devices.iter_mut().filter(|d| d.id == *device) {
                    d.port = Some(port.clone());
                }
            }
            _ => {}
        }
    }

    /// The card a device belongs to.
    pub fn card_of(&self, device: &AudioDevice) -> Option<&AudioCard> {
        let name = device.card.as_ref()?;
        self.cards.iter().find(|c| &c.name == name)
    }

    /// The sound card of a Bluetooth device, by its address.
    pub fn bluetooth_card(&self, address: &str) -> Option<&AudioCard> {
        self.cards.iter().find(|c| {
            c.bluetooth
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(address))
        })
    }
}

/// One application's sound.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioStream {
    pub index: u32,
    pub app: String,
    pub volume: u8,
    pub muted: bool,
}

/// The signed-in user.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Account {
    pub user: String,
    pub name: String,
    pub icon: Option<std::path::PathBuf>,
    /// Enrolled fingers, by fprintd's names; `None` without a reader.
    pub fingerprints: Option<Vec<String>>,
    /// Signed in at boot without the greeter; `None` without greetd.
    pub auto_login: Option<bool>,
}

/// Where enrolling a finger has got to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Enroll {
    pub finger: String,
    pub passed: u32,
    pub stages: u32,
    /// The reader's last word, such as `enroll-swipe-too-short`.
    pub status: String,
    pub done: bool,
}

/// What a printer is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrinterState {
    #[default]
    Idle,
    Printing,
    /// Paused, or stopped by an error.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrintJob {
    pub id: u32,
    pub owner: String,
    /// Bytes.
    pub size: u64,
}

/// A CUPS queue.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Printer {
    pub name: String,
    /// What it calls itself; may be empty.
    pub description: String,
    pub location: String,
    pub state: PrinterState,
    /// Why it stopped.
    pub reason: Option<String>,
    pub default: bool,
    pub accepting: bool,
    pub jobs: Vec<PrintJob>,
}

/// A printer on the network that can be added without a driver.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FoundPrinter {
    pub uri: String,
    pub info: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Printers {
    pub list: Vec<Printer>,
    /// What the last search found, while the page is up.
    pub found: Option<Vec<FoundPrinter>>,
    pub searching: bool,
}

/// The machine, as `hostnamed` describes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Host {
    /// The name people see: the pretty one, else the host name.
    pub name: String,
    /// The network's name for it.
    pub hostname: String,
    /// Vendor and model.
    pub model: Option<String>,
    pub firmware: Option<String>,
    /// Kernel name and release.
    pub kernel: Option<String>,
    pub system: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimeState {
    pub zone: String,
    /// Set from the network.
    pub ntp: bool,
    pub can_ntp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    /// Time to empty, or to full while charging.
    pub seconds_left: Option<u64>,
}

/// The keyboard's lock keys, `None` where no keyboard has the light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Locks {
    pub caps: Option<bool>,
    pub num: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PowerProfile {
    PowerSaver,
    Balanced,
    Performance,
}

impl PowerProfile {
    /// The `power-profiles-daemon` name.
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn from_wire(name: &str) -> Option<Self> {
        match name {
            "power-saver" => Some(Self::PowerSaver),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PowerSaver => "Power saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardLight {
    pub level: u8,
    /// Never 0.
    pub max: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Power {
    pub battery: Option<Battery>,
    pub profiles: Vec<PowerProfile>,
    pub active_profile: Option<PowerProfile>,
    /// `None` without a backlit keyboard.
    pub keyboard_light: Option<KeyboardLight>,
    /// Charging stops at this percent; `None` where it cannot be set.
    pub charge_limit: Option<u8>,
    /// Power saver is held for a low battery; letting go of it brings the
    /// mode before back.
    pub saver_held: bool,
    /// What `UPower` does at a critical battery: `HybridSleep`, `Hibernate`
    /// or `PowerOff`.
    pub critical_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPlayer {
    /// Opaque identifier passed back in commands.
    pub id: String,
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Local path of the cover art, if the player published one.
    pub art_path: Option<String>,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub can_seek: bool,
    pub position_us: u64,
    pub length_us: u64,
    /// `None` when the player has no such mode.
    pub shuffle: Option<bool>,
    pub repeat: Option<Repeat>,
    /// The player's own volume in percent.
    pub volume: Option<u8>,
}

/// What happens at the end of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    /// The whole list again.
    All,
    One,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// How long the sender wants a notification to stay up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotificationTimeout {
    /// The shell's own timing.
    #[default]
    Default,
    /// Until the user deals with it.
    Never,
    Millis(u32),
}

#[derive(Clone, PartialEq, Eq)]
pub enum NotificationImage {
    /// A file path or themed icon name.
    Named(String),
    /// Straight-alpha RGBA8 sent inline.
    Pixels {
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
    },
}

impl fmt::Debug for NotificationImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(name) => write!(f, "Named({name:?})"),
            Self::Pixels { width, height, .. } => write!(f, "Pixels({width}x{height})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Notification {
    pub id: u32,
    pub app_name: String,
    /// A file path or themed icon name for the sending app.
    pub app_icon: Option<String>,
    /// Desktop file id of the sender, without `.desktop`.
    pub desktop_entry: Option<String>,
    pub summary: String,
    pub body: String,
    /// `(key, label)` buttons, excluding the default and reply actions.
    pub actions: Vec<(String, String)>,
    /// Activating the notification itself does something.
    pub default_action: bool,
    /// Set when the sender accepts a typed reply.
    pub reply_placeholder: Option<String>,
    pub urgency: Urgency,
    pub timeout: NotificationTimeout,
    pub image: Option<NotificationImage>,
    pub progress: Option<u8>,
    /// Do not keep in history.
    pub transient: bool,
    /// Stay after an action is invoked.
    pub resident: bool,
    pub category: Option<String>,
}

/// Why a notification went away, as the specification numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Expired,
    Dismissed,
    Closed,
}

impl CloseReason {
    pub(crate) const fn code(self) -> u32 {
        match self {
            Self::Expired => 1,
            Self::Dismissed => 2,
            Self::Closed => 3,
        }
    }
}

/// What the session lets the user do; unavailable entries are not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionCaps {
    pub lock: bool,
    pub suspend: bool,
    pub log_out: bool,
    pub restart: bool,
    pub power_off: bool,
}

/// Something holding off shutdown, as it told logind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inhibitor {
    pub who: String,
    pub why: String,
}

/// Where one restart goes instead of the usual system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestartInto {
    /// The firmware's setup screen (logind `SetRebootToFirmwareSetup`).
    Firmware,
    /// A boot loader entry logind knows (`BootLoaderEntries`, systemd-boot).
    Loader(String),
    /// An EFI `Boot####` entry, booted once through `BootNext`.
    Efi(String),
}

/// A place the next restart can go, as offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartTarget {
    pub label: String,
    pub into: RestartInto,
}

/// What a background app offers as its icon.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TrayIcon {
    #[default]
    None,
    /// A themed icon name, or a file path.
    Named {
        name: String,
        /// Where the app keeps icons of its own.
        theme_path: Option<String>,
    },
    Pixels(NotificationImage),
}

/// A running app that put itself in the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    /// Stable while the app runs.
    pub id: String,
    pub title: String,
    pub icon: TrayIcon,
    pub attention: bool,
    /// It has nothing to activate; a click should show the menu.
    pub menu_only: bool,
    pub has_menu: bool,
}

/// One line of a background app's menu.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayEntry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    /// `Some` when the line is a check or radio item.
    pub checked: Option<bool>,
    pub submenu: bool,
    pub children: Vec<TrayEntry>,
}

/// The menu of the app whose id this is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenu {
    pub item: String,
    pub entries: Vec<TrayEntry>,
}

/// Everything the services know, in one snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemState {
    pub network: Network,
    pub bluetooth: Bluetooth,
    pub audio: Audio,
    pub power: Power,
    /// Backlight level in percent; `None` without a controllable backlight.
    pub brightness: Option<u8>,
    /// External monitors that answer over DDC.
    pub monitors: Vec<Monitor>,
    /// Every player with something to show, in a stable order.
    pub media: Vec<MediaPlayer>,
    pub session: SessionCaps,
    /// `None` when the compositor offers no gamma control.
    pub night_light: Option<bool>,
    /// Every radio blocked. `None` on a machine without one.
    pub airplane: Option<bool>,
    /// What has been copied, newest first. `None` when the compositor does
    /// not let the clipboard be watched.
    pub clipboard: Option<Vec<ClipEntry>>,
    /// Background apps that want to be seen, in the order they appeared.
    pub tray: Vec<TrayItem>,
    /// The menu last asked for.
    pub tray_menu: Option<TrayMenu>,
    /// The password prompt polkit wants on screen.
    pub auth: Option<AuthRequest>,
    /// The one `NetworkManager` wants.
    pub network_auth: Option<AuthRequest>,
    /// The one pairing a Bluetooth device wants.
    pub bluetooth_auth: Option<AuthRequest>,
    /// The passphrase an encrypted drive wants.
    pub drive_auth: Option<AuthRequest>,
    pub keyring_auth: Option<AuthRequest>,
    /// Which way up the machine is; `None` without an accelerometer.
    pub orientation: Option<Orientation>,
    /// What blocks shutdown, as of the last [`Command::Refresh`].
    pub blockers: Vec<Inhibitor>,
    /// What keeps the machine from sleeping or going idle, as of then.
    pub kept_awake: Vec<Inhibitor>,
    /// Other people signed in to this machine, as of then.
    pub others: Vec<String>,
    /// Where a restart can go besides the usual system, as of the last
    /// [`Command::ReadRestartTargets`].
    pub restart_targets: Vec<RestartTarget>,
    /// An application has the camera streaming.
    pub camera_in_use: bool,
    /// An application is being told where this machine is.
    pub location_in_use: bool,
    /// Caps Lock and Num Lock.
    pub locks: Locks,
    /// The network asked for with [`Command::ShareWifi`].
    pub wifi_share: Option<WifiShare>,
    pub account: Option<Account>,
    pub enroll: Option<Enroll>,
    pub time: Option<TimeState>,
    pub host: Option<Host>,
    /// `None` while CUPS is not running.
    pub printers: Option<Printers>,
    /// `None` unless watched.
    pub stats: Option<Box<Stats>>,
    /// `None` unless watched.
    pub processes: Option<Vec<Process>>,
    /// The process being looked at.
    pub process_detail: Option<ProcessDetail>,
    /// Each drive's SMART readings, while the monitor is open.
    pub drive_health: Option<Vec<DriveHealth>>,
    /// In the order of the links last given.
    pub calendars: Vec<Calendar>,
    /// `None` until a place is given and answered for.
    pub weather: Option<Weather>,
    pub places: Option<Places>,
}

/// Who is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Asker {
    Polkit,
    NetworkManager,
    /// Pairing a Bluetooth device.
    Bluetooth,
    /// Unlocking an encrypted drive.
    Drive,
    /// The Secret Service, for a keyring's password.
    Keyring,
}

/// Names one prompt in commands: who asks, and which of their questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PromptId {
    pub asker: Asker,
    pub serial: u64,
}

impl SystemState {
    /// What the system will say after `command`, for the commands whose
    /// outcome is certain enough to show before it does: sliders and
    /// switches follow the finger. Only the part touched is copied.
    pub fn predict(&self, command: &Command) -> Vec<Update> {
        match command {
            Command::SetVolume(_)
            | Command::SetMuted(_)
            | Command::SetMicVolume(_)
            | Command::SetMicMuted(_)
            | Command::SetOutput(_)
            | Command::SetInput(_)
            | Command::SetStreamVolume(..)
            | Command::SetStreamMuted(..)
            | Command::SetBalance(_)
            | Command::SetAlertVolume(_) => {
                let mut audio = self.audio.clone();
                audio.take(command);
                if audio == self.audio {
                    Vec::new()
                } else {
                    vec![Update::Audio(audio)]
                }
            }
            Command::SetBrightness(percent) => {
                let next = self.brightness.map(|_| (*percent).min(100));
                if next == self.brightness {
                    Vec::new()
                } else {
                    vec![Update::Brightness(next)]
                }
            }
            Command::SetPowerProfile(profile) if self.power.active_profile != Some(*profile) => {
                let mut power = self.power.clone();
                power.active_profile = Some(*profile);
                vec![Update::Power(power)]
            }
            _ => Vec::new(),
        }
    }

    /// The password prompt that should be on screen.
    pub fn prompt(&self) -> Option<&AuthRequest> {
        self.auth
            .as_ref()
            .or(self.network_auth.as_ref())
            .or(self.bluetooth_auth.as_ref())
            .or(self.drive_auth.as_ref())
            .or(self.keyring_auth.as_ref())
    }
}

/// What a prompt wants of the user.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PromptKind {
    /// Something typed.
    #[default]
    Password,
    /// A yes, with the code to compare if there is one.
    Confirm(Option<String>),
    /// Nothing: a code to type on the other device.
    Show(String),
}

/// Something asking the user: polkit, `NetworkManager` or Bluetooth pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthRequest {
    /// Names this prompt in commands.
    pub id: PromptId,
    pub kind: PromptKind,
    pub action_id: String,
    /// The asker's own heading, where it gives one.
    pub title: Option<String>,
    /// What needs the permission, in polkit's words.
    pub message: String,
    /// Whose password is wanted.
    pub user: String,
    /// What to ask for; empty until the helper says.
    pub prompt: String,
    /// The answer may be shown as typed.
    pub echo: bool,
    pub info: Option<String>,
    pub error: Option<String>,
    /// Wrong answers so far.
    pub failures: u32,
    /// An answer is being checked, or the question has not arrived.
    pub busy: bool,
}

/// A change reported by a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    Network(Box<Network>),
    Bluetooth(Bluetooth),
    Audio(Audio),
    Power(Power),
    Brightness(Option<u8>),
    Monitors(Vec<Monitor>),
    Media(Vec<MediaPlayer>),
    Session(SessionCaps),
    NightLight(Option<bool>),
    Airplane(Option<bool>),
    Clipboard(Option<Vec<ClipEntry>>),
    Tray(Vec<TrayItem>),
    TrayMenu(Option<TrayMenu>),
    Auth(Option<AuthRequest>),
    NetworkAuth(Option<AuthRequest>),
    BluetoothAuth(Option<AuthRequest>),
    DriveAuth(Option<AuthRequest>),
    KeyringAuth(Option<AuthRequest>),
    Orientation(Option<Orientation>),
    Blockers(Vec<Inhibitor>),
    KeptAwake(Vec<Inhibitor>),
    Others(Vec<String>),
    WifiShare(Option<WifiShare>),
    Camera(bool),
    Location(bool),
    Locks(Locks),
    RestartTargets(Vec<RestartTarget>),
    Account(Option<Account>),
    Enroll(Option<Enroll>),
    Time(Option<TimeState>),
    Host(Option<Host>),
    Printers(Option<Printers>),
    Stats(Option<Box<Stats>>),
    Processes(Option<Vec<Process>>),
    ProcessDetail(Option<ProcessDetail>),
    DriveHealth(Option<Vec<DriveHealth>>),
    Calendars(Vec<Calendar>),
    Weather(Option<Weather>),
    Places(Option<Places>),
}

impl SystemState {
    /// Fold one update in. Returns `true` if anything changed.
    pub fn apply(&mut self, update: Update) -> bool {
        fn set<T: PartialEq>(slot: &mut T, value: T) -> bool {
            let changed = *slot != value;
            *slot = value;
            changed
        }
        match update {
            Update::Account(v) => set(&mut self.account, v),
            Update::Enroll(v) => set(&mut self.enroll, v),
            Update::Time(v) => set(&mut self.time, v),
            Update::Host(v) => set(&mut self.host, v),
            Update::Printers(v) => set(&mut self.printers, v),
            Update::Stats(v) => set(&mut self.stats, v),
            Update::Processes(v) => set(&mut self.processes, v),
            Update::ProcessDetail(v) => set(&mut self.process_detail, v),
            Update::DriveHealth(v) => set(&mut self.drive_health, v),
            Update::Calendars(v) => set(&mut self.calendars, v),
            Update::Weather(v) => set(&mut self.weather, v),
            Update::Places(v) => set(&mut self.places, v),
            Update::Network(v) => set(&mut self.network, *v),
            Update::Bluetooth(v) => set(&mut self.bluetooth, v),
            Update::Audio(v) => set(&mut self.audio, v),
            Update::Power(v) => set(&mut self.power, v),
            Update::Brightness(v) => set(&mut self.brightness, v),
            Update::Monitors(v) => set(&mut self.monitors, v),
            Update::Media(v) => set(&mut self.media, v),
            Update::Session(v) => set(&mut self.session, v),
            Update::NightLight(v) => set(&mut self.night_light, v),
            Update::Airplane(v) => set(&mut self.airplane, v),
            Update::Clipboard(v) => set(&mut self.clipboard, v),
            Update::Tray(v) => set(&mut self.tray, v),
            Update::TrayMenu(v) => set(&mut self.tray_menu, v),
            Update::Auth(v) => set(&mut self.auth, v),
            Update::NetworkAuth(v) => set(&mut self.network_auth, v),
            Update::BluetoothAuth(v) => set(&mut self.bluetooth_auth, v),
            Update::DriveAuth(v) => set(&mut self.drive_auth, v),
            Update::KeyringAuth(v) => set(&mut self.keyring_auth, v),
            Update::Orientation(v) => set(&mut self.orientation, v),
            Update::Blockers(v) => set(&mut self.blockers, v),
            Update::KeptAwake(v) => set(&mut self.kept_awake, v),
            Update::Others(v) => set(&mut self.others, v),
            Update::WifiShare(v) => set(&mut self.wifi_share, v),
            Update::Camera(v) => set(&mut self.camera_in_use, v),
            Update::Location(v) => set(&mut self.location_in_use, v),
            Update::Locks(v) => set(&mut self.locks, v),
            Update::RestartTargets(v) => set(&mut self.restart_targets, v),
        }
    }

    /// Whether `update` would change anything.
    pub(crate) fn differs(&self, update: &Update) -> bool {
        match update {
            Update::Account(v) => *v != self.account,
            Update::Enroll(v) => *v != self.enroll,
            Update::Time(v) => *v != self.time,
            Update::Host(v) => *v != self.host,
            Update::Printers(v) => *v != self.printers,
            Update::Stats(v) => *v != self.stats,
            Update::Processes(v) => *v != self.processes,
            Update::ProcessDetail(v) => *v != self.process_detail,
            Update::DriveHealth(v) => *v != self.drive_health,
            Update::Calendars(v) => *v != self.calendars,
            Update::Weather(v) => *v != self.weather,
            Update::Places(v) => *v != self.places,
            Update::Network(v) => **v != self.network,
            Update::Bluetooth(v) => *v != self.bluetooth,
            Update::Audio(v) => *v != self.audio,
            Update::Power(v) => *v != self.power,
            Update::Brightness(v) => *v != self.brightness,
            Update::Monitors(v) => *v != self.monitors,
            Update::Media(v) => *v != self.media,
            Update::Session(v) => *v != self.session,
            Update::NightLight(v) => *v != self.night_light,
            Update::Airplane(v) => *v != self.airplane,
            Update::Clipboard(v) => *v != self.clipboard,
            Update::Tray(v) => *v != self.tray,
            Update::TrayMenu(v) => *v != self.tray_menu,
            Update::Auth(v) => *v != self.auth,
            Update::NetworkAuth(v) => *v != self.network_auth,
            Update::BluetoothAuth(v) => *v != self.bluetooth_auth,
            Update::DriveAuth(v) => *v != self.drive_auth,
            Update::KeyringAuth(v) => *v != self.keyring_auth,
            Update::Orientation(v) => *v != self.orientation,
            Update::Blockers(v) => *v != self.blockers,
            Update::KeptAwake(v) => *v != self.kept_awake,
            Update::Others(v) => *v != self.others,
            Update::WifiShare(v) => *v != self.wifi_share,
            Update::Camera(v) => *v != self.camera_in_use,
            Update::Location(v) => *v != self.location_in_use,
            Update::Locks(v) => *v != self.locks,
            Update::RestartTargets(v) => *v != self.restart_targets,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    PlayPause,
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAction {
    Lock,
    Suspend,
    LogOut,
    Restart,
    PowerOff,
}

impl Command {
    /// `true` when a newer command of the same kind makes this one pointless.
    pub fn supersedes(&self, older: &Self) -> bool {
        if let (Self::SetStreamVolume(new, _), Self::SetStreamVolume(old, _)) = (self, older) {
            return new == old;
        }
        if let (Self::SetMonitorBrightness(new, _), Self::SetMonitorBrightness(old, _)) =
            (self, older)
        {
            return new == old;
        }
        // The same player's, not another's.
        match (self, older) {
            (Self::SeekMedia(new, _), Self::SeekMedia(old, _))
            | (Self::SetMediaVolume(new, _), Self::SetMediaVolume(old, _)) => return new == old,
            _ => {}
        }
        matches!(
            (self, older),
            (Self::SetVolume(_), Self::SetVolume(_))
                | (
                    Self::SetNightLightTemperature(_),
                    Self::SetNightLightTemperature(_)
                )
                | (Self::SetMicVolume(_), Self::SetMicVolume(_))
                | (Self::SetBalance(_), Self::SetBalance(_))
                | (Self::SetAlertVolume(_), Self::SetAlertVolume(_))
                | (Self::WatchMicLevel(_), Self::WatchMicLevel(_))
                | (Self::SetBrightness(_), Self::SetBrightness(_))
                | (Self::SetKeyboardLight(_), Self::SetKeyboardLight(_))
        )
    }
}

/// One calendar followed by its link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendar {
    /// What the calendar calls itself, else the server it comes from.
    pub name: String,
    pub state: CalendarState,
    /// A year either side of today. Kept from before if the last read failed.
    pub events: Vec<CalendarEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarState {
    /// Showing what is on disk while the link is fetched.
    Loading,
    Read,
    Failed,
    /// A public address of a calendar that is not public.
    NotPublic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub title: String,
    /// Empty when the event has none.
    pub place: String,
    pub when: EventTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventTime {
    /// Whole days, both counted.
    Days {
        first: jiff::civil::Date,
        last: jiff::civil::Date,
    },
    At {
        start: jiff::Timestamp,
        end: jiff::Timestamp,
    },
}

/// Somewhere weather can be asked for, in ten-thousandths of a degree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    /// What tells it from others of the same name; may be empty.
    pub region: String,
    pub latitude: i32,
    pub longitude: i32,
}

/// The places found for a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    pub query: String,
    /// `None` when the search could not be made.
    pub found: Option<Vec<Place>>,
}

/// The weather at a place. Temperatures are tenths of a degree Celsius, wind
/// is km/h, clock times are the place's own, and codes are WMO's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weather {
    pub place: Place,
    pub fetched: jiff::Timestamp,
    pub now: WeatherNow,
    /// From the current hour on.
    pub hours: Vec<HourWeather>,
    /// From today on.
    pub days: Vec<DayWeather>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeatherNow {
    pub temperature: i16,
    pub feels: i16,
    pub humidity: u8,
    pub wind: u16,
    /// Degrees clockwise from north the wind blows from.
    pub wind_from: u16,
    pub uv: u8,
    pub code: u8,
    pub day: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HourWeather {
    pub at: jiff::civil::DateTime,
    pub temperature: i16,
    pub code: u8,
    pub day: bool,
    /// Chance of rain, in percent.
    pub rain: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayWeather {
    pub date: jiff::civil::Date,
    pub code: u8,
    pub high: i16,
    pub low: i16,
    pub rain: u8,
    pub sunrise: Option<jiff::civil::Time>,
    pub sunset: Option<jiff::civil::Time>,
}

/// What sound to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoundSource {
    /// The first of these names found in the sound theme GNOME's settings
    /// name, as the freedesktop sound theme specification looks them up.
    Theme(Vec<String>),
    File(std::path::PathBuf),
}

/// A request from the shell to a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Follow these calendar links, in place of any followed before.
    SetCalendars(Vec<Secret>),
    /// Fetch the links again now.
    RefreshCalendars,
    /// Where to report the weather for; `None` stops.
    SetWeather(Option<Place>),
    /// Fetch the weather again now.
    RefreshWeather,
    SearchPlaces(String),
    /// The app's main action, by item id.
    TrayActivate(String),
    TraySecondary(String),
    /// Read the app's menu into [`SystemState::tray_menu`].
    TrayOpenMenu(String),
    /// A submenu is about to be shown.
    TrayOpenSubmenu(String, i32),
    TrayCloseMenu,
    /// A menu line was chosen.
    TrayClick(String, i32),
    SetWifi(bool),
    ScanWifi,
    /// Join `ssid`; `password` is needed for unsaved secure networks.
    ConnectWifi {
        ssid: String,
        password: Option<Secret>,
    },
    DisconnectWifi,
    /// Join a saved network by itself when in range, or not.
    SetAutoconnect {
        ssid: String,
        on: bool,
    },
    /// Read a saved network's key to share it; `None` lets it go.
    ShareWifi(Option<String>),
    /// Share this machine's connection as a Wi-Fi hotspot.
    SetHotspot(bool),
    ForgetWifi {
        ssid: String,
    },
    /// Join an enterprise network, or one that does not say its name.
    JoinWifi {
        ssid: String,
        hidden: bool,
        security: WifiSecurity,
    },
    /// Turn the VPN of this id on or off.
    SetVpn(String, bool),
    /// Save a connection's settings, by its id, and put them in force.
    SetLink(String, LinkSettings),
    /// Connect the Ethernet port, or disconnect it.
    SetWired(bool),
    SetProxy(Proxy),
    /// Add the `OpenVPN` or `WireGuard` connection a file describes.
    ImportVpn(std::path::PathBuf),
    SetBluetooth(bool),
    SetDiscovery(bool),
    ConnectDevice(String),
    DisconnectDevice(String),
    /// Let a device connect by itself, or not.
    TrustDevice(String, bool),
    /// Unpair a device and forget it.
    ForgetDevice(String),
    SetCardProfile {
        card: String,
        profile: String,
    },
    /// Say what is plugged into a card's combo jack.
    UseJack {
        card: String,
        what: JackUse,
    },
    /// Use a connector of an output (or of an input, `input`).
    SetPort {
        input: bool,
        device: String,
        port: String,
    },
    SetVolume(u8),
    SetMuted(bool),
    SetMicVolume(u8),
    SetMicMuted(bool),
    SetOutput(String),
    SetInput(String),
    /// The default output's balance, from -100 (left) to 100 (right).
    SetBalance(i8),
    /// How loud alert and event sounds play, in percent.
    SetAlertVolume(u8),
    /// Play the test sound on one speaker of the default output, by position.
    TestSpeaker(String),
    /// Report the microphone's level ([`crate::Event::MicLevel`]) while on.
    WatchMicLevel(bool),
    /// Read the proxy again: GNOME Settings or `gsettings` may have changed it.
    ReadProxy,
    /// Set `key` of `schema` in GNOME's settings, which GTK and other apps
    /// follow; `value` is `GVariant` text (`'text'`, `true`, `1.25`).
    SetDesktopSetting {
        schema: String,
        key: String,
        value: String,
    },
    /// Play an event sound at `volume` percent.
    PlaySound {
        sound: SoundSource,
        volume: u8,
    },
    /// Open a file or folder with the app that takes it.
    OpenPath(String),
    /// Find whether `locale`, or else the session's, measures in Fahrenheit
    /// and miles: answered by [`Event::Imperial`].
    ReadMeasurement(Option<String>),
    SetBrightness(u8),
    /// Look for monitors that take a brightness over DDC.
    DetectMonitors,
    /// A monitor's bus and its brightness in percent.
    SetMonitorBrightness(u8, u8),
    /// A step of the keyboard's backlight, from 0 to its highest.
    SetKeyboardLight(u8),
    SetPowerProfile(PowerProfile),
    /// Hold power saver for a low battery, as GNOME does, or let go of it.
    HoldPowerSaver(bool),
    /// Stop charging at this percent; 100 for no limit. Needs a password.
    SetChargeLimit(u8),
    /// Keep logind's hands off the power key and the lid, so the shell or
    /// nothing answers them.
    HoldKeys {
        power: bool,
        lid: bool,
    },
    SetNightLight(bool),
    /// Block or unblock every radio.
    SetAirplane(bool),
    /// An application's volume, by stream index.
    SetStreamVolume(u32, u8),
    SetStreamMuted(u32, bool),
    SetRealName(String),
    /// Sign in at boot without the greeter, or stop.
    SetAutoLogin(bool),
    /// A picture file, or empty for none.
    SetAvatar(String),
    ChangePassword {
        old: Secret,
        new: Secret,
    },
    EnrollFinger(String),
    StopEnroll,
    DeleteFingers,
    SetTimezone(String),
    /// The pretty name, and the host name made from it.
    SetDeviceName(String),
    /// Read the printers again and again while their page is up.
    WatchPrinters(bool),
    /// Look on the network for printers to add.
    FindPrinters,
    AddPrinter {
        uri: String,
        info: String,
    },
    RemovePrinter(String),
    SetDefaultPrinter(String),
    PausePrinter(String, bool),
    CancelPrintJob(u32),
    PrintTestPage(String),
    /// Read how busy the machine is again and again while it is shown.
    WatchStats(bool),
    /// Read the running programs again and again while their list is up.
    WatchProcesses(bool),
    /// Read more about this process while it is selected.
    InspectProcess(Option<u32>),
    /// With `tree`, everything it started too.
    SignalProcess {
        pid: u32,
        signal: Signal,
        tree: bool,
    },
    /// From -20, the most urgent, to 19.
    SetPriority {
        pid: u32,
        nice: i8,
    },
    SetNtp(bool),
    /// Find where the machine is; the answer is [`crate::Event::Located`].
    Locate,
    /// Mount the filesystem at this `UDisks2` path.
    OpenDrive(String),
    EjectDrive(String),
    /// Unmount even with files open on it, as GNOME's "Unmount Anyway".
    ForceEjectDrive(String),
    /// Authorise a Thunderbolt device, by uid, and keep it authorised.
    EnrollThunderbolt(String),
    /// How warm night light is, in kelvin.
    SetNightLightTemperature(u32),
    /// Each screen's colour profile, by connector; the others have none.
    SetColorProfiles(Vec<(String, std::path::PathBuf)>),
    /// Let logind sleep without waiting for a lock.
    ReleaseSleep,
    /// Put a history entry back on the clipboard.
    CopyClip(u64),
    CopyText(Secret),
    /// Press the paste keys in the focused window, with Shift for terminals.
    PasteKeys {
        terminal: bool,
    },
    PinClip(u64, bool),
    DeleteClip(u64),
    /// Forget everything not pinned.
    ClearClipboard,
    Media(String, MediaAction),
    /// Jump to a position in microseconds.
    SeekMedia(String, u64),
    SetShuffle(String, bool),
    SetRepeat(String, Repeat),
    SetMediaVolume(String, u8),
    Session(SessionAction),
    /// List where a restart can go: firmware setup, boot loader entries.
    ReadRestartTargets,
    /// Restart once into somewhere else.
    RestartInto(RestartInto),
    /// The lock screen took, or let go of, the session.
    Locked(bool),
    /// Tell the sender its notification is gone.
    CloseNotification(u32, CloseReason),
    InvokeAction(u32, String),
    /// Tell the sender the xdg-activation token to raise itself with, ahead of
    /// the action it is for.
    ActivationToken(u32, String),
    ReplyToNotification(u32, String),
    /// Re-read state that has no change notification (backlight).
    Refresh,
    /// Answer the prompt named.
    AuthRespond(PromptId, Secret),
    /// Dismiss it.
    AuthCancel(PromptId),
}

/// What did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Session(SessionAction),
    /// Connecting the Bluetooth device of this name.
    BluetoothConnect(String),
    /// Changing the name or picture.
    Account,
    Fingerprint,
    /// Setting the time zone or network time.
    Time,
    /// Renaming the device.
    DeviceName,
    /// Changing a printer or a print job.
    Printer,
    Process,
    Location,
    Drive,
    /// Switching Wi-Fi or a VPN, or changing a saved network.
    Network,
    /// Adding a VPN from a file.
    VpnImport,
    Proxy,
    /// Turning Bluetooth on or off, or changing a device.
    BluetoothSwitch,
    Airplane,
    Sound,
    PowerProfile,
    ChargeLimit,
    Brightness,
    /// Enrolling a Thunderbolt device.
    Thunderbolt,
    /// Telling a media player to play, seek or the like.
    Media,
    /// Clicking a background app's icon or menu.
    Tray,
}

/// A place on Earth, in degrees.
#[derive(Debug, Clone, Copy)]
pub struct Coordinates {
    pub latitude: f64,
    pub longitude: f64,
}

// Compared bit for bit, so events can be told apart exactly.
impl PartialEq for Coordinates {
    fn eq(&self, other: &Self) -> bool {
        self.latitude.to_bits() == other.latitude.to_bits()
            && self.longitude.to_bits() == other.longitude.to_bits()
    }
}

impl Eq for Coordinates {}

/// Something the services tell the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Update(Update),
    /// A notification arrived, or replaced one with the same id.
    Notified(Box<Notification>),
    /// The sender took its notification back.
    NotificationWithdrawn(u32),
    /// The user asked to end the session; the compositor does that.
    LogOut,
    /// Something the user asked for did not happen.
    Failed(Failure),
    /// logind asked for the session to be locked.
    LockRequested,
    /// The machine is about to sleep, and waits (briefly) for
    /// [`Command::Locked`].
    SleepPending,
    /// It woke up again.
    Woke,
    /// The user stopped, or started again, using the machine.
    Idle(Idle),
    /// Whether the password was changed.
    PasswordChanged(bool),
    /// Where the machine is.
    Located(Coordinates),
    /// A filesystem on a removable drive appeared.
    DriveAdded {
        path: String,
        label: String,
    },
    DriveRemoved(String),
    /// Where [`Command::OpenDrive`] mounted it.
    DriveMounted(String),
    /// [`Command::EjectDrive`] could not unmount it: these applications have
    /// files open on it.
    DriveBusy {
        path: String,
        apps: Vec<String>,
    },
    /// A Thunderbolt device arrived waiting for authorisation; `allowed`
    /// when polkit lets the user enroll it without a password.
    ThunderboltAdded {
        uid: String,
        name: String,
        allowed: bool,
    },
    /// Whether the locale asked about by [`Command::ReadMeasurement`]
    /// measures in Fahrenheit and miles.
    Imperial(bool),
    /// The microphone's level, from 0 to 100, while
    /// [`Command::WatchMicLevel`] is on.
    MicLevel(u8),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_is_predicted_and_a_switch_waits() {
        let state = crate::fake::state();
        let updates = state.predict(&Command::SetVolume(13));
        let [Update::Audio(audio)] = updates.as_slice() else {
            panic!("{updates:?}");
        };
        assert_eq!((audio.volume, audio.muted), (13, false));
        assert_eq!(
            state.predict(&Command::SetVolume(state.audio.volume)).len(),
            usize::from(state.audio.muted)
        );
        assert!(state.predict(&Command::SetWifi(false)).is_empty());
    }

    #[test]
    fn shared_networks_read_as_phones_expect() {
        let share = WifiShare {
            ssid: "Cafe;Bar".to_owned(),
            kind: "WPA".to_owned(),
            password: Some(Secret::new("a:b")),
        };
        assert_eq!(share.qr_text(), r"WIFI:T:WPA;S:Cafe\;Bar;P:a\:b;;");
        let open = WifiShare {
            password: None,
            kind: "nopass".to_owned(),
            ..share
        };
        assert_eq!(open.qr_text(), r"WIFI:T:nopass;S:Cafe\;Bar;;");
    }
}
