//! Background apps: the `StatusNotifierWatcher` they register with, the items
//! themselves and their `DBusMenu` menus.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::{SelectAll, select_all};
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant, interface, message};

use crate::dbus::{self, Props};
use crate::model::{Command, NotificationImage, TrayEntry, TrayIcon, TrayItem, TrayMenu, Update};
use crate::model::{Event, Failure};
use crate::runtime::Sink;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";

/// Longest an app is waited for.
const PATIENCE: Duration = Duration::from_secs(2);
/// Limits that keep a misbehaving app from bloating the shell.
const MAX_ITEMS: usize = 32;
const MAX_ENTRIES: usize = 200;
const MAX_DEPTH: usize = 6;
const MAX_LABEL: usize = 160;
const MAX_ICON_SIDE: i32 = 256;
/// The smallest pixmap that still looks right on a large tile.
const WANTED_ICON_SIDE: i32 = 48;

/// Where an item answers.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Address {
    name: String,
    path: String,
}

impl Address {
    fn id(&self) -> String {
        format!("{}{}", self.name, self.path)
    }
}

type Registry = Arc<Mutex<Vec<Address>>>;

fn lock(registry: &Registry) -> MutexGuard<'_, Vec<Address>> {
    // A poisoned list is still a usable list.
    registry.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Watcher {
    items: Registry,
    /// One pending "look again" is enough: the refresh reads every item.
    registered: mpsc::Sender<()>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        // Either a bus name, or the object path on the caller's connection.
        let address = if service.starts_with('/') {
            let Some(sender) = header.sender() else {
                return Err(zbus::fdo::Error::Failed("no sender".to_owned()));
            };
            Address {
                name: sender.to_string(),
                path: service,
            }
        } else {
            Address {
                name: service,
                path: ITEM_PATH.to_owned(),
            }
        };
        let id = address.id();
        {
            let mut items = lock(&self.items);
            if items.len() >= MAX_ITEMS {
                return Err(zbus::fdo::Error::LimitsExceeded("tray is full".to_owned()));
            }
            if !items.contains(&address) {
                items.push(address);
            }
        }
        let _ = self.registered.try_send(());
        Self::status_notifier_item_registered(&emitter, &id).await?;
        Ok(())
    }

    fn register_status_notifier_host(&self, service: &str) {
        debug!(service, "another tray host registered");
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        lock(&self.items).iter().map(Address::id).collect()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;
}

/// `(width, height, ARGB32 in network byte order)`.
type Pixmap = (i32, i32, Vec<u8>);

/// The smallest pixmap that is large enough, else the largest, as RGBA.
fn pick_pixmap(pixmaps: Vec<Pixmap>) -> Option<NotificationImage> {
    let (width, height, argb) = pixmaps
        .into_iter()
        .filter(|(w, h, data)| {
            let side = 1..=MAX_ICON_SIDE;
            side.contains(w) && side.contains(h) && data.len() == (*w * *h * 4) as usize
        })
        .min_by_key(|(w, _, _)| {
            if *w >= WANTED_ICON_SIDE {
                (0, *w)
            } else {
                (1, -*w)
            }
        })?;
    let (pixels, _) = argb.as_chunks::<4>();
    let rgba: Vec<u8> = pixels
        .iter()
        .flat_map(|&[a, r, g, b]| [r, g, b, a])
        .collect();
    Some(NotificationImage::Pixels {
        width: width.unsigned_abs(),
        height: height.unsigned_abs(),
        rgba: rgba.into(),
    })
}

fn icon(props: &Props, name: &str, pixmap: &str) -> TrayIcon {
    if let Some(name) = dbus::string(props, name).filter(|n| !n.is_empty()) {
        return TrayIcon::Named {
            name,
            theme_path: dbus::string(props, "IconThemePath").filter(|p| !p.is_empty()),
        };
    }
    props
        .get(pixmap)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<Pixmap>::try_from(v).ok())
        .and_then(pick_pixmap)
        .map_or(TrayIcon::None, TrayIcon::Pixels)
}

fn tooltip_title(props: &Props) -> Option<String> {
    type ToolTip = (String, Vec<Pixmap>, String, String);
    let value = props.get("ToolTip")?.try_clone().ok()?;
    ToolTip::try_from(value).ok().map(|(_, _, title, _)| title)
}

fn menu_path(props: &Props) -> Option<String> {
    // Items without a menu say `/` or point at a placeholder.
    dbus::object_path(props, "Menu").filter(|p| p != "/NO_DBUSMENU")
}

fn clip(mut text: String) -> String {
    if let Some((at, _)) = text.char_indices().nth(MAX_LABEL) {
        text.truncate(at);
    }
    text
}

/// An item as the shell shows it; `None` while it asks to stay hidden.
fn item(address: &Address, props: &Props) -> Option<TrayItem> {
    let status = dbus::string(props, "Status").unwrap_or_default();
    if status == "Passive" {
        return None;
    }
    let attention = status == "NeedsAttention";
    let title = [
        dbus::string(props, "Title"),
        tooltip_title(props),
        dbus::string(props, "Id"),
    ]
    .into_iter()
    .flatten()
    .find(|t| !t.trim().is_empty())
    .unwrap_or_else(|| "App".to_owned());
    let mut shown = TrayIcon::None;
    if attention {
        shown = icon(props, "AttentionIconName", "AttentionIconPixmap");
    }
    if shown == TrayIcon::None {
        shown = icon(props, "IconName", "IconPixmap");
    }
    Some(TrayItem {
        id: address.id(),
        title: clip(title),
        icon: shown,
        attention,
        menu_only: dbus::boolean(props, "ItemIsMenu"),
        has_menu: menu_path(props).is_some(),
    })
}

async fn patiently<T>(future: impl Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    tokio::time::timeout(PATIENCE, future)
        .await
        .unwrap_or_else(|_| Err(zbus::Error::Failure("the app did not answer".to_owned())))
}

async fn props(conn: &Connection, address: &Address) -> zbus::Result<Props> {
    patiently(dbus::get_all(conn, &address.name, &address.path, ITEM)).await
}

/// One item as last read, and who answers for it.
#[derive(Debug)]
struct Read {
    /// The unique name its signals come from.
    owner: String,
    /// `None` while hidden or unreadable.
    item: Option<TrayItem>,
}

async fn read_item(conn: &Connection, address: &Address) -> Read {
    let owner = if address.name.starts_with(':') {
        address.name.clone()
    } else {
        let owner: zbus::Result<String> = dbus::call(
            conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetNameOwner",
            &(address.name.as_str(),),
        )
        .await;
        owner.unwrap_or_else(|_| address.name.clone())
    };
    let item = match props(conn, address).await {
        Ok(props) => item(address, &props),
        Err(err) => {
            debug!(%err, item = %address.id(), "tray item unreadable");
            None
        }
    };
    Read { owner, item }
}

/// `(id, properties, children)`, each child being the same shape in a variant.
type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// Drop the `_` that marks a mnemonic; `__` is a real underscore.
fn label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '_' {
            out.push(c);
        } else if chars.next_if_eq(&'_').is_some() {
            out.push('_');
        }
    }
    clip(out)
}

fn entries(children: &[OwnedVariant], depth: usize, left: &mut usize) -> Vec<TrayEntry> {
    let mut out = Vec::new();
    for child in children {
        if *left == 0 {
            break;
        }
        let Some((id, props, below)) = child
            .try_clone()
            .ok()
            .and_then(|v| Layout::try_from(v).ok())
        else {
            continue;
        };
        let visible = props
            .get("visible")
            .and_then(|v| v.downcast_ref::<bool>().ok())
            .unwrap_or(true);
        if !visible {
            continue;
        }
        *left -= 1;
        let enabled = props
            .get("enabled")
            .and_then(|v| v.downcast_ref::<bool>().ok())
            .unwrap_or(true);
        let toggles = dbus::string(&props, "toggle-type").is_some_and(|t| !t.is_empty());
        let on = props
            .get("toggle-state")
            .and_then(|v| v.downcast_ref::<i32>().ok())
            == Some(1);
        let submenu = dbus::string(&props, "children-display").as_deref() == Some("submenu");
        out.push(TrayEntry {
            id,
            label: label(&dbus::string(&props, "label").unwrap_or_default()),
            enabled,
            separator: dbus::string(&props, "type").as_deref() == Some("separator"),
            checked: toggles.then_some(on),
            submenu,
            children: if depth < MAX_DEPTH {
                entries(&below, depth + 1, left)
            } else {
                Vec::new()
            },
        });
    }
    out
}

/// The menu object of one item.
#[derive(Debug, Clone)]
struct OpenMenu {
    item: Address,
    path: String,
}

impl OpenMenu {
    async fn find(conn: &Connection, items: &Registry, id: &str) -> Option<Self> {
        let item = lock(items).iter().find(|a| a.id() == id).cloned()?;
        let path = menu_path(&props(conn, &item).await.ok()?)?;
        Some(Self { item, path })
    }

    /// Let the app fill in a lazily built menu. Many do not implement it.
    async fn about_to_show(&self, conn: &Connection, id: i32) {
        let asked = patiently(dbus::call::<_, bool>(
            conn,
            &self.item.name,
            &self.path,
            MENU,
            "AboutToShow",
            &(id,),
        ))
        .await;
        if let Err(err) = asked {
            debug!(%err, "menu has no AboutToShow");
        }
    }

    async fn read(&self, conn: &Connection) -> zbus::Result<TrayMenu> {
        let everything: [&str; 0] = [];
        let (_revision, root): (u32, Layout) = patiently(dbus::call(
            conn,
            &self.item.name,
            &self.path,
            MENU,
            "GetLayout",
            &(0_i32, -1_i32, &everything[..]),
        ))
        .await?;
        let mut left = MAX_ENTRIES;
        Ok(TrayMenu {
            item: self.item.id(),
            entries: entries(&root.2, 0, &mut left),
        })
    }

    async fn click(&self, conn: &Connection, id: i32) -> zbus::Result<()> {
        patiently(async {
            conn.call_method(
                Some(self.item.name.as_str()),
                self.path.as_str(),
                Some(MENU),
                "Event",
                &(id, "clicked", Variant::from(0_i32), 0_u32),
            )
            .await
            .map(drop)
        })
        .await
    }
}

async fn call_item(
    conn: &Connection,
    items: &Registry,
    id: &str,
    method: &str,
) -> zbus::Result<()> {
    let Some(address) = lock(items).iter().find(|a| a.id() == id).cloned() else {
        return Ok(());
    };
    patiently(async {
        conn.call_method(
            Some(address.name.as_str()),
            address.path.as_str(),
            Some(ITEM),
            method,
            // Where the click was; there is no screen position to give.
            &(0_i32, 0_i32),
        )
        .await
        .map(drop)
    })
    .await
}

struct Tray {
    conn: Connection,
    items: Registry,
    /// Each item as last read, by id.
    read: HashMap<String, Read>,
    open: Option<OpenMenu>,
    sink: Sink,
    shown: Vec<TrayItem>,
    menu: Option<TrayMenu>,
}

impl Tray {
    /// Read the items that are new, and those `owners` say changed.
    async fn reread(&mut self, owners: &HashSet<String>) {
        let addresses = lock(&self.items).clone();
        self.read
            .retain(|id, _| addresses.iter().any(|a| a.id() == *id));
        for address in addresses {
            let id = address.id();
            let stale = self
                .read
                .get(&id)
                .is_none_or(|read| owners.contains(&read.owner));
            if stale {
                let read = read_item(&self.conn, &address).await;
                self.read.insert(id, read);
            }
        }
        self.publish();
    }

    fn publish(&mut self) {
        let shown: Vec<TrayItem> = lock(&self.items)
            .iter()
            .filter_map(|a| self.read.get(&a.id())?.item.clone())
            .collect();
        if shown != self.shown {
            self.shown.clone_from(&shown);
            self.sink.update(Update::Tray(shown));
        }
    }

    /// Whether the open menu belongs to one of `owners`.
    fn menu_of(&self, owners: &HashSet<String>) -> bool {
        self.open
            .as_ref()
            .and_then(|open| self.read.get(&open.item.id()))
            .is_some_and(|read| owners.contains(&read.owner))
    }

    async fn refresh_menu(&mut self) {
        let menu = match &self.open {
            Some(open) if self.shown.iter().any(|i| i.id == open.item.id()) => open
                .read(&self.conn)
                .await
                .inspect_err(|err| debug!(%err, "cannot read the menu"))
                .ok(),
            _ => None,
        };
        if menu != self.menu {
            self.menu.clone_from(&menu);
            self.sink.update(Update::TrayMenu(menu));
        }
    }

    async fn command(&mut self, command: Command) {
        let conn = self.conn.clone();
        let result = match command {
            Command::TrayActivate(id) => call_item(&conn, &self.items, &id, "Activate").await,
            Command::TraySecondary(id) => {
                call_item(&conn, &self.items, &id, "SecondaryActivate").await
            }
            Command::TrayOpenMenu(id) => {
                self.open = OpenMenu::find(&conn, &self.items, &id).await;
                if let Some(open) = &self.open {
                    open.about_to_show(&conn, 0).await;
                }
                self.refresh_menu().await;
                Ok(())
            }
            Command::TrayOpenSubmenu(item, id) => {
                if let Some(open) = self.open.as_ref().filter(|o| o.item.id() == item) {
                    open.about_to_show(&conn, id).await;
                    self.refresh_menu().await;
                }
                Ok(())
            }
            Command::TrayCloseMenu => {
                self.open = None;
                self.refresh_menu().await;
                Ok(())
            }
            Command::TrayClick(item, id) => {
                match self.open.as_ref().filter(|o| o.item.id() == item) {
                    Some(open) => open.click(&conn, id).await,
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        };
        if let Err(err) = result {
            warn!(%err, "tray command failed");
            self.sink.event(Event::Failed(Failure::Tray));
        }
    }

    /// Forget the items of a connection that left the bus.
    async fn forget(&self, name: &str) {
        let gone: Vec<String> = {
            let mut items = lock(&self.items);
            let gone = items
                .iter()
                .filter(|a| a.name == name)
                .map(Address::id)
                .collect();
            items.retain(|a| a.name != name);
            gone
        };
        if gone.is_empty() {
            return;
        }
        let Ok(emitter) = SignalEmitter::new(&self.conn, WATCHER_PATH) else {
            return;
        };
        for id in gone {
            if let Err(err) = Watcher::status_notifier_item_unregistered(&emitter, &id).await {
                debug!(%err, "cannot announce a departed tray item");
            }
        }
    }
}

/// Signals from items and menus, and names leaving the bus.
async fn signals(conn: &Connection) -> zbus::Result<SelectAll<MessageStream>> {
    let from = |interface: &'static str| {
        MatchRule::builder()
            .msg_type(message::Type::Signal)
            .interface(interface)
            .build()
    };
    // Only names leaving: every short-lived client comes and goes.
    let owners = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(2, "")
        .build()?;
    Ok(select_all([
        MessageStream::for_match_rule(from(ITEM)?, conn, None).await?,
        MessageStream::for_match_rule(from(MENU)?, conn, None).await?,
        MessageStream::for_match_rule(owners, conn, None).await?,
    ]))
}

/// The name that vanished, if that is what the message says.
fn departed(message: &zbus::Message) -> Option<String> {
    dbus::owner_changed(message).and_then(|(name, present)| (!present).then_some(name))
}

async fn serve(conn: &Connection, watcher: Watcher) -> zbus::Result<()> {
    conn.object_server().at(WATCHER_PATH, watcher).await?;
    dbus::claim(conn, WATCHER).await
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let items = Registry::default();
    let (registered, mut arrivals) = mpsc::channel(1);
    let mut changes = match signals(&conn).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch background apps");
            return;
        }
    };
    let watcher = Watcher {
        items: Arc::clone(&items),
        registered,
    };
    if let Err(err) = serve(&conn, watcher).await {
        warn!(%err, "cannot be the tray; is another one running?");
        return;
    }
    let mut tray = Tray {
        conn,
        items,
        read: HashMap::new(),
        open: None,
        sink,
        shown: Vec::new(),
        menu: None,
    };
    loop {
        tokio::select! {
            Some(()) = arrivals.recv() => tray.reread(&HashSet::new()).await,
            message = changes.next() => {
                let Some(message) = message else {
                    return;
                };
                // Take the whole burst before reading anything back: an icon
                // that blinks costs a read of that item, not of every one.
                let mut gone = Vec::new();
                let mut items = HashSet::new();
                let mut menus = HashSet::new();
                let mut note = |message: zbus::Result<zbus::Message>| {
                    let Ok(message) = message else {
                        return;
                    };
                    if let Some(name) = departed(&message) {
                        gone.push(name);
                        return;
                    }
                    let header = message.header();
                    let Some(sender) = header.sender().map(ToString::to_string) else {
                        return;
                    };
                    match header.interface().map(|i| i.as_str()) {
                        Some(ITEM) => items.insert(sender),
                        Some(MENU) => menus.insert(sender),
                        _ => false,
                    };
                };
                note(message);
                dbus::settle(&mut changes, note).await;
                let mut left = false;
                for name in gone {
                    let known = lock(&tray.items).iter().any(|a| a.name == name);
                    if known {
                        tray.forget(&name).await;
                        left = true;
                    }
                }
                if left || !items.is_empty() {
                    tray.reread(&items).await;
                }
                if left || tray.menu_of(&menus) || tray.menu_of(&items) {
                    tray.refresh_menu().await;
                }
            }
            command = commands.recv() => {
                let Some(command) = command else {
                    return;
                };
                tray.command(command).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnemonics_are_dropped_from_labels() {
        assert_eq!(label("_Quit"), "Quit");
        assert_eq!(label("my__file _name"), "my_file name");
    }

    #[test]
    fn the_smallest_large_enough_pixmap_is_used_as_rgba() {
        let pixmap = |side: i32| (side, side, [255, 1, 2, 3].repeat((side * side) as usize));
        let picked = pick_pixmap(vec![pixmap(16), pixmap(128), pixmap(64)]);
        let Some(NotificationImage::Pixels { width, rgba, .. }) = picked else {
            panic!("no pixmap");
        };
        assert_eq!((width, &rgba[..4]), (64, &[1, 2, 3, 255][..]));
        assert!(pick_pixmap(vec![(8, 8, vec![0; 4])]).is_none());
    }
}
