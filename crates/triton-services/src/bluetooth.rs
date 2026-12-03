//! `BlueZ`.

use std::collections::HashSet;
use zbus::Variant;

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;

use crate::bluetooth_agent::{self, Pairing};
use crate::dbus::{self, Changes, Objects};
use crate::model::{Bluetooth, BluetoothDevice, Command, DeviceKind, LinkState, Update};
use crate::model::{Event, Failure};
use crate::runtime::Sink;

const SERVICE: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";

fn kind(icon: Option<&str>) -> DeviceKind {
    match icon.unwrap_or_default() {
        "phone" => DeviceKind::Phone,
        "computer" => DeviceKind::Computer,
        "input-keyboard" => DeviceKind::Keyboard,
        "input-mouse" | "input-tablet" => DeviceKind::Mouse,
        "input-gaming" => DeviceKind::Gamepad,
        icon if icon.starts_with("audio") => DeviceKind::Audio,
        _ => DeviceKind::Other,
    }
}

/// The adapter path and the state it and its devices report.
/// Who is being connected now, and whose last attempt failed.
#[derive(Debug, Default)]
struct Attempts {
    connecting: HashSet<String>,
    failed: HashSet<String>,
}

fn parse(objects: &Objects, attempts: &Attempts) -> (Option<String>, Bluetooth) {
    let mut adapters: Vec<_> = objects
        .iter()
        .filter_map(|(path, interfaces)| Some((path.as_str(), interfaces.get(ADAPTER)?)))
        .collect();
    adapters.sort_by_key(|(path, _)| *path);
    let Some((adapter, props)) = adapters.first() else {
        return (None, Bluetooth::default());
    };
    let mut state = Bluetooth {
        present: true,
        powered: dbus::boolean(props, "Powered"),
        discovering: dbus::boolean(props, "Discovering"),
        devices: Vec::new(),
    };
    for (path, interfaces) in objects {
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
        // Scans turn up many anonymous radios; only named devices are listed.
        let Some(name) = dbus::string(device, "Name") else {
            continue;
        };
        let id = path.as_str().to_owned();
        let link = if dbus::boolean(device, "Connected") {
            LinkState::Connected
        } else if attempts.connecting.contains(&id) {
            LinkState::Connecting
        } else {
            LinkState::Idle
        };
        state.devices.push(BluetoothDevice {
            name: dbus::string(device, "Alias").unwrap_or(name),
            kind: kind(dbus::string(device, "Icon").as_deref()),
            paired: dbus::boolean(device, "Paired"),
            trusted: dbus::boolean(device, "Trusted"),
            state: link,
            battery: interfaces
                .get(BATTERY)
                .and_then(|b| dbus::byte(b, "Percentage")),
            address: dbus::string(device, "Address"),
            failed: link == LinkState::Idle && attempts.failed.contains(&id),
            id,
        });
    }
    state.sort();
    (Some((*adapter).to_owned()), state)
}

async fn read(conn: &Connection, attempts: &Attempts) -> (Option<String>, Bluetooth) {
    match dbus::managed_objects(conn, SERVICE, "/").await {
        Ok(objects) => parse(&objects, attempts),
        Err(err) => {
            debug!(%err, "BlueZ unavailable");
            (None, Bluetooth::default())
        }
    }
}

async fn device_call(conn: &Connection, device: &str, method: &str) -> zbus::Result<()> {
    conn.call_method(Some(SERVICE), device, Some(DEVICE), method, &())
        .await
        .map(drop)
}

/// Pair first if needed, trust so it reconnects by itself, then connect.
async fn connect(conn: &Connection, device: &str, paired: bool) -> zbus::Result<()> {
    if !paired {
        device_call(conn, device, "Pair").await?;
        dbus::set_property(
            conn,
            SERVICE,
            device,
            DEVICE,
            "Trusted",
            Variant::from(true),
        )
        .await?;
    }
    device_call(conn, device, "Connect").await
}

async fn run_command(conn: &Connection, adapter: &str, command: &Command) -> zbus::Result<()> {
    match command {
        Command::SetBluetooth(on) => {
            dbus::set_property(
                conn,
                SERVICE,
                adapter,
                ADAPTER,
                "Powered",
                Variant::from(*on),
            )
            .await
        }
        Command::SetDiscovery(on) => {
            let method = if *on {
                "StartDiscovery"
            } else {
                "StopDiscovery"
            };
            conn.call_method(Some(SERVICE), adapter, Some(ADAPTER), method, &())
                .await
                .map(drop)
        }
        Command::DisconnectDevice(device) => device_call(conn, device, "Disconnect").await,
        Command::TrustDevice(device, on) => {
            dbus::set_property(conn, SERVICE, device, DEVICE, "Trusted", Variant::from(*on)).await
        }
        // BlueZ unpairs it and drops what it kept.
        Command::ForgetDevice(device) => {
            let path = zbus::ObjectPath::try_from(device.as_str())?;
            conn.call_method(
                Some(SERVICE),
                adapter,
                Some(ADAPTER),
                "RemoveDevice",
                &(path,),
            )
            .await
            .map(drop)
        }
        _ => Ok(()),
    }
}

pub(crate) async fn run(
    conn: Connection,
    // Whether to answer for pairing, which only the shell does.
    pairs: bool,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut changes = match Changes::watch(&conn, SERVICE).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch BlueZ");
            return;
        }
    };
    let pairing = Pairing::new(sink.clone());
    if pairs && let Err(err) = bluetooth_agent::register(&conn, &pairing).await {
        debug!(%err, "no Bluetooth pairing agent");
    }
    let (done_tx, mut done_rx) = mpsc::channel::<(String, bool)>(8);
    let mut attempts = Attempts::default();
    let (mut adapter, mut state) = read(&conn, &attempts).await;
    sink.update(Update::Bluetooth(state.clone()));
    let mut back = false;

    loop {
        tokio::select! {
            alive = changes.next_with(|message| {
                back |= dbus::owner_changed(message).is_some_and(|(_, present)| present);
            }) => {
                if !alive {
                    return;
                }
                // What it was told before, it has forgotten.
                if std::mem::take(&mut back)
                    && pairs
                    && let Err(err) = bluetooth_agent::register(&conn, &pairing).await
                {
                    debug!(%err, "no Bluetooth pairing agent");
                }
            }
            command = commands.recv() => {
                match command {
                    None => return,
                    Some(Command::AuthRespond(serial, answer)) => {
                        pairing.respond(serial, Some(answer));
                    }
                    Some(Command::AuthCancel(serial)) => {
                        if let Some(device) = pairing.respond(serial, None)
                            && let Err(err) = device_call(&conn, &device, "CancelPairing").await
                        {
                            debug!(%err, "could not call the pairing off");
                        }
                    }
                    Some(Command::ConnectDevice(id)) => {
                        let paired = state.devices.iter().any(|d| d.id == id && d.paired);
                        attempts.connecting.insert(id.clone());
                        attempts.failed.remove(&id);
                        let name = state
                            .devices
                            .iter()
                            .find(|d| d.id == id)
                            .map_or_else(|| "the device".to_owned(), |d| d.name.clone());
                        let conn = conn.clone();
                        let done = done_tx.clone();
                        let failed = sink.clone();
                        tokio::spawn(async move {
                            let result = connect(&conn, &id, paired).await;
                            if let Err(err) = &result {
                                warn!(%err, "Bluetooth connect failed");
                                failed.event(Event::Failed(Failure::BluetoothConnect(name)));
                            }
                            let _ = done.send((id, result.is_ok())).await;
                        });
                    }
                    Some(command) => {
                        if let Some(ref adapter) = adapter
                            && let Err(err) = run_command(&conn, adapter, &command).await
                        {
                            warn!(%err, ?command, "BlueZ command failed");
                            // Discovery starts and stops with the page.
                            if !matches!(command, Command::SetDiscovery(_)) {
                                sink.event(Event::Failed(Failure::BluetoothSwitch));
                            }
                        }
                    }
                }
            }
            Some((id, ok)) = done_rx.recv() => {
                attempts.connecting.remove(&id);
                if !ok {
                    attempts.failed.insert(id.clone());
                }
                pairing.finished(&id);
            }
        }
        let (next_adapter, next) = read(&conn, &attempts).await;
        adapter = next_adapter;
        if next != state {
            state = next;
            sink.update(Update::Bluetooth(state.clone()));
        }
    }
}
