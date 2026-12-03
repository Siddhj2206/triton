//! The services thread: one `current_thread` tokio runtime running a task per
//! domain, fed by a bounded command queue.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;
use zbus::connection::Builder;

use crate::autologin::AutoLogin;
use crate::charge::ChargeControl;
use crate::idle::{self, Idle, IdleTimes};
use crate::model::Asker;
use crate::model::{Command, Notification, SessionAction, Update};
use crate::printers::CupsTools;
use crate::sysmon::MonitorTools;
use crate::weather::WeatherSource;
use crate::{
    accounts, airplane, audio, bluetooth, calendar, clipboard, ddc, drives, host, media, network,
    network_agent, night_light, notifications, polkit, power, printers, privacy, session, sysmon,
    timedate, tray, weather,
};

/// Commands queued per domain before new ones are dropped.
const QUEUE: usize = 64;
/// How long a bus that is not up yet is waited for.
const CONNECT_PATIENCE: Duration = Duration::from_secs(10);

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
    /// The microphone's level, from 0 to 100, while
    /// [`Command::WatchMicLevel`] is on.
    MicLevel(u8),
}

/// Where events are delivered. Cheap to clone into every task.
#[derive(Clone)]
pub(crate) struct Sink(Arc<dyn Fn(Event) + Send + Sync>);

impl Sink {
    pub(crate) fn event(&self, event: Event) {
        (self.0)(event);
    }

    pub(crate) fn update(&self, update: Update) {
        self.event(Event::Update(update));
    }
}

/// The last value of one kind sent to the shell, so a re-read that finds
/// nothing new sends nothing.
pub(crate) struct Shown<T> {
    sink: Sink,
    wrap: fn(T) -> Update,
    last: Option<T>,
}

impl<T: Clone + PartialEq> Shown<T> {
    pub(crate) fn new(sink: Sink, wrap: fn(T) -> Update) -> Self {
        Self {
            sink,
            wrap,
            last: None,
        }
    }

    pub(crate) fn show(&mut self, value: T) {
        if self.last.as_ref() != Some(&value) {
            self.sink.update((self.wrap)(value.clone()));
            self.last = Some(value);
        }
    }
}

/// Where to find each system service. Tests point these at fakes.
#[derive(Debug, Clone)]
pub struct Config {
    /// Bus address; `None` uses the system default.
    pub system_bus: Option<String>,
    /// Bus address; `None` uses the session default.
    pub session_bus: Option<String>,
    pub pactl: PathBuf,
    /// What changes the user's password.
    pub passwd: PathBuf,
    /// What blocks and watches the radios.
    pub rfkill: PathBuf,
    /// Where the kernel lists them.
    pub rfkill_root: PathBuf,
    /// What sets the brightness of external monitors.
    pub ddcutil: PathBuf,
    /// What fetches calendar links.
    pub curl: PathBuf,
    /// Where the last answer of each link is kept; `None` keeps nothing.
    pub calendar_cache: Option<PathBuf>,
    pub weather: WeatherSource,
    /// Where the last forecast is kept; `None` keeps nothing.
    pub weather_cache: Option<PathBuf>,
    pub backlight_root: PathBuf,
    pub charge: ChargeControl,
    pub auto_login: AutoLogin,
    pub cups: CupsTools,
    /// A screen locker is installed to answer logind's lock signal.
    pub has_locker: bool,
    /// Claim `org.freedesktop.Notifications`.
    pub serve_notifications: bool,
    /// The compositor's socket, for night light and the clipboard. `None`
    /// leaves it alone.
    pub wayland_socket: Option<PathBuf>,
    /// Be the session's polkit agent, checking passwords with this helper.
    pub polkit: Option<polkit::Helper>,
    /// Report idleness after these waits, over [`Config::wayland_socket`].
    pub idle: Option<IdleTimes>,
    /// Only sound, network, Bluetooth, power and media players, for the lock
    /// screen: nothing that asks the user anything or answers for the session.
    pub status_only: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            system_bus: None,
            session_bus: None,
            pactl: PathBuf::from("pactl"),
            passwd: PathBuf::from("passwd"),
            rfkill: PathBuf::from("rfkill"),
            rfkill_root: PathBuf::from("/sys/class/rfkill"),
            ddcutil: PathBuf::from("ddcutil"),
            curl: PathBuf::from("curl"),
            calendar_cache: None,
            weather: WeatherSource::default(),
            weather_cache: None,
            backlight_root: PathBuf::from("/sys/class/backlight"),
            charge: ChargeControl::default(),
            auto_login: AutoLogin::default(),
            cups: CupsTools::default(),
            has_locker: false,
            serve_notifications: true,
            wayland_socket: None,
            polkit: Some(polkit::Helper::default()),
            idle: Some(IdleTimes::default()),
            status_only: false,
        }
    }
}

/// Send commands to the running services. Dropping every handle stops them.
#[derive(Debug, Clone)]
pub struct ServiceHandle {
    commands: mpsc::Sender<Command>,
}

impl ServiceHandle {
    /// Queue `command` without blocking.
    pub fn send(&self, command: Command) {
        if let Err(err) = self.commands.try_send(command) {
            warn!(%err, "service command dropped");
        }
    }
}

/// Which task owns a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Domain {
    Network,
    NetworkAgent,
    Bluetooth,
    Audio,
    Power,
    Session,
    Media,
    NightLight,
    Airplane,
    Monitors,
    Clipboard,
    Notifications,
    Tray,
    Polkit,
    Accounts,
    Time,
    Host,
    Printers,
    Monitor,
    Drives,
    Keyring,
    Thunderbolt,
    Calendar,
    Weather,
}

fn domain(command: &Command) -> Domain {
    match command {
        Command::SetWifi(_)
        | Command::ScanWifi
        | Command::ConnectWifi { .. }
        | Command::DisconnectWifi
        | Command::SetAutoconnect { .. }
        | Command::ShareWifi(_)
        | Command::SetHotspot(_)
        | Command::ForgetWifi { .. }
        | Command::JoinWifi { .. }
        | Command::SetVpn(..)
        | Command::SetLink(..)
        | Command::SetWired(_)
        | Command::SetProxy(_)
        | Command::ImportVpn(_) => Domain::Network,
        Command::SetBluetooth(_)
        | Command::SetDiscovery(_)
        | Command::ConnectDevice(_)
        | Command::DisconnectDevice(_)
        | Command::TrustDevice(..)
        | Command::ForgetDevice(_) => Domain::Bluetooth,
        Command::SetRealName(_)
        | Command::SetAutoLogin(_)
        | Command::SetAvatar(_)
        | Command::ChangePassword { .. }
        | Command::EnrollFinger(_)
        | Command::StopEnroll
        | Command::DeleteFingers => Domain::Accounts,
        Command::SetTimezone(_) | Command::SetNtp(_) | Command::Locate => Domain::Time,
        Command::SetDeviceName(_) => Domain::Host,
        Command::WatchPrinters(_)
        | Command::FindPrinters
        | Command::AddPrinter { .. }
        | Command::RemovePrinter(_)
        | Command::SetDefaultPrinter(_)
        | Command::PausePrinter(..)
        | Command::CancelPrintJob(_)
        | Command::PrintTestPage(_) => Domain::Printers,
        Command::WatchStats(_)
        | Command::WatchProcesses(_)
        | Command::InspectProcess(_)
        | Command::SignalProcess { .. }
        | Command::SetPriority { .. } => Domain::Monitor,
        Command::OpenDrive(_) | Command::EjectDrive(_) | Command::ForceEjectDrive(_) => {
            Domain::Drives
        }
        Command::EnrollThunderbolt(_) => Domain::Thunderbolt,
        Command::SetCalendars(_) | Command::RefreshCalendars => Domain::Calendar,
        Command::SetWeather(_) | Command::RefreshWeather | Command::SearchPlaces(_) => {
            Domain::Weather
        }
        Command::SetStreamVolume(..)
        | Command::SetStreamMuted(..)
        | Command::SetVolume(_)
        | Command::SetMuted(_)
        | Command::SetMicVolume(_)
        | Command::SetMicMuted(_)
        | Command::SetOutput(_)
        | Command::SetInput(_)
        | Command::SetCardProfile { .. }
        | Command::SetPort { .. }
        | Command::UseJack { .. }
        | Command::SetBalance(_)
        | Command::SetAlertVolume(_)
        | Command::TestSpeaker(_)
        | Command::WatchMicLevel(_) => Domain::Audio,
        Command::SetPowerProfile(_)
        | Command::HoldPowerSaver(_)
        | Command::SetChargeLimit(_)
        | Command::SetKeyboardLight(_) => Domain::Power,
        Command::SetBrightness(_)
        | Command::Session(_)
        | Command::ReadRestartTargets
        | Command::RestartInto(_)
        | Command::Locked(_)
        | Command::HoldKeys { .. }
        | Command::ReleaseSleep
        | Command::Refresh => Domain::Session,
        Command::Media(..)
        | Command::SeekMedia(..)
        | Command::SetShuffle(..)
        | Command::SetRepeat(..)
        | Command::SetMediaVolume(..) => Domain::Media,
        Command::SetNightLight(_)
        | Command::SetNightLightTemperature(_)
        | Command::SetColorProfiles(_) => Domain::NightLight,
        Command::SetAirplane(_) => Domain::Airplane,
        Command::DetectMonitors | Command::SetMonitorBrightness(..) => Domain::Monitors,
        Command::CopyClip(_)
        | Command::CopyText(_)
        | Command::PinClip(..)
        | Command::DeleteClip(_)
        | Command::ClearClipboard
        | Command::PasteKeys { .. } => Domain::Clipboard,
        Command::CloseNotification(..)
        | Command::InvokeAction(..)
        | Command::ActivationToken(..)
        | Command::ReplyToNotification(..) => Domain::Notifications,
        Command::TrayActivate(_)
        | Command::TraySecondary(_)
        | Command::TrayOpenMenu(_)
        | Command::TrayOpenSubmenu(..)
        | Command::TrayCloseMenu
        | Command::TrayClick(..) => Domain::Tray,
        Command::AuthRespond(id, _) | Command::AuthCancel(id) => match id.asker {
            Asker::Polkit => Domain::Polkit,
            Asker::NetworkManager => Domain::NetworkAgent,
            Asker::Bluetooth => Domain::Bluetooth,
            Asker::Drive => Domain::Drives,
            Asker::Keyring => Domain::Keyring,
        },
    }
}

/// Take `first` and everything already queued, dropping superseded levels so a
/// slider drag becomes one write.
pub(crate) fn drain_latest(first: Command, queue: &mut mpsc::Receiver<Command>) -> Vec<Command> {
    let mut batch = vec![first];
    while let Ok(next) = queue.try_recv() {
        batch.retain(|older| !next.supersedes(older));
        batch.push(next);
    }
    batch
}

/// Connect to a bus. The session's own bus may not be up yet when the shell
/// starts early, so that one is tried again for a while (100 ms doubling to
/// 2 s, about 10 s in all) before its services are given up for the session.
/// A bus named by address is tried once.
async fn connect(address: Option<&str>, system: bool) -> Option<Connection> {
    let mut wait = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    loop {
        let builder = match address {
            Some(address) => Builder::address(address),
            None if system => Builder::system(),
            None => Builder::session(),
        };
        match builder.build().await {
            Ok(conn) => return Some(conn),
            Err(err) if address.is_none() && waited < CONNECT_PATIENCE => {
                debug!(%err, system, ?wait, "D-Bus not up yet; trying again");
            }
            Err(err) => {
                warn!(%err, system, "D-Bus unavailable");
                return None;
            }
        }
        tokio::time::sleep(wait).await;
        waited += wait;
        wait = (wait * 2).min(Duration::from_secs(2));
    }
}

/// Run every domain until the command channel closes.
async fn serve(config: Config, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let (system, session_bus) = tokio::join!(
        connect(config.system_bus.as_deref(), true),
        connect(config.session_bus.as_deref(), false)
    );
    let mut routes: Vec<(Domain, mpsc::Sender<Command>)> = Vec::new();
    let mut route = |domain| {
        let (tx, rx) = mpsc::channel(QUEUE);
        routes.push((domain, tx));
        rx
    };

    let all = !config.status_only;
    tokio::spawn(audio::run(config.pactl, route(Domain::Audio), sink.clone()));
    if all {
        tokio::spawn(privacy::watch_camera(sink.clone()));
        tokio::spawn(crate::locks::watch(sink.clone()));
    }
    if all {
        tokio::spawn(ddc::run(
            config.ddcutil,
            route(Domain::Monitors),
            sink.clone(),
        ));
        tokio::spawn(airplane::run(
            config.rfkill,
            config.rfkill_root,
            route(Domain::Airplane),
            sink.clone(),
        ));
        tokio::spawn(weather::run(
            config.curl.clone(),
            config.weather,
            config.weather_cache,
            route(Domain::Weather),
            sink.clone(),
        ));
        tokio::spawn(calendar::run(
            config.curl,
            config.calendar_cache,
            route(Domain::Calendar),
            sink.clone(),
        ));
    }
    if let Some(socket) = config.wayland_socket.filter(|_| all) {
        if let Some(times) = config.idle {
            tokio::spawn(idle::run(socket.clone(), times, sink.clone()));
        }
        tokio::spawn(clipboard::run(
            socket.clone(),
            route(Domain::Clipboard),
            sink.clone(),
        ));
        tokio::spawn(night_light::run(
            socket,
            route(Domain::NightLight),
            sink.clone(),
        ));
    }
    if let Some(conn) = system {
        if let Some(helper) = config.polkit.filter(|_| all) {
            tokio::spawn(polkit::run(
                conn.clone(),
                helper,
                route(Domain::Polkit),
                sink.clone(),
            ));
        }
        if all {
            tokio::spawn(network_agent::run(
                conn.clone(),
                route(Domain::NetworkAgent),
                sink.clone(),
            ));
        }
        if all {
            tokio::spawn(privacy::watch_location(conn.clone(), sink.clone()));
        }
        tokio::spawn(network::run(
            conn.clone(),
            route(Domain::Network),
            sink.clone(),
        ));
        tokio::spawn(bluetooth::run(
            conn.clone(),
            all,
            route(Domain::Bluetooth),
            sink.clone(),
        ));
        tokio::spawn(power::run(
            conn.clone(),
            config.charge,
            route(Domain::Power),
            sink.clone(),
        ));
        if all {
            // Our own files say who we are.
            if let Ok(me) = std::fs::metadata("/proc/self") {
                tokio::spawn(accounts::run(
                    conn.clone(),
                    std::os::unix::fs::MetadataExt::uid(&me),
                    config.passwd,
                    config.auto_login,
                    route(Domain::Accounts),
                    sink.clone(),
                ));
            }
            tokio::spawn(crate::orientation::run(conn.clone(), sink.clone()));
            tokio::spawn(crate::thunderbolt::run(
                conn.clone(),
                route(Domain::Thunderbolt),
                sink.clone(),
            ));
            tokio::spawn(timedate::run(
                conn.clone(),
                route(Domain::Time),
                sink.clone(),
            ));
            tokio::spawn(host::run(conn.clone(), route(Domain::Host), sink.clone()));
            if let Ok(me) = std::fs::metadata("/proc/self") {
                tokio::spawn(sysmon::run(
                    MonitorTools::default(),
                    std::os::unix::fs::MetadataExt::uid(&me),
                    Some(conn.clone()),
                    route(Domain::Monitor),
                    sink.clone(),
                ));
            }
            tokio::spawn(printers::run(
                conn.clone(),
                config.cups.clone(),
                route(Domain::Printers),
                sink.clone(),
            ));
            tokio::spawn(drives::run(
                conn.clone(),
                route(Domain::Drives),
                sink.clone(),
            ));
            tokio::spawn(session::run(
                conn,
                config.backlight_root,
                config.has_locker,
                route(Domain::Session),
                sink.clone(),
            ));
        } else {
            tokio::spawn(session::follow_sleep(conn, sink.clone()));
        }
    }
    if let Some(conn) = session_bus {
        tokio::spawn(media::run(conn.clone(), route(Domain::Media), sink.clone()));
        if all {
            tokio::spawn(tray::run(conn.clone(), route(Domain::Tray), sink.clone()));
            tokio::spawn(crate::keyring::run(
                conn.clone(),
                route(Domain::Keyring),
                sink.clone(),
            ));
        }
        if all && config.serve_notifications {
            tokio::spawn(notifications::run(
                conn,
                route(Domain::Notifications),
                sink.clone(),
            ));
        }
    }

    while let Some(command) = commands.recv().await {
        let wanted = domain(&command);
        if let Some((_, tx)) = routes.iter().find(|(d, _)| *d == wanted) {
            if let Err(err) = tx.try_send(command) {
                warn!(%err, "service command dropped");
            }
        } else {
            debug!(?command, "no service for command");
        }
    }
}

/// Start the services on their own thread. `sink` is called from that thread.
pub fn spawn(
    config: Config,
    sink: impl Fn(Event) + Send + Sync + 'static,
) -> std::io::Result<ServiceHandle> {
    let (tx, rx) = mpsc::channel(QUEUE);
    let sink = Sink(Arc::new(sink));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    thread::Builder::new()
        .name("triton-services".to_owned())
        .spawn(move || runtime.block_on(serve(config, rx, sink)))?;
    Ok(ServiceHandle { commands: tx })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_levels_collapse_to_the_latest() {
        let (tx, mut rx) = mpsc::channel(8);
        for command in [
            Command::SetVolume(20),
            Command::SetMuted(true),
            Command::SetVolume(30),
        ] {
            tx.try_send(command).expect("room");
        }
        assert_eq!(
            drain_latest(Command::SetVolume(10), &mut rx),
            vec![Command::SetMuted(true), Command::SetVolume(30)]
        );
    }
}
