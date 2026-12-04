//! Structured JSON IPC protocol and Unix domain socket server/client for `triton msg`.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::surfaces::switcher::SwitcherStep;
use clap::{Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::{debug, warn};
use triton_engine::EventSender;

use crate::state::ShellEvent;
use crate::surfaces::panel::PanelKind;

/// Environment variable overriding the default `$XDG_RUNTIME_DIR/triton.sock` path.
pub const SOCKET_ENV_VAR: &str = "TRITON_SOCKET";

/// Default socket filename inside `$XDG_RUNTIME_DIR`.
pub const DEFAULT_SOCKET_NAME: &str = "triton.sock";

/// Maximum request payload size accepted over the Unix socket (64 KiB).
const MAX_REQUEST_BYTES: u64 = 64 * 1024;

/// I/O timeout for individual socket reads and writes.
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum time the IPC thread waits for the main `ShellApp` loop to reply.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Connections served at once, each on its own thread, so a client that
/// stalls holds up only itself. More are turned away until one ends.
const MAX_CONNECTIONS: usize = 16;

/// Errors returned by the IPC socket server or client.
#[derive(Debug, Error)]
pub enum IpcError {
    #[error("neither --socket, {SOCKET_ENV_VAR}, nor XDG_RUNTIME_DIR is set")]
    NoRuntimeDir,
    #[error("a triton daemon is already listening on {0}")]
    AlreadyRunning(PathBuf),
    #[error("IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("IPC JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("daemon did not respond before timeout")]
    Timeout,
    #[error("daemon event channel is closed")]
    ChannelClosed,
}

impl IpcError {
    /// No shell is there to answer: none listens, or it no longer replies.
    pub fn no_shell(&self) -> bool {
        use std::io::ErrorKind;
        match self {
            Self::Io(err) => matches!(
                err.kind(),
                ErrorKind::NotFound
                    | ErrorKind::ConnectionRefused
                    | ErrorKind::WouldBlock
                    | ErrorKind::TimedOut
            ),
            Self::ChannelClosed | Self::Timeout => true,
            Self::NoRuntimeDir | Self::AlreadyRunning(_) | Self::Json(_) => false,
        }
    }
}

/// `triton msg bar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum BarCommand {
    Autohide,
    Pinned,
    Hidden,
    Toggle,
}

/// `triton msg theme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Subcommand)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum ThemeCommand {
    Dark,
    Light,
    /// Between dark and light.
    #[command(name = "toggle")]
    ToggleVariant,
    ReduceMotion {
        #[arg(value_parser = on_off, action = clap::ArgAction::Set)]
        enabled: bool,
    },
}

fn on_off(raw: &str) -> Result<bool, String> {
    match raw {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("expected on or off".to_owned()),
    }
}

/// What to do with a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum PanelCommand {
    Show,
    Hide,
    Toggle,
}

/// `triton msg media`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
    /// The player's own volume, not the system's.
    VolumeUp,
    VolumeDown,
}

/// `triton msg volume` and `brightness`: what a hardware key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "kebab-case")]
pub enum LevelKey {
    Up,
    Down,
    /// Toggle mute; sound only.
    Mute,
    Set {
        value: u8,
    },
}

/// `up`, `down`, `mute` or a percentage.
fn level_key(raw: &str) -> Result<LevelKey, String> {
    match raw {
        "up" => Ok(LevelKey::Up),
        "down" => Ok(LevelKey::Down),
        "mute" => Ok(LevelKey::Mute),
        other => other
            .parse()
            .ok()
            .filter(|value| *value <= 100)
            .map(|value| LevelKey::Set { value })
            .ok_or_else(|| "expected up, down, mute or 0 to 100".to_owned()),
    }
}

/// `triton msg dnd`, `caffeinate` and `touchpad`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum SwitchCommand {
    On,
    Off,
    Toggle,
}

fn existing_file(raw: &str) -> Result<PathBuf, String> {
    std::fs::canonicalize(raw).map_err(|err| err.to_string())
}

/// What `triton msg` asks of the running shell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Subcommand)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum IpcCommand {
    /// What the shell is showing.
    Status,
    /// Open or close a panel.
    Panel {
        #[arg(value_enum)]
        panel: PanelKind,
        #[arg(value_enum, default_value = "toggle")]
        action: PanelCommand,
        /// Output to open it on [default: the focused one].
        #[arg(long)]
        #[serde(default)]
        output: Option<String>,
    },
    /// Open the Settings window.
    Settings {
        #[serde(default)]
        page: Option<String>,
    },
    /// Open the System Monitor window.
    Monitor {
        #[serde(default)]
        page: Option<String>,
    },
    /// Lock the session.
    Lock,
    /// Alt+Tab through the windows.
    Switcher {
        #[arg(value_enum)]
        step: SwitcherStep,
    },
    /// The volume keys.
    Volume {
        #[arg(value_parser = level_key)]
        action: LevelKey,
    },
    /// The brightness keys.
    Brightness {
        #[arg(value_parser = level_key)]
        action: LevelKey,
    },
    /// Mute or unmute the microphone.
    MicMute,
    /// The media keys.
    Media {
        #[arg(value_enum)]
        action: MediaKey,
    },
    /// Do not disturb.
    Dnd {
        #[arg(value_enum, default_value = "toggle")]
        action: SwitchCommand,
    },
    /// Keep the machine awake.
    Caffeinate {
        #[arg(value_enum, default_value = "toggle")]
        action: SwitchCommand,
    },
    /// Turn the touchpad on or off.
    Touchpad {
        #[arg(value_enum, default_value = "toggle")]
        action: SwitchCommand,
    },
    /// Set the wallpaper.
    Wallpaper {
        /// Made absolute here: the shell has its own working directory.
        #[arg(value_parser = existing_file)]
        path: PathBuf,
        /// Output to set it on [default: all].
        #[arg(long)]
        #[serde(default)]
        output: Option<String>,
    },
    /// Switch between dark and light, or reduce motion.
    Theme {
        #[command(subcommand)]
        action: ThemeCommand,
    },
    /// Change the Bar mode.
    Bar {
        #[arg(value_enum)]
        action: BarCommand,
    },
    /// Shut the shell down.
    Quit,
}

/// Structured response returned by the daemon over the Unix socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum IpcResponse {
    Ok {
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<serde_json::Value>,
    },
    Error {
        message: String,
    },
}

impl IpcResponse {
    /// Construct a successful response with an optional human-readable message.
    pub fn ok(message: impl Into<String>) -> Self {
        Self::Ok {
            message: Some(message.into()),
            data: None,
        }
    }

    /// Construct a successful response carrying structured JSON data.
    pub fn ok_data(data: serde_json::Value) -> Self {
        Self::Ok {
            message: None,
            data: Some(data),
        }
    }

    /// Construct an error response.
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            message: message.into(),
        }
    }
}

/// Resolve the Unix socket path from an explicit override, `TRITON_SOCKET`,
/// or `$XDG_RUNTIME_DIR/triton.sock`.
pub fn resolve_socket_path(override_path: Option<&Path>) -> Result<PathBuf, IpcError> {
    if let Some(path) = override_path {
        return Ok(path.to_path_buf());
    }
    if let Ok(env_socket) = std::env::var(SOCKET_ENV_VAR)
        && !env_socket.is_empty()
    {
        return Ok(PathBuf::from(env_socket));
    }
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return Ok(PathBuf::from(runtime_dir).join(DEFAULT_SOCKET_NAME));
    }
    Err(IpcError::NoRuntimeDir)
}

/// Background Unix-socket server accepting `triton msg` connections and
/// forwarding them into `TritonShell` via [`EventSender`].
#[derive(Debug)]
pub struct IpcServer {
    path: PathBuf,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl IpcServer {
    /// Bind a Unix domain socket at `path` and start serving requests on a
    /// dedicated background thread.
    pub fn bind(path: PathBuf, sender: EventSender<ShellEvent>) -> Result<Self, IpcError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return Err(IpcError::AlreadyRunning(path));
            }
            // Stale socket file left by an earlier crash; safe to unlink.
            std::fs::remove_file(&path)?;
        }

        let listener = UnixListener::bind(&path)?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = Arc::clone(&shutdown);
        let worker = thread::Builder::new()
            .name("triton-ipc".to_owned())
            .spawn(move || serve_loop(&listener, &sender, &worker_shutdown))?;

        Ok(Self {
            path,
            shutdown,
            worker: Some(worker),
        })
    }

    /// Path of the bound Unix socket.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        // Unblock the listener's blocking `accept()` immediately without polling.
        let _ = UnixStream::connect(&self.path);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

fn serve_loop(listener: &UnixListener, sender: &EventSender<ShellEvent>, shutdown: &AtomicBool) {
    let open = Arc::new(AtomicUsize::new(0));
    for incoming in listener.incoming() {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        match incoming {
            Ok(stream) => serve(stream, sender, &open),
            Err(err) => {
                if shutdown.load(Ordering::Acquire) {
                    break;
                }
                warn!("triton IPC accept error: {err}");
            }
        }
    }
}

/// Answer `stream` on a thread of its own, unless too many are open.
fn serve(stream: UnixStream, sender: &EventSender<ShellEvent>, open: &Arc<AtomicUsize>) {
    if open.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
        open.fetch_sub(1, Ordering::AcqRel);
        warn!("triton IPC: too many connections at once; one turned away");
        return;
    }
    let sender = sender.clone();
    let done = Arc::clone(open);
    let spawned = thread::Builder::new()
        .name("triton-ipc-client".to_owned())
        .spawn(move || {
            if let Err(err) = handle_connection(stream, &sender) {
                debug!("triton IPC connection error: {err}");
            }
            done.fetch_sub(1, Ordering::AcqRel);
        });
    if let Err(err) = spawned {
        open.fetch_sub(1, Ordering::AcqRel);
        warn!("triton IPC: cannot start a connection thread: {err}");
    }
}

fn handle_connection(
    mut stream: UnixStream,
    sender: &EventSender<ShellEvent>,
) -> Result<(), IpcError> {
    stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT))?;

    let mut line = String::new();
    {
        let mut reader = BufReader::new((&stream).take(MAX_REQUEST_BYTES));
        reader.read_line(&mut line)?;
    }

    if line.trim().is_empty() {
        return Ok(());
    }

    let response = match serde_json::from_str::<IpcCommand>(&line) {
        Ok(command) => {
            let (reply_tx, reply_rx) = mpsc::channel();
            if sender
                .send(ShellEvent::Ipc {
                    command,
                    reply: reply_tx,
                })
                .is_err()
            {
                IpcResponse::error("daemon event loop is closed")
            } else {
                match reply_rx.recv_timeout(REPLY_TIMEOUT) {
                    Ok(resp) => resp,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        IpcResponse::error("daemon timed out handling command")
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        IpcResponse::error("daemon disconnected before replying")
                    }
                }
            }
        }
        Err(err) => IpcResponse::error(format!("invalid IPC request: {err}")),
    };

    let mut encoded = serde_json::to_string(&response)?;
    encoded.push('\n');
    stream.write_all(encoded.as_bytes())?;
    stream.flush()?;
    Ok(())
}

/// Send a single [`IpcCommand`] to the daemon listening at `socket_path`.
pub fn send_command(socket_path: &Path, command: &IpcCommand) -> Result<IpcResponse, IpcError> {
    let mut stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT))?;

    let mut encoded = serde_json::to_string(command)?;
    encoded.push('\n');
    stream.write_all(encoded.as_bytes())?;
    stream.flush()?;

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut line)?;
    if line.trim().is_empty() {
        return Err(IpcError::ChannelClosed);
    }
    let response = serde_json::from_str::<IpcResponse>(&line)?;
    Ok(response)
}
