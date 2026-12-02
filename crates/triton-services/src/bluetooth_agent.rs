//! The `BlueZ` pairing agent: codes to type, show or compare while a device
//! pairs, put to the user through the shell's prompt.

// zbus names every parameter it is handed, and its macro reads the unused ones.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::oneshot;
use zbus::message::Header;
use zbus::{Connection, DBusError, ObjectPath, OwnedObjectPath, interface};

use crate::dbus;
use crate::model::{Asker, AuthRequest, PromptId, PromptKind, Secret, Update};
use crate::runtime::Sink;

const SERVICE: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";
const AGENT_PATH: &str = "/org/triton/bluez_agent";

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

/// The prompt on screen.
struct Current {
    serial: PromptId,
    device: String,
    /// Who is waiting for an answer; nobody while a code is only shown.
    answer: Option<oneshot::Sender<Option<Secret>>>,
}

/// The one prompt, shared by the agent and the Bluetooth client.
#[derive(Clone)]
pub(crate) struct Pairing {
    sink: Sink,
    current: Arc<Mutex<Option<Current>>>,
    serial: Arc<AtomicU64>,
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

fn passkey(number: u32) -> String {
    format!("{number:06}")
}

impl Pairing {
    pub(crate) fn new(sink: Sink) -> Self {
        Self {
            sink,
            current: Arc::default(),
            serial: Arc::default(),
        }
    }

    fn next(&self) -> PromptId {
        PromptId {
            asker: Asker::Bluetooth,
            serial: self.serial.fetch_add(1, Ordering::Relaxed),
        }
    }

    fn show(&self, serial: PromptId, kind: PromptKind, message: String, info: Option<String>) {
        self.sink.update(Update::BluetoothAuth(Some(AuthRequest {
            id: serial,
            kind,
            action_id: String::new(),
            title: None,
            message,
            user: String::new(),
            prompt: "PIN".to_owned(),
            echo: true,
            info,
            error: None,
            failures: 0,
            busy: false,
        })));
    }

    fn clear(&self) {
        // Dropping a waiting sender ends its wait.
        if lock(&self.current).take().is_some() {
            self.sink.update(Update::BluetoothAuth(None));
        }
    }

    /// Pairing with `device` is over, one way or the other.
    pub(crate) fn finished(&self, device: &str) {
        let ours = lock(&self.current)
            .as_ref()
            .is_some_and(|c| c.device == device);
        if ours {
            self.clear();
        }
    }

    /// The user's answer, `None` to refuse. Returns the device whose pairing
    /// has to be called off, when nothing was waiting to hear it.
    pub(crate) fn respond(&self, serial: PromptId, answer: Option<Secret>) -> Option<String> {
        let held = {
            let mut current = lock(&self.current);
            current.as_ref().filter(|c| c.serial == serial)?;
            current.take()?
        };
        self.sink.update(Update::BluetoothAuth(None));
        match held.answer {
            Some(waiting) => {
                let _ = waiting.send(answer);
                None
            }
            None => answer.is_none().then_some(held.device),
        }
    }

    async fn ask(
        &self,
        device: &str,
        kind: PromptKind,
        message: String,
    ) -> Result<Secret, AgentError> {
        let (answer, answered) = oneshot::channel();
        let serial = self.next();
        *lock(&self.current) = Some(Current {
            serial,
            device: device.to_owned(),
            answer: Some(answer),
        });
        self.show(serial, kind, message, None);
        match answered.await {
            Ok(Some(answer)) => Ok(answer),
            Ok(None) => Err(AgentError::Rejected("refused".to_owned())),
            Err(_) => Err(AgentError::Canceled("withdrawn".to_owned())),
        }
    }

    /// Put a code up to be typed on the device; it stays until pairing ends.
    fn display(&self, device: &str, code: String, message: String, info: Option<String>) {
        let serial = {
            let mut current = lock(&self.current);
            match current.as_ref().filter(|c| c.device == device) {
                Some(held) => held.serial,
                None => {
                    let serial = self.next();
                    *current = Some(Current {
                        serial,
                        device: device.to_owned(),
                        answer: None,
                    });
                    serial
                }
            }
        };
        self.show(serial, PromptKind::Show(code), message, info);
    }
}

struct Agent {
    pairing: Pairing,
}

impl Agent {
    /// The device's name, once the caller is known to be `BlueZ`.
    async fn device(
        conn: &Connection,
        header: &Header<'_>,
        device: &OwnedObjectPath,
    ) -> Result<String, AgentError> {
        if !dbus::from_owner(conn, header, SERVICE).await {
            return Err(AgentError::Rejected("not BlueZ".to_owned()));
        }
        let props = dbus::get_all(conn, SERVICE, device.as_str(), DEVICE).await;
        Ok(props
            .ok()
            .and_then(|p| dbus::string(&p, "Alias"))
            .unwrap_or_else(|| "the device".to_owned()))
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    async fn request_pin_code(
        &self,
        device: OwnedObjectPath,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, AgentError> {
        let name = Self::device(conn, &header, &device).await?;
        let message = format!("Enter the PIN for “{name}”.");
        let typed = self
            .pairing
            .ask(device.as_str(), PromptKind::Password, message)
            .await?;
        Ok(typed.expose().to_owned())
    }

    async fn request_passkey(
        &self,
        device: OwnedObjectPath,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<u32, AgentError> {
        let name = Self::device(conn, &header, &device).await?;
        let message = format!("Enter the passkey shown on “{name}”.");
        let typed = self
            .pairing
            .ask(device.as_str(), PromptKind::Password, message)
            .await?;
        typed
            .expose()
            .trim()
            .parse()
            .map_err(|_| AgentError::Rejected("not a number".to_owned()))
    }

    async fn display_pin_code(
        &self,
        device: OwnedObjectPath,
        pincode: String,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        let name = Self::device(conn, &header, &device).await?;
        let message = format!("Type this on “{name}”, then press Enter.");
        self.pairing
            .display(device.as_str(), pincode, message, None);
        Ok(())
    }

    async fn display_passkey(
        &self,
        device: OwnedObjectPath,
        number: u32,
        entered: u16,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        let name = Self::device(conn, &header, &device).await?;
        let message = format!("Type this on “{name}”, then press Enter.");
        let info = (entered > 0).then(|| format!("{entered} of 6 entered"));
        self.pairing
            .display(device.as_str(), passkey(number), message, info);
        Ok(())
    }

    async fn request_confirmation(
        &self,
        device: OwnedObjectPath,
        number: u32,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        let name = Self::device(conn, &header, &device).await?;
        let message = format!("Confirm that “{name}” shows this code.");
        let kind = PromptKind::Confirm(Some(passkey(number)));
        self.pairing.ask(device.as_str(), kind, message).await?;
        Ok(())
    }

    async fn request_authorization(
        &self,
        device: OwnedObjectPath,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        let name = Self::device(conn, &header, &device).await?;
        let message = format!("Pair with “{name}”?");
        let kind = PromptKind::Confirm(None);
        self.pairing.ask(device.as_str(), kind, message).await?;
        Ok(())
    }

    async fn authorize_service(
        &self,
        device: OwnedObjectPath,
        _uuid: String,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        let name = Self::device(conn, &header, &device).await?;
        let message = format!("Allow “{name}” to connect?");
        let kind = PromptKind::Confirm(None);
        self.pairing.ask(device.as_str(), kind, message).await?;
        Ok(())
    }

    async fn cancel(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) {
        if dbus::from_owner(conn, &header, SERVICE).await {
            self.pairing.clear();
        }
    }
}

pub(crate) async fn register(conn: &Connection, pairing: &Pairing) -> zbus::Result<()> {
    let agent = Agent {
        pairing: pairing.clone(),
    };
    conn.object_server().at(AGENT_PATH, agent).await?;
    let path = ObjectPath::try_from(AGENT_PATH)?;
    conn.call_method(
        Some(SERVICE),
        "/org/bluez",
        Some("org.bluez.AgentManager1"),
        "RegisterAgent",
        &(&path, "KeyboardDisplay"),
    )
    .await?;
    // Pairing started from the other side comes here too.
    conn.call_method(
        Some(SERVICE),
        "/org/bluez",
        Some("org.bluez.AgentManager1"),
        "RequestDefaultAgent",
        &(&path,),
    )
    .await
    .map(drop)
}
