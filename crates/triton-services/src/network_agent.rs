//! The `NetworkManager` secret agent: when a connection needs a password it
//! does not have, `NetworkManager` asks here and the shell shows the prompt.
//! What is typed goes straight back; `NetworkManager` does the keeping.

// zbus names every parameter it is handed, and its macro reads the unused ones.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};
use zbus::message::Header;
use zbus::{Connection, DBusError, OwnedObjectPath, OwnedVariant, Variant, interface};

use crate::dbus;
use crate::model::{AuthRequest, Command, NETWORK_PROMPTS, Secret, Update};
use crate::runtime::Sink;

const SERVICE: &str = "org.freedesktop.NetworkManager";
const MANAGER_PATH: &str = "/org/freedesktop/NetworkManager/AgentManager";
const MANAGER: &str = "org.freedesktop.NetworkManager.AgentManager";
const AGENT_PATH: &str = "/org/freedesktop/NetworkManager/SecretAgent";
const NAME: &str = "org.triton.NetworkAgent";
/// `GetSecrets` flag: the user may be asked.
const ALLOW_INTERACTION: u32 = 0x1;
/// `GetSecrets` flag: what was there did not work.
const REQUEST_NEW: u32 = 0x2;

type SettingsMap = HashMap<String, HashMap<String, OwnedVariant>>;
type Secrets = HashMap<String, HashMap<String, Variant<'static>>>;

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.freedesktop.NetworkManager.SecretAgent")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NoSecrets(String),
    UserCanceled(String),
    AgentCanceled(String),
}

enum Answer {
    Password(Secret),
    Cancel,
}

/// The prompt on screen, and who is waiting for its answer.
struct Waiting {
    serial: u64,
    request: (String, String),
    answer: oneshot::Sender<Answer>,
}

#[derive(Default)]
struct Shared(Option<Waiting>);

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn text<'a>(connection: &'a SettingsMap, setting: &str, key: &str) -> Option<&'a str> {
    connection
        .get(setting)?
        .get(key)?
        .downcast_ref::<&str>()
        .ok()
}

/// What to ask for: the setting's secret, and the words to ask with.
fn wanted(connection: &SettingsMap, setting: &str, hints: &[String]) -> Option<(String, String)> {
    let name = text(connection, "connection", "id").unwrap_or("this network");
    let ask = |key: &str| {
        let words = if setting == "vpn" {
            format!("The VPN “{name}” needs a password.")
        } else {
            format!("The network “{name}” needs a password.")
        };
        Some((key.to_owned(), words))
    };
    match setting {
        "802-11-wireless-security" => {
            match text(connection, setting, "key-mgmt").unwrap_or_default() {
                "none" => ask("wep-key0"),
                _ => ask("psk"),
            }
        }
        "802-1x" => {
            let tls = connection
                .get(setting)
                .and_then(|s| s.get("eap"))
                .and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())
                .is_some_and(|eap| eap.iter().any(|m| m == "tls"));
            ask(if tls {
                "private-key-password"
            } else {
                "password"
            })
        }
        "vpn" => {
            // VPN plugins say which secret, and sometimes how to ask.
            let message = hints.iter().find_map(|h| h.strip_prefix("x-vpn-message:"));
            let key = hints.iter().find(|h| !h.starts_with("x-vpn-message:"));
            let (key, words) = ask(key.map_or("password", String::as_str))?;
            Some((key, message.map_or(words, str::to_owned)))
        }
        _ => None,
    }
}

/// The answer in the shape `NetworkManager` reads.
fn secrets(setting: &str, key: &str, password: &Secret) -> Secrets {
    let value: Variant<'static> = if setting == "vpn" {
        let held = HashMap::from([(key.to_owned(), password.expose().to_owned())]);
        Variant::from(held)
    } else {
        Variant::from(password.expose().to_owned())
    };
    let field = if setting == "vpn" { "secrets" } else { key };
    HashMap::from([(
        setting.to_owned(),
        HashMap::from([(field.to_owned(), value)]),
    )])
}

struct Agent {
    sink: Sink,
    shared: Arc<Mutex<Shared>>,
    serial: AtomicU64,
    /// One prompt at a time.
    turn: tokio::sync::Mutex<()>,
}

impl Agent {
    /// Only `NetworkManager` may put a password prompt on screen.
    async fn from_manager(conn: &Connection, header: &Header<'_>) -> bool {
        let owner: zbus::Result<String> = dbus::call(
            conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetNameOwner",
            &(SERVICE,),
        )
        .await;
        matches!((owner, header.sender()), (Ok(owner), Some(sender)) if sender.as_str() == owner)
    }
}

#[interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl Agent {
    #[allow(
        clippy::too_many_arguments,
        reason = "the signature is fixed by NetworkManager"
    )]
    async fn get_secrets(
        &self,
        connection: SettingsMap,
        connection_path: OwnedObjectPath,
        setting_name: String,
        hints: Vec<String>,
        flags: u32,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<Secrets, AgentError> {
        if !Self::from_manager(conn, &header).await {
            return Err(AgentError::NoSecrets("not NetworkManager".to_owned()));
        }
        let Some((key, message)) = wanted(&connection, &setting_name, &hints) else {
            return Err(AgentError::NoSecrets("not something to type".to_owned()));
        };
        if flags & ALLOW_INTERACTION == 0 {
            return Err(AgentError::NoSecrets("nobody may be asked".to_owned()));
        }

        let _turn = self.turn.lock().await;
        let (answer, answered) = oneshot::channel();
        let serial = NETWORK_PROMPTS + self.serial.fetch_add(1, Ordering::Relaxed);
        lock(&self.shared).0 = Some(Waiting {
            serial,
            request: (connection_path.as_str().to_owned(), setting_name.clone()),
            answer,
        });
        self.sink.update(Update::NetworkAuth(Some(AuthRequest {
            serial,
            action_id: String::new(),
            message,
            user: String::new(),
            prompt: "Password".to_owned(),
            echo: false,
            info: None,
            error: (flags & REQUEST_NEW != 0).then(|| "That didn't work. Try again.".to_owned()),
            failures: 0,
            busy: false,
        })));
        let outcome = answered.await;
        self.sink.update(Update::NetworkAuth(None));
        match outcome {
            Ok(Answer::Password(password)) => Ok(secrets(&setting_name, &key, &password)),
            Ok(Answer::Cancel) => Err(AgentError::UserCanceled("dismissed".to_owned())),
            Err(_) => Err(AgentError::AgentCanceled("withdrawn".to_owned())),
        }
    }

    fn cancel_get_secrets(&self, connection_path: OwnedObjectPath, setting_name: String) {
        let mut shared = lock(&self.shared);
        let request = (connection_path.as_str().to_owned(), setting_name);
        if shared.0.as_ref().is_some_and(|w| w.request == request) {
            // Dropping the sender ends the wait.
            shared.0 = None;
        }
    }

    /// Nothing is kept here, so there is nothing to save or delete.
    fn save_secrets(&self, _connection: SettingsMap, _connection_path: OwnedObjectPath) {}

    fn delete_secrets(&self, _connection: SettingsMap, _connection_path: OwnedObjectPath) {}
}

async fn register(conn: &Connection) -> zbus::Result<()> {
    conn.call_method(
        Some(SERVICE),
        MANAGER_PATH,
        Some(MANAGER),
        "Register",
        &(NAME,),
    )
    .await
    .map(drop)
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let agent = Agent {
        sink,
        shared: shared.clone(),
        serial: AtomicU64::new(0),
        turn: tokio::sync::Mutex::new(()),
    };
    if let Err(err) = conn.object_server().at(AGENT_PATH, agent).await {
        warn!(%err, "could not serve the network secret agent");
        return;
    }
    let mut restarts = match dbus::arrivals(&conn, SERVICE).await {
        Ok(restarts) => restarts,
        Err(err) => {
            warn!(%err, "cannot watch NetworkManager");
            return;
        }
    };
    if let Err(err) = register(&conn).await {
        info!(%err, "not a network secret agent");
    }
    loop {
        let command = tokio::select! {
            command = commands.recv() => command,
            Some(_) = restarts.next() => {
                if let Err(err) = register(&conn).await {
                    info!(%err, "not a network secret agent");
                }
                continue;
            }
        };
        let (serial, answer) = match command {
            Some(Command::AuthRespond(serial, password)) => (serial, Answer::Password(password)),
            Some(Command::AuthCancel(serial)) => (serial, Answer::Cancel),
            Some(_) => continue,
            None => return,
        };
        let mut shared = lock(&shared);
        if shared.0.as_ref().is_some_and(|w| w.serial == serial)
            && let Some(waiting) = shared.0.take()
        {
            let _ = waiting.answer.send(answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(setting: &str, key: &str, value: &str) -> SettingsMap {
        let value = OwnedVariant::try_from(Variant::from(value)).expect("owned");
        HashMap::from([(setting.to_owned(), HashMap::from([(key.to_owned(), value)]))])
    }

    #[test]
    fn the_secret_asked_for_follows_the_security() {
        let wep = connection("802-11-wireless-security", "key-mgmt", "none");
        let key = |c: &SettingsMap, s: &str, h: &[String]| wanted(c, s, h).map(|(k, _)| k);
        assert_eq!(
            key(&wep, "802-11-wireless-security", &[]).as_deref(),
            Some("wep-key0")
        );
        let hints = ["cert-pass".to_owned(), "x-vpn-message:Token".to_owned()];
        assert_eq!(
            wanted(&wep, "vpn", &hints),
            Some(("cert-pass".to_owned(), "Token".to_owned()))
        );
        assert_eq!(key(&wep, "gsm", &[]), None);
    }
}
