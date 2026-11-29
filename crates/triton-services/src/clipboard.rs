//! Clipboard history through `zwlr_data_control_manager_v1`: watch what is
//! copied, and offer old entries again.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};

use crate::history::{ClipContent, History};
use crate::keys::Keys;
use crate::model::{Command, Update};
use crate::runtime::Sink;
use crate::wire::{Failure, Wire};

/// Larger copies are left alone.
const LIMIT: u64 = 8 * 1024 * 1024;
/// A source that takes longer to hand its content over is given up on.
const PATIENCE: Duration = Duration::from_secs(5);
/// Offered by our own sources, so they are not taken for a new copy.
const OWN: &str = "application/x-triton-own";
/// Password managers mark secrets with this.
const SECRET_HINT: &str = "x-kde-passwordManagerHint";
const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];

/// The type to ask an offer for: files, else text, else a picture.
fn wanted(types: &[String]) -> Option<&str> {
    if types.iter().any(|t| t == OWN) {
        return None;
    }
    ["text/uri-list"]
        .into_iter()
        .chain(TEXT)
        .chain(["image/png"])
        .find_map(|want| types.iter().find(|t| *t == want))
        .map(String::as_str)
}

/// A selection being read.
struct Incoming {
    offer: ZwlrDataControlOfferV1,
    mime: String,
    sensitive: bool,
}

#[derive(Default)]
struct State {
    manager: Option<ZwlrDataControlManagerV1>,
    seat: Option<wl_seat::WlSeat>,
    device: Option<ZwlrDataControlDeviceV1>,
    /// The types each live offer announced.
    offers: HashMap<ObjectId, Vec<String>>,
    selected: Option<ZwlrDataControlOfferV1>,
    incoming: Option<Incoming>,
    keyboards: Option<ZwpVirtualKeyboardManagerV1>,
    keys: Option<Keys>,
}

impl State {
    fn bind_device(&mut self, queue: &QueueHandle<Self>) {
        if let (None, Some(manager), Some(seat)) = (&self.device, &self.manager, &self.seat) {
            self.device = Some(manager.get_data_device(seat, queue, ()));
        }
    }

    fn select(&mut self, offer: Option<ZwlrDataControlOfferV1>) {
        if let Some(old) = self.selected.take() {
            self.offers.remove(&old.id());
            old.destroy();
        }
        self.selected.clone_from(&offer);
        self.incoming = offer.and_then(|offer| {
            let types = self.offers.get(&offer.id())?;
            Some(Incoming {
                mime: wanted(types)?.to_owned(),
                sensitive: types.iter().any(|t| t == SECRET_HINT),
                offer,
            })
        });
    }

    /// Put `content` on the clipboard.
    fn offer(&self, content: ClipContent, sensitive: bool, queue: &QueueHandle<Self>) {
        let (Some(manager), Some(device)) = (&self.manager, &self.device) else {
            return;
        };
        let mimes: Vec<&str> = match &content {
            ClipContent::Text(_) => TEXT.to_vec(),
            ClipContent::Image { .. } => vec!["image/png"],
            ClipContent::Files(_) => vec!["text/uri-list", "text/plain;charset=utf-8"],
        };
        let source = manager.create_data_source(queue, content);
        for mime in mimes {
            source.offer(mime.to_owned());
        }
        source.offer(OWN.to_owned());
        if sensitive {
            source.offer(SECRET_HINT.to_owned());
        }
        device.set_selection(Some(&source));
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name, interface, ..
        } = event
        else {
            return;
        };
        if interface == wl_seat::WlSeat::interface().name && state.seat.is_none() {
            state.seat = Some(registry.bind(name, 1, queue, ()));
        } else if interface == ZwlrDataControlManagerV1::interface().name {
            state.manager = Some(registry.bind(name, 1, queue, ()));
        } else if interface == ZwpVirtualKeyboardManagerV1::interface().name {
            state.keyboards = Some(registry.bind(name, 1, queue, ()));
        }
        state.bind_device(queue);
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_device_v1::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            zwlr_data_control_device_v1::Event::Selection { id } => state.select(id),
            zwlr_data_control_device_v1::Event::Finished => {
                if let Some(device) = state.device.take() {
                    device.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: zwlr_data_control_offer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event
            && let Some(types) = state.offers.get_mut(&offer.id())
        {
            types.push(mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ClipContent> for State {
    fn event(
        _: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        content: &ClipContent,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { fd, .. } => send(content.clone(), fd),
            zwlr_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(State: ignore wl_seat::WlSeat);
wayland_client::delegate_noop!(State: ZwlrDataControlManagerV1);
wayland_client::delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
wayland_client::delegate_noop!(State: ZwpVirtualKeyboardV1);

/// Write `content` to whoever is pasting, off the services thread: they set
/// the pace.
fn send(content: ClipContent, fd: OwnedFd) {
    tokio::task::spawn_blocking(move || {
        let mut file = File::from(fd);
        let written = match &content {
            ClipContent::Text(text) => file.write_all(text.as_bytes()),
            ClipContent::Image { png, .. } => file.write_all(png),
            ClipContent::Files(files) => files.iter().try_for_each(|uri| write!(file, "{uri}\r\n")),
        };
        if let Err(err) = written {
            debug!(%err, "paste not taken");
        }
    });
}

/// Ask `incoming` for its content and read it in the background.
fn receive(incoming: Incoming, done: mpsc::Sender<(ClipContent, bool)>) -> io::Result<()> {
    let (reader, writer) = io::pipe()?;
    incoming
        .offer
        .receive(incoming.mime.clone(), writer.as_fd());
    // The request holds its own copy; ours must close for the end to be seen.
    drop(writer);
    let reader = pipe::Receiver::from_owned_fd(reader.into())?;
    tokio::spawn(async move {
        let mut bytes = Vec::new();
        let mut limited = reader.take(LIMIT + 1);
        let read = tokio::time::timeout(PATIENCE, limited.read_to_end(&mut bytes)).await;
        if !matches!(read, Ok(Ok(_))) || bytes.len() as u64 > LIMIT {
            warn!("copy too large or too slow to keep");
            return;
        }
        if let Some(content) = ClipContent::from_bytes(&incoming.mime, bytes) {
            let _ = done.send((content, incoming.sensitive)).await;
        }
    });
    Ok(())
}

pub(crate) async fn run(socket: PathBuf, commands: mpsc::Receiver<Command>, sink: Sink) {
    if let Err(err) = serve(&socket, commands, &sink).await {
        debug!(%err, "clipboard history unavailable");
    }
    sink.update(Update::Clipboard(None));
}

/// Until the next secret is due, or for ever without one.
async fn expiry(history: &History) {
    match history.next_expiry() {
        Some(due) => {
            let left = due.duration_since(SystemTime::now()).unwrap_or_default();
            tokio::time::sleep(left).await;
        }
        None => std::future::pending().await,
    }
}

async fn serve(
    socket: &Path,
    mut commands: mpsc::Receiver<Command>,
    sink: &Sink,
) -> Result<(), Failure> {
    let mut wire: Wire<State> = Wire::connect(socket)?;
    let handle = wire.handle();
    let mut state = State::default();
    let mut history = History::default();
    let (done, mut read) = mpsc::channel(8);
    let mut told = false;
    loop {
        wire.settle(&mut state)?;
        if let Some(incoming) = state.incoming.take() {
            receive(incoming, done.clone())?;
            wire.settle(&mut state)?;
        }
        if !told && state.device.is_some() {
            told = true;
            sink.update(Update::Clipboard(Some(Vec::new())));
        }
        let changed = tokio::select! {
            ready = wire.read() => { ready?; false }
            Some((content, sensitive)) = read.recv() => {
                history.push(content, sensitive, SystemTime::now());
                true
            }
            () = expiry(&history) => {
                history.expire(SystemTime::now());
                true
            }
            command = commands.recv() => match command {
                Some(Command::PasteKeys { terminal }) => {
                    state.paste_keys(terminal, &handle);
                    false
                }
                Some(command) => apply(&command, &mut history, &state, &handle),
                None => return Ok(()),
            },
        };
        if changed {
            sink.update(Update::Clipboard(Some(history.entries().to_vec())));
        }
    }
}

/// Returns whether the history changed.
fn apply(
    command: &Command,
    history: &mut History,
    state: &State,
    queue: &QueueHandle<State>,
) -> bool {
    let now = SystemTime::now();
    match command {
        Command::CopyClip(id) => {
            if let Some((content, sensitive)) = history.take_for_paste(*id, now) {
                state.offer(content, sensitive, queue);
            }
        }
        Command::CopyText(text) => {
            let content = ClipContent::Text(text.expose().into());
            history.push(content.clone(), false, now);
            state.offer(content, false, queue);
        }
        Command::PinClip(id, pinned) => history.pin(*id, *pinned),
        Command::DeleteClip(id) => history.delete(*id),
        Command::ClearClipboard => history.clear(),
        _ => return false,
    }
    true
}

impl State {
    /// Type Ctrl+V, or Ctrl+Shift+V, into whatever has the keyboard.
    fn paste_keys(&mut self, terminal: bool, queue: &QueueHandle<Self>) {
        if self.keys.is_none() {
            let (Some(manager), Some(seat)) = (&self.keyboards, &self.seat) else {
                debug!("no virtual keyboard to paste with");
                return;
            };
            match Keys::new(manager.create_virtual_keyboard(seat, queue, ())) {
                Ok(keys) => self.keys = Some(keys),
                Err(err) => warn!(%err, "no room for a keymap"),
            }
        }
        if let Some(keys) = &mut self.keys {
            keys.paste(terminal);
        }
    }
}
