//! A private `dbus-daemon` plus a collector for service events. Nothing here
//! touches the real session or system bus.

// Each test binary uses a different part of this.
#![allow(dead_code, reason = "each test binary uses only part of this")]

pub mod compositor;

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use triton_services::ChargeControl;
use triton_services::WeatherSource;
use triton_services::{Config, Event, SystemState};

pub const WAIT: Duration = Duration::from_secs(10);

pub struct Bus {
    daemon: Child,
    pub address: String,
    pub dir: tempfile::TempDir,
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// `$TRITON_DBUS_DAEMON`, then `$PATH`, then the nix store.
fn dbus_daemon() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TRITON_DBUS_DAEMON") {
        return Some(path.into());
    }
    let on_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("dbus-daemon"))
            .find(|p| p.is_file())
    });
    on_path.or_else(|| {
        std::fs::read_dir("/nix/store")
            .ok()?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("-dbus-1."))
            .map(|e| e.path().join("bin/dbus-daemon"))
            .find(|p| p.is_file())
    })
}

impl Bus {
    /// `None` (and a note on stderr) when no `dbus-daemon` exists.
    pub fn start() -> Option<Self> {
        let Some(binary) = dbus_daemon() else {
            eprintln!("skipped: no dbus-daemon (set TRITON_DBUS_DAEMON)");
            return None;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("bus.conf");
        std::fs::create_dir(dir.path().join("services")).expect("service dir");
        std::fs::write(
            &config,
            format!(
                r#"<busconfig><type>session</type><listen>unix:dir={0}</listen>
<servicedir>{0}/services</servicedir>
<policy context="default"><allow send_destination="*" eavesdrop="true"/>
<allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
                dir.path().display()
            ),
        )
        .expect("write bus config");
        let mut daemon = Command::new(binary)
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("bus address");
        Some(Self {
            daemon,
            address: address.trim().to_owned(),
            dir,
        })
    }

    /// Let the bus start `name` on demand, as it starts services that exit
    /// when idle. Starting it only appends a line to the returned file.
    pub fn activatable(&self, name: &str) -> PathBuf {
        let started = self.dir.path().join(format!("{name}.started"));
        std::fs::write(
            self.dir.path().join(format!("services/{name}.service")),
            format!(
                "[D-BUS Service]\nName={name}\nExec=/bin/sh -c 'echo started >> {}'\n",
                started.display()
            ),
        )
        .expect("write service file");
        started
    }

    /// Services pointed at this bus and at nothing real.
    pub fn config(&self) -> Config {
        Config {
            system_bus: Some(self.address.clone()),
            session_bus: Some(self.address.clone()),
            pactl: self.dir.path().join("no-pactl"),
            passwd: self.dir.path().join("no-passwd"),
            rfkill: self.dir.path().join("no-rfkill"),
            rfkill_root: self.dir.path().join("rfkill"),
            ddcutil: self.dir.path().join("no-ddcutil"),
            curl: self.dir.path().join("no-curl"),
            calendar_cache: None,
            weather: WeatherSource {
                forecast: "http://127.0.0.1:9".to_owned(),
                search: "http://127.0.0.1:9".to_owned(),
            },
            weather_cache: None,
            backlight_root: self.dir.path().join("backlight"),
            charge: ChargeControl {
                supplies: self.dir.path().join("supplies"),
                elevate: self.dir.path().join("no-pkexec"),
                keep: self.dir.path().join("keep.conf"),
            },
            auto_login: triton_services::autologin::AutoLogin {
                config: self.dir.path().join("greetd.toml"),
                elevate: self.dir.path().join("no-pkexec"),
                session: "niri-session".to_owned(),
            },
            cups: triton_services::printers::CupsTools {
                lpstat: self.dir.path().join("no-lpstat"),
                lp: self.dir.path().join("no-lp"),
            },
            has_locker: false,
            serve_notifications: true,
            wayland_socket: None,
            polkit: None,
            idle: None,
            status_only: false,
        }
    }
}

/// Folds service events into a [`SystemState`].
pub struct Collector {
    events: mpsc::Receiver<Event>,
    pub state: SystemState,
    pub others: Vec<Event>,
}

pub fn start(config: Config) -> (triton_services::ServiceHandle, Collector) {
    let (tx, rx) = mpsc::channel();
    let handle = triton_services::spawn(config, move |event| {
        let _ = tx.send(event);
    })
    .expect("spawn services");
    (
        handle,
        Collector {
            events: rx,
            state: SystemState::default(),
            others: Vec::new(),
        },
    )
}

impl Collector {
    fn take(&mut self, event: Event) {
        match event {
            Event::Update(update) => {
                self.state.apply(update);
            }
            other => self.others.push(other),
        }
    }

    /// Consume events until one that is not a state update matches.
    pub fn until_event(&mut self, what: &str, matches: impl Fn(&Event) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !self.others.iter().any(&matches) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => self.take(event),
                Err(err) => panic!("timed out waiting for {what} ({err}): {:#?}", self.others),
            }
        }
    }

    /// Consume events until `done` holds, or fail with the state seen so far.
    pub fn until(&mut self, what: &str, done: impl Fn(&SystemState) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(&self.state) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => self.take(event),
                Err(err) => panic!("timed out waiting for {what} ({err}): {:#?}", self.state),
            }
        }
    }
}

/// Block until `done`, re-checking as the fake service records calls.
pub fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    let (_keep, rx) = mpsc::channel::<()>();
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        let _ = rx.recv_timeout(Duration::from_millis(10));
    }
}
