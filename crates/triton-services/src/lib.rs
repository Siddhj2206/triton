//! Triton's system integrations behind one seam.
//!
//! The shell renders [`SystemState`] and issues [`Command`]s. In development
//! [`fake`] answers them in-process; under `--real-services` [`spawn`] runs the
//! real clients on their own thread and reports [`Event`]s.
//!
//! No UI, Wayland rendering or shell types here: the settings app and lock
//! screen are meant to reuse this crate.

#![forbid(unsafe_code)]

mod accounts;
mod airplane;
pub mod apps;
mod audio;
pub mod autologin;
mod bluetooth;
mod bluetooth_agent;
mod calendar;
mod charge;
mod clipboard;
mod dbus;
mod ddc;
pub mod defaults;
mod desktop;
mod drives;
pub mod fake;
pub mod files;
pub mod fprintd;
pub mod greetd;
mod gsettings;
mod history;
pub mod homed;
mod host;
pub mod icc;
pub mod icons;
mod idle;
mod keyring;
mod keys;
mod link;
pub mod localed;
mod locks;
mod media;
pub mod mercury;
mod model;
mod network;
mod network_agent;
mod night_light;
mod notifications;
mod orientation;
mod polkit;
mod power;
pub mod printers;
mod privacy;
mod proxy;
mod runtime;

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
mod session;
mod sounds;
pub mod sysmon;
mod thunderbolt;
mod timedate;
mod tray;
mod watch;
mod weather;
mod web;
mod wire;
pub mod xdg;

pub use calendar::calendar_link;
pub use charge::ChargeControl;
pub use history::{ClipContent, ClipEntry, History, SECRET_TTL};
pub use idle::{Idle, IdleTimes};
pub use model::{
    AccessPoint, Account, Asker, Audio, AudioCard, AudioDevice, AudioPort, AudioStream,
    AuthRequest, Battery, Bluetooth, BluetoothDevice, Calendar, CalendarEvent, CalendarState,
    CardProfile, CloseReason, ComboJack, Command, Coordinates, DayWeather, DeviceKind, Enroll,
    Event, EventTime, Failure, Family, FoundPrinter, Host, HourWeather, Inhibitor, IpConfig,
    IpMethod, IpProblem, JackUse, KeyboardLight, Link, LinkSettings, LinkState, Locks, MediaAction,
    MediaPlayer, Metered, Monitor, Network, Notification, NotificationImage, NotificationTimeout,
    Orientation, Place, Places, Power, PowerProfile, PrintJob, Printer, PrinterState, Printers,
    PromptId, PromptKind, Proxy, ProxyMode, Repeat, RestartInto, RestartTarget, Secret,
    SessionAction, SessionCaps, SoundSource, SystemState, TimeState, TrayEntry, TrayIcon, TrayItem,
    TrayMenu, Update, Urgency, Vpn, Weather, WeatherNow, WifiDetails, WifiSecurity, WifiShare,
};
pub use night_light::wayland_socket_from_env;
pub use polkit::Helper as PolkitHelper;
pub use runtime::{Config, Mode, ServiceHandle, spawn};
pub use sysmon::{DriveHealth, Process, ProcessDetail, Signal, Stats};
pub use watch::watch_files;
pub use weather::WeatherSource;
pub use web::link_host;
