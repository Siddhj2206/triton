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
use crate::idle::{self, IdleTimes};
use crate::model::Asker;
use crate::model::{Command, Event, Update};
use crate::printers::CupsTools;
use crate::sysmon::MonitorTools;
use crate::weather::WeatherSource;
use crate::{
    accounts, airplane, audio, bluetooth, calendar, clipboard, ddc, desktop, drives, host, media,
    network, network_agent, night_light, notifications, polkit, power, printers, privacy, session,
    sysmon, timedate, tray, weather,
};

/// Shared by synchronous setup probes and long-running enrollment tasks.
pub(crate) fn background() -> std::io::Result<&'static tokio::runtime::Runtime> {
    static RUNTIME: std::sync::LazyLock<std::io::Result<tokio::runtime::Runtime>> =
        std::sync::LazyLock::new(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
        });
    RUNTIME
        .as_ref()
        .map_err(|e| std::io::Error::new(e.kind(), e.to_string()))
}

pub(crate) fn block_on<F: std::future::Future>(future: F) -> std::io::Result<F::Output> {
    Ok(background()?.block_on(future))
}

#[derive(Debug)]
pub(crate) struct Backoff {
    first: Duration,
    current: Duration,
    max: Duration,
}
impl Backoff {
    pub(crate) fn new(first: Duration, max: Duration) -> Self {
        Self {
            first,
            current: first,
            max,
        }
    }
    pub(crate) fn reset(&mut self) {
        self.current = self.first;
    }
    pub(crate) fn take(&mut self) -> Duration {
        let wait = self.current;
        self.current = (wait * 2).min(self.max);
        wait
    }
}

/// Commands queued per domain before new ones are dropped.
const QUEUE: usize = 64;
/// How long a bus that is not up yet is waited for.
const CONNECT_PATIENCE: Duration = Duration::from_secs(10);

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

    pub(crate) fn current(&self) -> Option<&T> {
        self.last.as_ref()
    }

    pub(crate) fn show(&mut self, value: T) {
        if self.last.as_ref() != Some(&value) {
            self.sink.update((self.wrap)(value.clone()));
            self.last = Some(value);
        }
    }
}

/// Services appropriate to each session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Full,
    /// Lock screen indicators without session agents.
    StatusOnly,
    /// Network, time, host and session controls for setup.
    SetupOnly,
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
    /// What follows PipeWire for a camera in use.
    pub pw_dump: PathBuf,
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
    pub mode: Mode,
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
            pw_dump: PathBuf::from("pw-dump"),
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
            mode: Mode::Full,
        }
    }
}

impl Config {
    /// Services needed by the standalone first-boot and installer apps.
    pub fn setup_only() -> Self {
        Self {
            serve_notifications: false,
            polkit: None,
            idle: None,
            mode: Mode::SetupOnly,
            ..Self::default()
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    Desktop,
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
        | Command::ReadProxy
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
        Command::SetDesktopSetting { .. }
        | Command::PlaySound { .. }
        | Command::OpenPath(_)
        | Command::ReadMeasurement(_) => Domain::Desktop,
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

/// An empty object served while a connection is built, and removed right after.
///
/// zbus dispatches method calls from a task that `object_server()` only
/// spawns, and a call that arrives before that task listens is dropped, so an
/// agent that registers with polkit, NetworkManager or BlueZ could miss the
/// first call made to it, which then never returns. `build` waits for that
/// task when it serves an object; once it runs, it serves every agent.
struct Starting;

#[zbus::interface(name = "org.triton.Starting")]
impl Starting {}

const STARTING_PATH: &str = "/org/triton/Starting";

/// Connect to a bus. The session's own bus may not be up yet when the shell
/// starts early, so that one is tried again for a while (100 ms doubling to
/// 2 s, about 10 s in all) before its services are given up for the session.
/// A bus named by address is tried once.
async fn connect(address: Option<&str>, system: bool) -> Option<Connection> {
    let mut retry = Backoff::new(Duration::from_millis(100), Duration::from_secs(2));
    let mut waited = Duration::ZERO;
    loop {
        let builder = match address {
            Some(address) => Builder::address(address),
            None if system => Builder::system(),
            None => Builder::session(),
        };
        match builder.serve_at(STARTING_PATH, Starting).build().await {
            Ok(conn) => {
                // Only there to have `build` wait for the object server.
                let _ = conn
                    .object_server()
                    .remove::<Starting, _>(STARTING_PATH)
                    .await;
                return Some(conn);
            }
            Err(err) if address.is_none() && waited < CONNECT_PATIENCE => {
                debug!(%err, system, ?retry, "D-Bus not up yet; trying again");
            }
            Err(err) => {
                warn!(%err, system, "D-Bus unavailable");
                return None;
            }
        }
        let wait = retry.take();
        tokio::time::sleep(wait).await;
        waited += wait;
    }
}

/// Run every domain until the command channel closes.
async fn serve(config: Config, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut routes = std::collections::HashMap::new();
    let mut route = |domain| {
        let (tx, rx) = mpsc::channel(QUEUE);
        routes.insert(domain, tx);
        rx
    };

    let setup = config.mode == Mode::SetupOnly;
    let all = config.mode == Mode::Full;
    let setup_services = setup || all;
    if !setup {
        tokio::spawn(audio::run(config.pactl, route(Domain::Audio), sink.clone()));
    }
    if all {
        tokio::spawn(desktop::run(route(Domain::Desktop), sink.clone()));
        tokio::spawn(privacy::watch_camera(config.pw_dump.clone(), sink.clone()));
        tokio::spawn(crate::locks::watch(sink.clone()));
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
    // Everything above needs no bus and is already running: each bus connects
    // independently so a slow or absent session bus never holds back system
    // services (or vice versa), and commands queue while a bus comes up.
    let polkit_rx = config
        .polkit
        .filter(|_| all)
        .map(|h| (h, route(Domain::Polkit)));
    let network_agent_rx = all.then(|| route(Domain::NetworkAgent));
    let network_rx = route(Domain::Network);
    let bluetooth_rx = (!setup).then(|| route(Domain::Bluetooth));
    let power_rx = (!setup).then(|| route(Domain::Power));
    let accounts_rx = all.then(|| route(Domain::Accounts));
    let thunderbolt_rx = all.then(|| route(Domain::Thunderbolt));
    let time_rx = setup_services.then(|| route(Domain::Time));
    let host_rx = setup_services.then(|| route(Domain::Host));
    let monitor_rx = all.then(|| route(Domain::Monitor));
    let printers_rx = all.then(|| route(Domain::Printers));
    let drives_rx = all.then(|| route(Domain::Drives));
    let session_rx = setup_services.then(|| route(Domain::Session));
    let media_rx = (!setup).then(|| route(Domain::Media));
    let tray_rx = all.then(|| route(Domain::Tray));
    let keyring_rx = all.then(|| route(Domain::Keyring));
    let notifications_rx =
        (all && config.serve_notifications).then(|| route(Domain::Notifications));
    let system_bus = config.system_bus;
    let session_bus = config.session_bus;
    let charge = config.charge;
    let passwd = config.passwd;
    let auto_login = config.auto_login;
    let cups = config.cups;
    let backlight_root = config.backlight_root;
    let has_locker = config.has_locker;
    let system_sink = sink.clone();
    tokio::spawn(async move {
        let Some(conn) = connect(system_bus.as_deref(), true).await else {
            return;
        };
        if let Some((helper, rx)) = polkit_rx {
            tokio::spawn(polkit::run(conn.clone(), helper, rx, system_sink.clone()));
        }
        if let Some(rx) = network_agent_rx {
            tokio::spawn(network_agent::run(conn.clone(), rx, system_sink.clone()));
        }
        if all {
            tokio::spawn(privacy::watch_location(conn.clone(), system_sink.clone()));
        }
        tokio::spawn(network::run(conn.clone(), network_rx, system_sink.clone()));
        if let Some(rx) = bluetooth_rx {
            tokio::spawn(bluetooth::run(conn.clone(), all, rx, system_sink.clone()));
        }
        if let Some(rx) = power_rx {
            tokio::spawn(power::run(conn.clone(), charge, rx, system_sink.clone()));
        }
        if let Some(rx) = time_rx {
            tokio::spawn(timedate::run(conn.clone(), rx, system_sink.clone()));
        }
        if let Some(rx) = host_rx {
            tokio::spawn(host::run(conn.clone(), rx, system_sink.clone()));
        }
        if all {
            let uid = rustix::process::getuid().as_raw();
            if let Some(rx) = accounts_rx {
                tokio::spawn(accounts::run(
                    conn.clone(),
                    uid,
                    passwd,
                    auto_login,
                    rx,
                    system_sink.clone(),
                ));
            }
            tokio::spawn(crate::orientation::run(conn.clone(), system_sink.clone()));
            if let Some(rx) = thunderbolt_rx {
                tokio::spawn(crate::thunderbolt::run(
                    conn.clone(),
                    rx,
                    system_sink.clone(),
                ));
            }
            if let Some(rx) = monitor_rx {
                tokio::spawn(sysmon::run(
                    MonitorTools::default(),
                    uid,
                    Some(conn.clone()),
                    rx,
                    system_sink.clone(),
                ));
            }
            if let Some(rx) = printers_rx {
                tokio::spawn(printers::run(conn.clone(), cups, rx, system_sink.clone()));
            }
            if let Some(rx) = drives_rx {
                tokio::spawn(drives::run(conn.clone(), rx, system_sink.clone()));
            }
        }
        if let Some(rx) = session_rx {
            tokio::spawn(session::run(
                conn,
                backlight_root,
                has_locker,
                rx,
                system_sink.clone(),
            ));
        } else if !setup {
            tokio::spawn(session::follow_sleep(conn, system_sink));
        }
    });
    if let Some(media_rx) = media_rx {
        tokio::spawn(async move {
            let Some(conn) = connect(session_bus.as_deref(), false).await else {
                return;
            };
            tokio::spawn(media::run(conn.clone(), media_rx, sink.clone()));
            if let Some(rx) = tray_rx {
                tokio::spawn(tray::run(conn.clone(), rx, sink.clone()));
            }
            if let Some(rx) = keyring_rx {
                tokio::spawn(crate::keyring::run(conn.clone(), rx, sink.clone()));
            }
            if let Some(rx) = notifications_rx {
                tokio::spawn(notifications::run(conn, rx, sink));
            }
        });
    }

    while let Some(command) = commands.recv().await {
        let wanted = domain(&command);
        if let Some(tx) = routes.get(&wanted) {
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
        .spawn(move || {
            runtime.block_on(serve(config, rx, sink));
            // Dropping the tasks kills the programs they follow (`pw-dump`,
            // `pactl subscribe`); a paste still being written is not waited
            // for.
            runtime.shutdown_background();
        })?;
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
