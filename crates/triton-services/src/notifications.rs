//! The `org.freedesktop.Notifications` server.
//!
//! It only speaks the protocol. What gets a toast, how long it stays and what
//! history keeps is the shell's policy; the shell reports back what the user
//! did so the matching signals can be emitted.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedVariant, interface};

use crate::dbus;
use crate::model::Event;
use crate::model::{
    CloseReason, Command, Notification, NotificationImage, NotificationTimeout, Urgency,
};
use crate::runtime::Sink;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Limits that keep a misbehaving client from bloating the shell.
const MAX_SUMMARY: usize = 256;
const MAX_BODY: usize = 4096;
const MAX_ACTIONS: usize = 8;
/// Larger raw images are dropped rather than kept in memory.
const MAX_IMAGE_SIDE: i32 = 1024;
/// What is kept of it: twice the largest size one is shown at.
const KEPT_IMAGE_SIDE: usize = 128;

/// Hint names, newest spelling first.
const IMAGE_DATA: [&str; 3] = ["image-data", "image_data", "icon_data"];
const IMAGE_PATH: [&str; 2] = ["image-path", "image_path"];

/// `(width, height, rowstride, has_alpha, bits_per_sample, channels, data)`.
type RawImage = (i32, i32, i32, bool, i32, i32, Vec<u8>);

fn truncate(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

/// Bodies may carry markup we do not advertise; show their text.
pub(crate) fn plain_text(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find(['<', '&']) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if rest.starts_with('<') {
            // Only a plausible tag is stripped, so "a < b" survives.
            let tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
            if let Some(end) = rest.find('>').filter(|_| tag) {
                if rest[..end].starts_with("<br") {
                    out.push('\n');
                }
                rest = &rest[end + 1..];
            } else {
                out.push('<');
                rest = &rest[1..];
            }
        } else {
            let entity = [
                ("&amp;", '&'),
                ("&lt;", '<'),
                ("&gt;", '>'),
                ("&quot;", '"'),
                ("&apos;", '\''),
            ]
            .into_iter()
            .find(|(name, _)| rest.starts_with(name));
            let (consumed, ch) = entity.map_or((1, '&'), |(name, ch)| (name.len(), ch));
            out.push(ch);
            rest = &rest[consumed..];
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

fn raw_image(value: &OwnedVariant) -> Option<NotificationImage> {
    let raw = RawImage::try_from(value.try_clone().ok()?).ok()?;
    let (width, height, stride, has_alpha, bits, channels, data) = raw;
    let valid = (1..=MAX_IMAGE_SIDE).contains(&width)
        && (1..=MAX_IMAGE_SIDE).contains(&height)
        && bits == 8
        && channels == if has_alpha { 4 } else { 3 }
        && stride >= width * channels;
    if !valid {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let (stride, channels) = (stride as usize, channels as usize);
    // The last row may omit the stride padding.
    if data.len() < stride * (height - 1) + width * channels {
        return None;
    }
    // Every `step`th pixel: a history of full images would be hundreds of MB.
    let step = width.max(height).div_ceil(KEPT_IMAGE_SIDE);
    let (kept_width, kept_height) = (width.div_ceil(step), height.div_ceil(step));
    let mut rgba = Vec::with_capacity(kept_width * kept_height * 4);
    for row in (0..height).step_by(step) {
        let line = &data[row * stride..row * stride + width * channels];
        for pixel in line.chunks_exact(channels).step_by(step) {
            rgba.extend_from_slice(&pixel[..3]);
            rgba.push(if channels == 4 { pixel[3] } else { 255 });
        }
    }
    Some(NotificationImage::Pixels {
        width: kept_width as u32,
        height: kept_height as u32,
        rgba: Arc::from(rgba),
    })
}

fn hint_str(hints: &HashMap<String, OwnedVariant>, name: &str) -> Option<String> {
    hints
        .get(name)
        .and_then(|v| v.downcast_ref::<&str>().ok())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn hint_bool(hints: &HashMap<String, OwnedVariant>, name: &str) -> bool {
    hints
        .get(name)
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(false)
}

fn image(hints: &HashMap<String, OwnedVariant>) -> Option<NotificationImage> {
    if let Some(pixels) = IMAGE_DATA
        .iter()
        .find_map(|name| hints.get(*name).and_then(raw_image))
    {
        return Some(pixels);
    }
    let path = IMAGE_PATH.iter().find_map(|name| hint_str(hints, name))?;
    Some(NotificationImage::Named(
        path.strip_prefix("file://").unwrap_or(&path).to_owned(),
    ))
}

/// Everything `Notify` received, turned into plain data.
#[derive(Debug)]
struct Request {
    app_name: String,
    app_icon: String,
    summary: String,
    body: String,
    actions: Vec<String>,
    hints: HashMap<String, OwnedVariant>,
    expire_timeout: i32,
}

fn notification(id: u32, request: Request) -> Notification {
    let hints = &request.hints;
    let urgency = match hints
        .get("urgency")
        .and_then(|v| v.downcast_ref::<u8>().ok())
    {
        Some(0) => Urgency::Low,
        Some(2) => Urgency::Critical,
        _ => Urgency::Normal,
    };
    let mut default_action = false;
    let mut reply = None;
    let mut actions = Vec::new();
    for [key, label] in request.actions.as_chunks::<2>().0 {
        match key.as_str() {
            "default" => default_action = true,
            "inline-reply" => {
                reply = Some(
                    hint_str(hints, "x-kde-reply-placeholder-text")
                        .unwrap_or_else(|| label.clone()),
                );
            }
            _ if actions.len() < MAX_ACTIONS => {
                actions.push((key.clone(), label.clone()));
            }
            _ => {}
        }
    }
    let progress = hints
        .get("value")
        .and_then(|v| v.downcast_ref::<i32>().ok())
        .map(|v| v.clamp(0, 100) as u8);
    Notification {
        id,
        app_name: truncate(request.app_name, MAX_SUMMARY),
        app_icon: (!request.app_icon.is_empty()).then_some(request.app_icon),
        desktop_entry: hint_str(hints, "desktop-entry"),
        summary: truncate(plain_text(&request.summary), MAX_SUMMARY),
        body: truncate(plain_text(&request.body), MAX_BODY),
        actions,
        default_action,
        reply_placeholder: reply,
        urgency,
        timeout: match request.expire_timeout {
            0 => NotificationTimeout::Never,
            ms if ms > 0 => NotificationTimeout::Millis(ms.unsigned_abs()),
            _ => NotificationTimeout::Default,
        },
        image: image(hints),
        progress,
        transient: hint_bool(hints, "transient"),
        resident: hint_bool(hints, "resident"),
        category: hint_str(hints, "category"),
    }
}

struct Server {
    sink: Sink,
    next_id: AtomicU32,
    open: Arc<std::sync::Mutex<HashSet<u32>>>,
}

impl Server {
    fn open(&self) -> std::sync::MutexGuard<'_, HashSet<u32>> {
        // A poisoned set is still a usable set.
        self.open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `replaces` while that notification is open; otherwise a new id, as
    /// the specification says.
    fn allocate(&self, replaces: u32) -> u32 {
        if replaces != 0 && self.open().contains(&replaces) {
            return replaces;
        }
        loop {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            if id != 0 && !self.open().contains(&id) {
                return id;
            }
        }
    }
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(
        clippy::too_many_arguments,
        reason = "the signature is fixed by the notification specification"
    )]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> u32 {
        let id = self.allocate(replaces_id);
        self.open().insert(id);
        let request = Request {
            app_name,
            app_icon,
            summary,
            body,
            actions,
            hints,
            expire_timeout,
        };
        self.sink
            .event(Event::Notified(Box::new(notification(id, request))));
        id
    }

    async fn close_notification(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        if self.open().remove(&id) {
            self.sink.event(Event::NotificationWithdrawn(id));
            Self::notification_closed(&emitter, id, CloseReason::Closed.code()).await?;
        }
        Ok(())
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec![
            "actions",
            "body",
            "icon-static",
            "inline-reply",
            "persistence",
        ]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("Triton", "Triton", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        activation_token: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_replied(
        emitter: &SignalEmitter<'_>,
        id: u32,
        text: &str,
    ) -> zbus::Result<()>;
}

async fn signal(
    emitter: &SignalEmitter<'_>,
    open: &std::sync::Mutex<HashSet<u32>>,
    command: Command,
) -> zbus::Result<()> {
    let was_open = |id: u32, remove: bool| {
        let mut set = open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if remove {
            set.remove(&id)
        } else {
            set.contains(&id)
        }
    };
    match command {
        Command::CloseNotification(id, reason) if was_open(id, true) => {
            Server::notification_closed(emitter, id, reason.code()).await
        }
        Command::ActivationToken(id, token) if was_open(id, false) => {
            Server::activation_token(emitter, id, &token).await
        }
        Command::InvokeAction(id, key) if was_open(id, false) => {
            Server::action_invoked(emitter, id, &key).await
        }
        Command::ReplyToNotification(id, text) if was_open(id, false) => {
            Server::notification_replied(emitter, id, &text).await
        }
        _ => Ok(()),
    }
}

async fn serve(
    conn: &Connection,
    sink: Sink,
    open: Arc<std::sync::Mutex<HashSet<u32>>>,
) -> zbus::Result<()> {
    let server = Server {
        sink,
        next_id: AtomicU32::new(1),
        open,
    };
    conn.object_server().at(PATH, server).await?;
    dbus::claim(conn, NAME).await
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let open = Arc::default();
    if let Err(err) = serve(&conn, sink, Arc::clone(&open)).await {
        warn!(%err, "cannot be the notification server; is another daemon running?");
        return;
    }
    let emitter = match SignalEmitter::new(&conn, PATH) {
        Ok(emitter) => emitter,
        Err(err) => {
            warn!(%err, "cannot emit notification signals");
            return;
        }
    };
    while let Some(command) = commands.recv().await {
        if let Err(err) = signal(&emitter, &open, command).await {
            debug!(%err, "notification signal failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_reduced_to_text() {
        assert_eq!(plain_text("<b>Hi</b> &amp; <a href=x>bye</a>"), "Hi & bye");
        assert_eq!(plain_text("a < b && c > d"), "a < b && c > d");
        assert_eq!(plain_text("one<br/>two"), "one\ntwo");
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let cut = truncate("é".repeat(10), 5);
        assert_eq!(cut, "éé…");
    }
}
