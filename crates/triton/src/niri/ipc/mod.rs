//! Live niri IPC client for `--real-services`: JSON event stream → typed
//! [`ShellEvent`]s on a dedicated background thread, plus a non-blocking
//! action-dispatch sink for compositor actions (e.g. workspace-pill clicks).
//!
//! The `niri-ipc` crate is GPL-3.0, so the small wire-protocol subset triton
//! needs is implemented here directly with `serde` (see `wire` below). Shapes
//! were verified against niri 26.04's `niri_ipc` sources.
//!
//! Protocol: newline-delimited JSON over `$NIRI_SOCKET` (a Unix socket). Each
//! request line gets one reply line (`{"Ok": <Response>}` / `{"Err": "..."}`).
//! After a successful `EventStream` request the socket switches to streaming
//! mode and niri sends one [`wire::Event`] per line, starting with a full
//! snapshot (`WorkspacesChanged`, `WindowsChanged`, ...). Actions are sent on
//! short-lived separate connections so they never interleave with the stream.
//!
//! niri drops a stream that falls behind, and goes away when it restarts, so
//! [`follow`] connects again, waiting 100 ms and then twice as long each time
//! up to 5 s. Each new stream starts from a full snapshot. The shell hears
//! [`ShellEvent::NiriLost`] and [`ShellEvent::NiriBack`]; the thread reading
//! the stream does nothing else, so it keeps up.
//!
//! Note: niri's IPC does not expose a window `is_fullscreen` flag or a
//! focused-output-changed event (checked niri-ipc 26.4.0 and `main`). The
//! focused window carries its tile size, and the shell judges fullscreen
//! against the output's logical size as Wayland reports it now (see
//! [`crate::state::FocusedWindow::fills`]), so a scale, mode or rotation change is never
//! judged against an old size. Focused output is derived from the focused
//! workspace / focused window's workspace.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use thiserror::Error;
use tracing::{debug, info, warn};
use triton_engine::EventSender;

use crate::displays::{Display, SCALE_UNIT, Setup};
use crate::state::ShellEvent;

mod stream;
mod wire;
use stream::StreamState;

/// Environment variable holding the niri IPC socket path.
pub const NIRI_SOCKET_ENV: &str = "NIRI_SOCKET";

/// Backlog bound for queued compositor actions (`SyncSender` never blocks the
/// shell; a saturated queue drops actions with a warning instead).
const ACTION_QUEUE_CAP: usize = 64;

/// Upper bound on a single niri IPC round-trip so a wedged compositor can
/// never hang startup, action dispatch, or daemon shutdown.
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// The first wait before connecting to niri again, doubled each time it fails.
const RETRY_FIRST: Duration = Duration::from_millis(100);
/// The longest wait between attempts.
const RETRY_MAX: Duration = Duration::from_secs(5);

/// Maximum accepted size of a single niri reply/event line (4 MiB is far above
/// any realistic `WindowsChanged` snapshot).
const MAX_LINE_BYTES: u64 = 4 * 1024 * 1024;

/// Errors returned when establishing or using the niri IPC connection.
#[derive(Debug, Error)]
pub enum NiriIpcError {
    /// `$NIRI_SOCKET` is unset or empty — not running inside niri.
    #[error("{NIRI_SOCKET_ENV} is not set; is triton running inside a niri session?")]
    MissingSocketEnv,
    /// Socket or stream I/O failure.
    #[error("niri IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// niri returned `{"Err": ...}` for a request.
    #[error("niri IPC request was rejected: {0}")]
    RequestRejected(String),
    /// Malformed or unexpected wire data.
    #[error("niri IPC protocol error: {0}")]
    Protocol(String),
}

/// Compositor actions triton dispatches back to niri, e.g. when the user
/// clicks a workspace pill in the Bar. Dispatch is non-blocking: actions are
/// queued for the dedicated niri action worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NiriAction {
    /// Focus a workspace by its stable niri workspace id.
    FocusWorkspace(u64),
    /// Focus the workspace below the currently active one.
    FocusWorkspaceDown,
    /// Focus the workspace above the currently active one.
    FocusWorkspaceUp,
    /// Focus the previously focused workspace.
    FocusWorkspacePrevious,
    /// Focus a window by its niri window id.
    FocusWindow(u64),
    /// Close a window by its niri window id.
    CloseWindow(u64),
    /// Float a tiled window, or tile a floating one.
    ToggleWindowFloating(u64),
    /// Start a program as a child of the compositor, not of the shell.
    Spawn(Vec<String>),
    /// End the session without niri's own confirmation (triton asked already).
    Quit,
    /// Open or close the overview.
    ToggleOverview,
    /// End a screencast session.
    StopCast(u64),
    /// Turn the screens off until the next input.
    PowerOffMonitors,
    /// Set up one screen, until niri next loads its config.
    ConfigureOutput { output: String, setup: Setup },
    /// Ask which screens there are and how they are set up.
    ReadDisplays,
    /// The next keyboard layout.
    NextLayout,
    /// Name a workspace, or with `None` take its name away.
    NameWorkspace { id: u64, name: Option<String> },
}

impl NiriAction {
    /// The requests that carry this out.
    fn requests(&self) -> Vec<wire::Request> {
        let action = match self {
            Self::FocusWorkspace(id) => wire::Action::FocusWorkspace {
                reference: wire::WorkspaceRef::Id(*id),
            },
            Self::FocusWorkspaceDown => wire::Action::FocusWorkspaceDown {},
            Self::FocusWorkspaceUp => wire::Action::FocusWorkspaceUp {},
            Self::FocusWorkspacePrevious => wire::Action::FocusWorkspacePrevious {},
            Self::FocusWindow(id) => wire::Action::FocusWindow { id: *id },
            Self::CloseWindow(id) => wire::Action::CloseWindow { id: Some(*id) },
            Self::ToggleWindowFloating(id) => wire::Action::ToggleWindowFloating { id: Some(*id) },
            Self::Spawn(command) => wire::Action::Spawn {
                command: command.clone(),
            },
            Self::Quit => wire::Action::Quit {
                skip_confirmation: true,
            },
            Self::ToggleOverview => wire::Action::ToggleOverview {},
            Self::StopCast(session_id) => wire::Action::StopCast {
                session_id: *session_id,
            },
            Self::PowerOffMonitors => wire::Action::PowerOffMonitors {},
            Self::NextLayout => wire::Action::SwitchLayout { layout: "Next" },
            Self::NameWorkspace {
                id,
                name: Some(name),
            } => wire::Action::SetWorkspaceName {
                name: name.clone(),
                workspace: Some(wire::WorkspaceRef::Id(*id)),
            },
            Self::NameWorkspace { id, name: None } => wire::Action::UnsetWorkspaceName {
                reference: Some(wire::WorkspaceRef::Id(*id)),
            },
            // Both ask first; see `action_loop`.
            Self::ConfigureOutput { output, setup } => return configure(output, *setup, None),
            Self::ReadDisplays => return vec![wire::Request::Outputs],
        };
        vec![wire::Request::Action(action)]
    }
}

/// The requests that set `output` up as `setup`, leaving out what `live`
/// (what niri has now, when known) already says: each one makes niri set the
/// screen up again, and a new mode can flash.
fn configure(output: &str, setup: Setup, live: Option<Setup>) -> Vec<wire::Request> {
    let already_off = live.is_some_and(|l| !l.on);
    let live = live.filter(|l| l.on);
    let differs = |same: fn(&Setup, &Setup) -> bool| live.is_none_or(|l| !same(&l, &setup));
    let mut actions = Vec::new();
    if !setup.on {
        if !already_off {
            actions.push(wire::OutputAction::Off);
        }
    } else {
        if live.is_none() {
            actions.push(wire::OutputAction::On);
        }
        if differs(|a, b| a.mode == b.mode) {
            actions.push(wire::OutputAction::Mode {
                mode: wire::ModeToSet::Specific(wire::ConfiguredMode {
                    width: setup.mode.width as u16,
                    height: setup.mode.height as u16,
                    refresh: Some(f64::from(setup.mode.refresh) / 1000.0),
                }),
            });
        }
        if differs(|a, b| a.scale == b.scale) {
            actions.push(wire::OutputAction::Scale {
                scale: wire::ScaleToSet::Specific(f64::from(setup.scale) / f64::from(SCALE_UNIT)),
            });
        }
        if differs(|a, b| a.transform == b.transform) {
            actions.push(wire::OutputAction::Transform {
                transform: setup.transform.ipc(),
            });
        }
        if differs(|a, b| (a.x, a.y) == (b.x, b.y)) {
            actions.push(wire::OutputAction::Position {
                position: wire::PositionToSet::Specific(wire::ConfiguredPosition {
                    x: setup.x,
                    y: setup.y,
                }),
            });
        }
        if differs(|a, b| a.vrr == b.vrr) {
            actions.push(wire::OutputAction::Vrr {
                vrr: wire::VrrToSet {
                    vrr: setup.vrr,
                    on_demand: false,
                },
            });
        }
    }
    actions
        .into_iter()
        .map(|action| wire::Request::Output {
            output: output.to_owned(),
            action,
        })
        .collect()
}

/// Set `output` up as `setup`, sending only what differs from what niri has
/// now. A part niri refuses does not keep the rest from being sent; the
/// error names each refusal.
fn configure_output(socket_path: &Path, output: &str, setup: Setup) -> Result<(), NiriIpcError> {
    let mut stream = BufReader::new(connect_stream(socket_path)?);
    let live = send_request(&mut stream, &wire::Request::Outputs)?
        .ok()
        .and_then(|reply| parse_displays(&reply).ok())
        .and_then(|displays| displays.into_iter().find(|d| d.name == output))
        .map(|d| d.setup);
    let mut refused = Vec::new();
    for request in configure(output, setup, live) {
        if let Err(msg) = send_request(&mut stream, &request)? {
            refused.push(format!("{request:?}: {msg}"));
        }
    }
    if refused.is_empty() {
        Ok(())
    } else {
        Err(NiriIpcError::RequestRejected(refused.join("; ")))
    }
}

/// Internal queue payload for the action worker (the `Stop` sentinel stays
/// private so the public `NiriAction` vocabulary mirrors niri only).
#[derive(Debug)]
enum ActionMsg {
    Run(NiriAction),
    Stop,
}

/// Cloneable, non-blocking handle used by `TritonShell` to dispatch
/// [`NiriAction`]s off the UI thread.
#[derive(Debug, Clone)]
pub struct NiriActionSender {
    tx: SyncSender<ActionMsg>,
}

impl NiriActionSender {
    /// Queue `action` for dispatch to niri. Never blocks the caller; a full or
    /// dead queue drops the action with a structured log line.
    pub fn send(&self, action: NiriAction) {
        if let Err(mpsc::TrySendError::Full(ActionMsg::Run(action))) =
            self.tx.try_send(ActionMsg::Run(action))
        {
            warn!(action = ?action, "niri action queue is full; dropping action");
        }
        // Full(Stop) and Disconnected need no log: the worker is shutting down.
    }
}

/// Live niri IPC connection: a background `triton-niri-events` thread feeding
/// [`ShellEvent`]s into the shell, and a `triton-niri-actions` worker draining
/// queued [`NiriAction`]s. Dropping shuts both threads down cleanly.
#[derive(Debug)]
pub struct NiriIpc {
    socket_path: PathBuf,
    action_sink: NiriActionSender,
    shutdown: Arc<AtomicBool>,
    events: Follower,
    action_thread: Option<JoinHandle<()>>,
}

impl NiriIpc {
    /// Follow the niri IPC socket named by `$NIRI_SOCKET`.
    ///
    /// Only call under `BackendMode::RealServices`; default fake dev mode must
    /// never touch the host's niri socket.
    pub fn connect(events: EventSender<ShellEvent>) -> Result<Self, NiriIpcError> {
        let path = std::env::var_os(NIRI_SOCKET_ENV)
            .filter(|p| !p.is_empty())
            .ok_or(NiriIpcError::MissingSocketEnv)?;
        Self::connect_to(PathBuf::from(path), events)
    }

    /// Follow the niri IPC socket at `socket_path` and start the background
    /// threads. niri need not be there yet: the stream connects when it is,
    /// and again each time it goes.
    pub fn connect_to(
        socket_path: impl Into<PathBuf>,
        events: EventSender<ShellEvent>,
    ) -> Result<Self, NiriIpcError> {
        let socket_path = socket_path.into();
        let shutdown = Arc::new(AtomicBool::new(false));
        let (action_tx, action_rx) = mpsc::sync_channel::<ActionMsg>(ACTION_QUEUE_CAP);

        let action_events = events.clone();
        let mut state = StreamState::new();
        let mut lost = false;
        let follower = follow(
            socket_path.clone(),
            "triton-niri-events",
            move |heard| match heard {
                Heard::Connected => {
                    state = StreamState::new();
                    !std::mem::take(&mut lost) || StreamState::push(&events, ShellEvent::NiriBack)
                }
                Heard::Event(event) => state.apply(event, &events),
                Heard::Lost => {
                    lost = true;
                    StreamState::push(&events, ShellEvent::NiriLost)
                }
            },
        )?;

        let action_path = socket_path.clone();
        let action_shutdown = Arc::clone(&shutdown);
        let action_thread = thread::Builder::new()
            .name("triton-niri-actions".to_owned())
            .spawn(move || {
                action_loop(&action_path, &action_rx, &action_events, &action_shutdown);
            })
            .map_err(NiriIpcError::Io)?;

        Ok(Self {
            socket_path,
            action_sink: NiriActionSender { tx: action_tx },
            shutdown,
            events: follower,
            action_thread: Some(action_thread),
        })
    }

    /// Path of the niri IPC socket.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Cloneable non-blocking handle for dispatching [`NiriAction`]s. Inject
    /// into `TritonShell` via `set_niri_action_sink`.
    pub fn action_sink(&self) -> NiriActionSender {
        self.action_sink.clone()
    }
}

impl Drop for NiriIpc {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.events.stop();
        // Wake the action worker so it observes the shutdown flag.
        let _ = self.action_sink.tx.try_send(ActionMsg::Stop);
        if let Some(handle) = self.action_thread.take() {
            let _ = handle.join();
        }
        debug!(socket = %self.socket_path.display(), "niri IPC connection shut down");
    }
}

/// What [`follow`] hears from niri's event stream.
#[derive(Debug)]
pub(crate) enum Heard {
    /// A new stream; what follows starts with a full snapshot.
    Connected,
    Event(wire::Event),
    /// The stream went, or niri is not there: [`follow`] tries again.
    Lost,
}

/// A thread following niri's event stream. Dropping it stops the thread and
/// waits for it.
#[derive(Debug)]
pub(crate) struct Follower {
    shutdown: Arc<AtomicBool>,
    /// The stream being read, to cut it short on stop.
    reading: Arc<Mutex<Option<UnixStream>>>,
    /// Ends the wait between attempts.
    wake: mpsc::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Follower {
    fn stop(&mut self) {
        let Some(handle) = self.thread.take() else {
            return;
        };
        self.shutdown.store(true, Ordering::Release);
        if let Ok(reading) = self.reading.lock()
            && let Some(stream) = reading.as_ref()
        {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        let _ = self.wake.send(());
        let _ = handle.join();
    }

    /// Let the thread run on its own until `heard` says to stop.
    pub(crate) fn detach(mut self) {
        self.thread = None;
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Follow niri's event stream at `socket_path` on a thread called `name`,
/// connecting again whenever it goes, until `heard` returns `false`. `Lost`
/// comes once each time the stream goes, or when niri is not there at first.
pub(crate) fn follow(
    socket_path: PathBuf,
    name: &str,
    mut heard: impl FnMut(Heard) -> bool + Send + 'static,
) -> Result<Follower, NiriIpcError> {
    let shutdown = Arc::new(AtomicBool::new(false));
    let reading = Arc::new(Mutex::new(None::<UnixStream>));
    let (wake, sleep) = mpsc::channel::<()>();
    let stopped = Arc::clone(&shutdown);
    let current = Arc::clone(&reading);
    // Held by the thread too, so that the wait between attempts only ends
    // early when asked, also once the `Follower` is detached.
    let held = wake.clone();
    let thread = thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _held = held;
            let stopped = || stopped.load(Ordering::Acquire);
            let mut delay = RETRY_FIRST;
            // Whether the last attempt got through; `None` before the first.
            let mut up = None;
            while !stopped() {
                match handshake(&socket_path) {
                    Ok(stream) => {
                        if let (Ok(mut slot), Ok(clone)) =
                            (current.lock(), stream.get_ref().try_clone())
                        {
                            *slot = Some(clone);
                        }
                        // A stop that came before the stream was stored.
                        if stopped() {
                            return;
                        }
                        if up == Some(false) {
                            info!(socket = %socket_path.display(), "niri event stream is back");
                        }
                        up = Some(true);
                        delay = RETRY_FIRST;
                        if !heard(Heard::Connected) || !read_events(stream, &mut heard) {
                            return;
                        }
                        if let Ok(mut slot) = current.lock() {
                            *slot = None;
                        }
                        if stopped() {
                            return;
                        }
                        warn!("niri event stream ended; connecting again");
                    }
                    Err(err) => {
                        if up != Some(false) {
                            warn!(error = %err, "cannot follow niri; trying again");
                        } else {
                            debug!(error = %err, "niri is still not there");
                        }
                    }
                }
                if up != Some(false) {
                    up = Some(false);
                    if !heard(Heard::Lost) {
                        return;
                    }
                }
                match sleep.recv_timeout(delay) {
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                }
                delay = (delay * 2).min(RETRY_MAX);
            }
        })?;
    Ok(Follower {
        shutdown,
        reading,
        wake,
        thread: Some(thread),
    })
}

/// Read events until the stream ends (`true`) or `heard` says to stop
/// (`false`).
fn read_events(mut stream: BufReader<UnixStream>, heard: &mut impl FnMut(Heard) -> bool) -> bool {
    let mut line = String::new();
    loop {
        line.clear();
        match (&mut stream).take(MAX_LINE_BYTES).read_line(&mut line) {
            Ok(0) => {
                debug!("niri event stream closed by compositor");
                return true;
            }
            Ok(_) => match serde_json::from_str::<wire::Event>(&line) {
                Ok(event) => {
                    if !heard(Heard::Event(event)) {
                        return false;
                    }
                }
                Err(err) => {
                    debug!(error = %err, line = %line.trim(), "skipping unrecognized niri event");
                }
            },
            Err(err) => {
                debug!(error = %err, "niri event stream read failed");
                return true;
            }
        }
    }
}

/// Switch a fresh connection into `EventStream` mode.
fn handshake(socket_path: &Path) -> Result<BufReader<UnixStream>, NiriIpcError> {
    let stream = connect_stream(socket_path)?;
    let mut stream = BufReader::new(stream);
    match send_request(&mut stream, &wire::Request::EventStream)? {
        Ok(_) => {
            // Clear the handshake timeout so idle stretches on the event stream
            // never kill the connection; `Drop` unblocks `read_line` via shutdown.
            stream.get_ref().set_read_timeout(None)?;
            Ok(stream)
        }
        Err(msg) => Err(NiriIpcError::RequestRejected(format!("EventStream: {msg}"))),
    }
}

/// Connect with bounded I/O timeouts so a wedged compositor cannot hang the
/// daemon or its shutdown.
fn connect_stream(socket_path: &Path) -> Result<UnixStream, std::io::Error> {
    let stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    Ok(stream)
}

/// niri reply envelope: `{"Ok": <Response>}` or `{"Err": "..."}`.
type WireReply = Result<serde_json::Value, String>;

/// Write one request line and read back its single-line reply.
fn send_request(
    stream: &mut BufReader<UnixStream>,
    request: &wire::Request,
) -> Result<WireReply, NiriIpcError> {
    let mut line =
        serde_json::to_string(request).map_err(|e| NiriIpcError::Protocol(e.to_string()))?;
    line.push('\n');
    stream.get_mut().write_all(line.as_bytes())?;
    stream.get_mut().flush()?;

    line.clear();
    let read = (&mut *stream).take(MAX_LINE_BYTES).read_line(&mut line)?;
    if read == 0 {
        return Err(NiriIpcError::Protocol(
            "connection closed before reply".to_owned(),
        ));
    }
    serde_json::from_str(&line).map_err(|e| NiriIpcError::Protocol(e.to_string()))
}

/// Tell `changed` the keyboard layouts niri holds and the one in use, first as
/// they are and then each time they change, from niri's event stream on a
/// thread of its own, which follows niri when it comes back. It stops when
/// `changed` returns `false`.
pub(crate) fn follow_layouts(
    socket_path: PathBuf,
    mut changed: impl FnMut(Vec<String>, usize) -> bool + Send + 'static,
) -> Result<(), NiriIpcError> {
    let mut layouts = Vec::new();
    let follower = follow(socket_path, "triton-niri-layouts", move |heard| {
        let current = match heard {
            Heard::Event(wire::Event::KeyboardLayoutsChanged { keyboard_layouts }) => {
                layouts = keyboard_layouts.names;
                keyboard_layouts.current_idx
            }
            Heard::Event(wire::Event::KeyboardLayoutSwitched { idx }) => idx,
            Heard::Connected | Heard::Lost | Heard::Event(_) => return true,
        };
        changed(layouts.clone(), usize::from(current))
    })?;
    follower.detach();
    Ok(())
}

fn query_displays(socket_path: &Path) -> Result<Vec<Display>, NiriIpcError> {
    let stream = connect_stream(socket_path)?;
    let mut stream = BufReader::new(stream);
    let reply = send_request(&mut stream, &wire::Request::Outputs)?
        .map_err(NiriIpcError::RequestRejected)?;
    parse_displays(&reply)
}

/// The screens in a reply to `Outputs`, built-in first, then by connector.
fn parse_displays(reply: &serde_json::Value) -> Result<Vec<Display>, NiriIpcError> {
    let map = reply
        .get("Outputs")
        .ok_or_else(|| NiriIpcError::Protocol("no Outputs in the reply".to_owned()))?;
    let parsed: BTreeMap<String, wire::Output> =
        serde_json::from_value(map.clone()).map_err(|e| NiriIpcError::Protocol(e.to_string()))?;
    let mut displays: Vec<Display> = parsed
        .into_values()
        .map(wire::Output::into_display)
        .collect();
    displays.sort_by_key(|d| (!d.is_built_in(), d.name.clone()));
    Ok(displays)
}

/// Blocking worker draining queued [`NiriAction`]s onto short-lived niri
/// connections so the UI thread never waits on the compositor.
fn action_loop(
    socket_path: &Path,
    rx: &mpsc::Receiver<ActionMsg>,
    events: &EventSender<ShellEvent>,
    shutdown: &AtomicBool,
) {
    loop {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        match rx.recv() {
            Ok(ActionMsg::Run(NiriAction::ReadDisplays)) => match query_displays(socket_path) {
                Ok(displays) => {
                    let _ = events.send(ShellEvent::Displays(displays));
                }
                Err(err) => warn!(error = %err, "could not read niri outputs"),
            },
            Ok(ActionMsg::Run(NiriAction::ConfigureOutput { output, setup })) => {
                if let Err(err) = configure_output(socket_path, &output, setup) {
                    warn!(%output, error = %err, "niri did not set the screen up as asked");
                }
            }
            Ok(ActionMsg::Run(action)) => {
                if let Err(err) = dispatch_action(socket_path, &action) {
                    warn!(action = ?action, error = %err, "niri action dispatch failed");
                }
            }
            Ok(ActionMsg::Stop) | Err(_) => break,
        }
    }
}

fn dispatch_action(socket_path: &Path, action: &NiriAction) -> Result<(), NiriIpcError> {
    let stream = connect_stream(socket_path)?;
    let mut stream = BufReader::new(stream);
    for request in action.requests() {
        let reply = send_request(&mut stream, &request)?;
        reply.map_err(NiriIpcError::RequestRejected)?;
    }
    debug!(action = ?action, "dispatched niri action");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::time::Instant;
    use triton_engine::event_channel;

    const WORKSPACES: &str = "{\"WorkspacesChanged\":{\"workspaces\":[{\"id\":1,\"idx\":1,\
        \"name\":null,\"output\":\"eDP-1\",\"is_urgent\":false,\"is_active\":true,\
        \"is_focused\":true,\"active_window_id\":null}]}}";

    /// Answer one `EventStream` request on a connection from `listener`.
    fn accept(listener: &UnixListener) -> UnixStream {
        let (mut stream, _) = listener.accept().expect("accept client");
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut line = String::new();
        reader.read_line(&mut line).expect("read EventStream");
        stream
            .write_all(b"{\"Ok\":\"Handled\"}\n")
            .expect("write EventStream reply");
        stream
    }

    /// Wait until what `rx` has given is what `wanted` waits for.
    fn wait_for(
        rx: &triton_engine::EventReceiver<ShellEvent>,
        seen: &mut Vec<ShellEvent>,
        wanted: impl Fn(&[ShellEvent]) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            seen.extend(rx.drain());
            if wanted(seen) {
                return;
            }
            thread::yield_now();
        }
        panic!("never came; saw {seen:?}");
    }

    #[test]
    fn event_stream_clears_read_timeout_and_delivers_events_after_idle_pause() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let sock_path = dir.path().join("niri.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind mock socket");

        let (release_tx, release_rx) = mpsc::channel::<()>();
        let server = thread::spawn(move || {
            let mut stream = accept(&listener);
            // Wait for the test to look at the read timeout, then deliver an
            // event on the idle stream.
            release_rx.recv().expect("wait for release signal");
            writeln!(stream, "{WORKSPACES}").expect("write delayed event");
            // Keep the socket open until the client shuts it down.
            let mut line = String::new();
            let _ = BufReader::new(stream).read_line(&mut line);
        });

        let (tx, rx) = event_channel::<ShellEvent>();
        let ipc = NiriIpc::connect_to(&sock_path, tx).expect("connect_to succeeds");

        // The handshake must clear the 5 s read timeout before the stream is
        // read, or an idle stretch would end it.
        let deadline = Instant::now() + Duration::from_secs(5);
        let timeout = loop {
            let reading = ipc.events.reading.lock().expect("lock");
            if let Some(stream) = reading.as_ref() {
                break stream.read_timeout().expect("query read_timeout");
            }
            drop(reading);
            assert!(Instant::now() < deadline, "never connected");
            thread::yield_now();
        };
        assert_eq!(timeout, None);

        release_tx.send(()).expect("release delayed event");
        let mut seen = Vec::new();
        wait_for(&rx, &mut seen, |seen| {
            seen.iter()
                .any(|e| matches!(e, ShellEvent::WorkspacesUpdated(_)))
        });

        drop(ipc);
        server.join().expect("server thread exits cleanly");
    }

    #[test]
    fn a_screen_is_only_told_what_differs() {
        let live = crate::displays::fake()[0].setup;
        let names = |requests: Vec<wire::Request>| -> Vec<String> {
            requests
                .iter()
                .map(|r| match r {
                    wire::Request::Output { action, .. } => format!("{action:?}")
                        .split([' ', '{', '('])
                        .next()
                        .unwrap_or("")
                        .to_owned(),
                    other => format!("{other:?}"),
                })
                .collect()
        };
        assert!(configure("eDP-1", live, Some(live)).is_empty());
        let mut scaled = live;
        scaled.scale = 240;
        assert_eq!(names(configure("eDP-1", scaled, Some(live))), ["Scale"]);
        // Not known, or off before: everything.
        assert_eq!(configure("eDP-1", scaled, None).len(), 6);
        let off = Setup { on: false, ..live };
        assert_eq!(configure("eDP-1", scaled, Some(off)).len(), 6);
        assert_eq!(names(configure("eDP-1", off, Some(live))), ["Off"]);
        assert!(configure("eDP-1", off, Some(off)).is_empty());
    }

    #[test]
    fn a_stream_that_ends_is_followed_again_from_a_fresh_snapshot() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let sock_path = dir.path().join("niri.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind mock socket");
        let server = thread::spawn(move || {
            // niri drops a reader that falls behind.
            let mut first = accept(&listener);
            writeln!(first, "{WORKSPACES}").expect("write event");
            drop(first);
            let mut second = accept(&listener);
            writeln!(second, "{WORKSPACES}").expect("write event");
            let mut line = String::new();
            let _ = BufReader::new(second).read_line(&mut line);
        });

        let (tx, rx) = event_channel::<ShellEvent>();
        let ipc = NiriIpc::connect_to(&sock_path, tx).expect("connect_to succeeds");
        let mut seen = Vec::new();
        let workspaces_after_back = |seen: &[ShellEvent]| {
            seen.iter()
                .skip_while(|e| !matches!(e, ShellEvent::NiriBack))
                .any(|e| matches!(e, ShellEvent::WorkspacesUpdated(_)))
        };
        wait_for(&rx, &mut seen, workspaces_after_back);
        let workspaces = seen
            .iter()
            .filter(|e| matches!(e, ShellEvent::WorkspacesUpdated(_)))
            .count();
        // The same snapshot again is said again: the shell may have missed
        // anything in between.
        assert_eq!(workspaces, 2, "{seen:?}");
        let lost = seen.iter().position(|e| matches!(e, ShellEvent::NiriLost));
        let back = seen.iter().position(|e| matches!(e, ShellEvent::NiriBack));
        assert!(lost < back, "{seen:?}");

        drop(ipc);
        server.join().expect("server thread exits cleanly");
    }

    #[test]
    fn niri_not_there_at_first_is_waited_for() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let sock_path = dir.path().join("niri.sock");
        let (tx, rx) = event_channel::<ShellEvent>();
        let ipc = NiriIpc::connect_to(&sock_path, tx).expect("no niri is not an error");
        let mut seen = Vec::new();
        wait_for(&rx, &mut seen, |seen| {
            seen.iter().any(|e| matches!(e, ShellEvent::NiriLost))
        });

        let listener = UnixListener::bind(&sock_path).expect("bind mock socket");
        let server = thread::spawn(move || {
            let stream = accept(&listener);
            let mut line = String::new();
            let _ = BufReader::new(stream).read_line(&mut line);
        });
        wait_for(&rx, &mut seen, |seen| {
            seen.iter().any(|e| matches!(e, ShellEvent::NiriBack))
        });
        assert_eq!(
            seen.iter()
                .filter(|e| matches!(e, ShellEvent::NiriLost))
                .count(),
            1,
            "said once while it waits: {seen:?}"
        );
        drop(ipc);
        server.join().expect("server thread exits cleanly");
    }
}
