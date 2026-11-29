//! The tray against a stand-in background app.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unused_self,
    clippy::unwrap_used,
    clippy::needless_pass_by_value,
    clippy::used_underscore_binding
)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, TrayIcon};
use zbus::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant, interface};

type Log = Arc<Mutex<Vec<String>>>;

struct Item {
    status: &'static str,
    log: Log,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn id(&self) -> String {
        "backup".into()
    }
    #[zbus(property)]
    fn title(&self) -> String {
        "Backup".into()
    }
    #[zbus(property)]
    fn status(&self) -> String {
        self.status.into()
    }
    #[zbus(property)]
    fn icon_name(&self) -> String {
        "drive-harddisk".into()
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/menu").unwrap()
    }

    fn activate(&self, _x: i32, _y: i32) {
        self.log.lock().unwrap().push("activate".into());
    }
}

type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

fn owned(value: Variant<'_>) -> OwnedVariant {
    value.try_into_owned().unwrap()
}

fn line(id: i32, props: &[(&str, Variant<'static>)]) -> OwnedVariant {
    let props: HashMap<String, Variant<'static>> = props
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.try_clone().unwrap()))
        .collect();
    let children: Vec<Variant<'static>> = Vec::new();
    owned(Variant::from(zbus::Structure::from((id, props, children))))
}

struct Menu {
    log: Log,
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn get_layout(&self, _parent: i32, _depth: i32, _names: Vec<String>) -> (u32, Layout) {
        let children = vec![
            line(1, &[("label", Variant::from("_Open"))]),
            line(2, &[("type", Variant::from("separator"))]),
            line(
                3,
                &[
                    ("label", Variant::from("Pause")),
                    ("toggle-type", Variant::from("checkmark")),
                    ("toggle-state", Variant::from(1_i32)),
                ],
            ),
            line(4, &[("visible", Variant::from(false))]),
        ];
        (1, (0, HashMap::new(), children))
    }

    fn event(&self, id: i32, event: String, _data: OwnedVariant, _time: u32) {
        self.log.lock().unwrap().push(format!("{event} {id}"));
    }
}

async fn app(address: &str, log: Log) -> zbus::Result<Connection> {
    let conn = Builder::address(address).build().await?;
    let server = conn.object_server();
    server
        .at(
            "/StatusNotifierItem",
            Item {
                status: "Active",
                log: log.clone(),
            },
        )
        .await?;
    server.at("/menu", Menu { log }).await?;
    conn.call_method(
        Some("org.kde.StatusNotifierWatcher"),
        "/StatusNotifierWatcher",
        Some("org.kde.StatusNotifierWatcher"),
        "RegisterStatusNotifierItem",
        &("/StatusNotifierItem",),
    )
    .await?;
    Ok(conn)
}

#[test]
fn an_app_registers_shows_its_menu_and_leaves() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let (services, mut seen) = common::start(bus.config());
    seen.until("start", |s| s.session.log_out);
    // The watcher claims its name on its own task.
    let app = runtime.block_on(async {
        loop {
            match app(&bus.address, log.clone()).await {
                Ok(conn) => break conn,
                Err(_) => tokio::task::yield_now().await,
            }
        }
    });

    seen.until("the app", |s| !s.tray.is_empty());
    let item = seen.state.tray[0].clone();
    assert_eq!(item.title, "Backup");
    assert!(item.has_menu && !item.attention && !item.menu_only);
    assert!(matches!(&item.icon, TrayIcon::Named { name, .. } if name == "drive-harddisk"));

    services.send(Command::TrayActivate(item.id.clone()));
    eventually("activate", || {
        log.lock().unwrap().iter().any(|e| e == "activate")
    });

    services.send(Command::TrayOpenMenu(item.id.clone()));
    seen.until("the menu", |s| s.tray_menu.is_some());
    let menu = seen.state.tray_menu.clone().unwrap();
    assert_eq!(menu.entries.len(), 3, "the hidden line is left out");
    assert_eq!(menu.entries[0].label, "Open");
    assert!(menu.entries[1].separator);
    assert_eq!(menu.entries[2].checked, Some(true));

    services.send(Command::TrayClick(item.id.clone(), 3));
    eventually("the click", || {
        log.lock().unwrap().iter().any(|e| e == "clicked 3")
    });

    // A change of status reaches the shell.
    runtime.block_on(async {
        let iface = app
            .object_server()
            .interface::<_, Item>("/StatusNotifierItem")
            .await
            .unwrap();
        iface.get_mut().await.status = "NeedsAttention";
        let emitter: &SignalEmitter<'_> = iface.signal_emitter();
        app.emit_signal(
            None::<&str>,
            emitter.path(),
            "org.kde.StatusNotifierItem",
            "NewStatus",
            &("NeedsAttention",),
        )
        .await
        .unwrap();
    });
    seen.until("attention", |s| s.tray.first().is_some_and(|i| i.attention));

    runtime.block_on(app.close()).unwrap();
    seen.until("the app to leave", |s| {
        s.tray.is_empty() && s.tray_menu.is_none()
    });
}
