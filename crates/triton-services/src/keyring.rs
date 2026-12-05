//! The keyring prompter: when the Secret Service (oo7-daemon, gnome-keyring)
//! needs the password that unlocks, creates or changes a keyring, it asks
//! `org.gnome.keyring.SystemPrompter`, the role GNOME Shell takes in
//! `components/keyring.js` through gcr's system prompter. The answer travels
//! back encrypted, as gcr's secret exchange (`sx-aes-1`) has it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::StreamExt;
use num_bigint::BigUint;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::message::Header;
use zbus::{Connection, MatchRule, MessageStream, fdo, interface, message};
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

use crate::dbus;
use crate::model::{Asker, AuthRequest, Command, PromptId, PromptKind, Secret, Update};
use crate::runtime::Sink;

const NAME: &str = "org.gnome.keyring.SystemPrompter";
const PATH: &str = "/org/gnome/keyring/Prompter";
const CALLBACK: &str = "org.gnome.keyring.internal.Prompter.Callback";

/// gcr's secret exchange, protocol 1: Diffie-Hellman over the 1536-bit IKE
/// group, HKDF-SHA256 to a 128-bit AES key, AES-CBC with PKCS#7 padding.
mod exchange {
    use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};

    use super::{BASE64, BigUint};
    use base64::Engine as _;

    const PREFIX: &str = "[sx-aes-1]";
    /// RFC 3526, group 5.
    const PRIME: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
        020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437\
        4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
        EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF05\
        98DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB\
        9ED529077096966D670C354E4ABC9804F1746C08CA237327FFFFFFFFFFFFFFFF";
    const KEY_BYTES: usize = 192;

    fn prime() -> BigUint {
        BigUint::parse_bytes(PRIME.as_bytes(), 16).unwrap_or_default()
    }

    /// One side of an exchange.
    pub(crate) struct Exchange {
        private: BigUint,
        public: Vec<u8>,
        key: Option<[u8; 16]>,
    }

    impl Exchange {
        pub(crate) fn new() -> Option<Self> {
            let mut private = [0u8; 128];
            getrandom::fill(&mut private).ok()?;
            Some(Self::with_private(&private))
        }

        pub(crate) fn with_private(private: &[u8]) -> Self {
            let private = BigUint::from_bytes_be(private);
            let public = BigUint::from(2u8).modpow(&private, &prime()).to_bytes_be();
            Self {
                private,
                public,
                key: None,
            }
        }

        fn fields(fields: &[(&str, &[u8])]) -> String {
            let mut out = format!("{PREFIX}\n");
            for (name, value) in fields {
                out.push_str(&format!("{name}={}\n", BASE64.encode(value)));
            }
            out
        }

        /// Our half, before anything was received.
        pub(crate) fn begin(&self) -> String {
            Self::fields(&[("public", &self.public)])
        }

        /// Take the other side's half; the key follows from it.
        pub(crate) fn receive(&mut self, text: &str) -> bool {
            let Some(peer) = field(text, "public") else {
                return false;
            };
            let shared = BigUint::from_bytes_be(&peer)
                .modpow(&self.private, &prime())
                .to_bytes_be();
            let Some(pad) = KEY_BYTES.checked_sub(shared.len()) else {
                return false;
            };
            let mut ikm = vec![0u8; pad];
            ikm.extend_from_slice(&shared);
            let mut key = [0u8; 16];
            if hkdf::Hkdf::<sha2::Sha256>::new(None, &ikm)
                .expand(&[], &mut key)
                .is_err()
            {
                return false;
            }
            self.key = Some(key);
            true
        }

        /// Our half again, with `secret` sealed in it when there is one.
        pub(crate) fn send(&self, secret: Option<&str>) -> Option<String> {
            let (Some(key), Some(secret)) = (self.key, secret) else {
                return Some(self.begin());
            };
            let mut iv = [0u8; 16];
            getrandom::fill(&mut iv).ok()?;
            let sealed = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
                .encrypt_padded_vec_mut::<Pkcs7>(secret.as_bytes());
            Some(Self::fields(&[
                ("public", &self.public),
                ("secret", &sealed),
                ("iv", &iv),
            ]))
        }

        /// What the other side sealed.
        #[cfg(test)]
        pub(crate) fn open(&self, text: &str) -> Option<Vec<u8>> {
            use aes::cipher::BlockDecryptMut as _;
            let key = self.key?;
            let sealed = field(text, "secret")?;
            let iv: [u8; 16] = field(text, "iv")?.try_into().ok()?;
            cbc::Decryptor::<aes::Aes128>::new(&key.into(), &iv.into())
                .decrypt_padded_vec_mut::<Pkcs7>(&sealed)
                .ok()
        }

        #[cfg(test)]
        pub(crate) fn public(&self) -> &[u8] {
            &self.public
        }

        pub(crate) fn key(&self) -> Option<[u8; 16]> {
            self.key
        }
    }

    fn field(text: &str, name: &str) -> Option<Vec<u8>> {
        let mut lines = text.lines().map(str::trim);
        lines.by_ref().find(|line| *line == PREFIX)?;
        lines
            .take_while(|line| !line.starts_with('['))
            .find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == name).then(|| BASE64.decode(value.trim()).ok())?
            })
    }
}

use exchange::Exchange;

/// A client's callback object, which hears when its prompts are ready.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Caller {
    name: String,
    path: OwnedObjectPath,
}

/// The prompt that is the current caller's: what it asked, as last told.
struct Active {
    caller: Caller,
    exchange: Exchange,
    props: HashMap<String, OwnedVariant>,
    confirm: bool,
    /// What is on screen, while it is.
    showing: Option<AuthRequest>,
    /// The new password, typed once and waiting to be typed again.
    first: Option<Secret>,
    failures: u32,
}

#[derive(Default)]
struct Shared {
    waiting: VecDeque<Caller>,
    active: Option<Active>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn string(props: &HashMap<String, OwnedVariant>, name: &str) -> Option<String> {
    let value: &Variant<'_> = props.get(name)?;
    let text = String::try_from(value.try_clone().ok()?).ok()?;
    (!text.trim().is_empty()).then(|| text.trim().to_owned())
}

fn boolean(props: &HashMap<String, OwnedVariant>, name: &str) -> bool {
    props
        .get(name)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

/// What to show for the prompt as the client last described it. Like GNOME,
/// its `message` is the heading and its `description` the words under it.
fn request(active: &Active, serial: u64) -> AuthRequest {
    let props = &active.props;
    let new = boolean(props, "password-new");
    let prompt = match (new, &active.first) {
        (true, None) => "New password",
        (true, Some(_)) => "Type the new password again",
        (false, _) => "Password",
    };
    AuthRequest {
        id: PromptId {
            asker: Asker::Keyring,
            serial,
        },
        kind: if active.confirm {
            PromptKind::Confirm(None)
        } else {
            PromptKind::Password
        },
        action_id: String::new(),
        title: string(props, "message").or_else(|| string(props, "title")),
        message: string(props, "description").unwrap_or_default(),
        user: String::new(),
        prompt: prompt.to_owned(),
        echo: false,
        info: None,
        error: string(props, "warning"),
        failures: active.failures,
        busy: false,
    }
}

struct Prompter {
    conn: Connection,
    sink: Sink,
    shared: Arc<Mutex<Shared>>,
    serial: Arc<AtomicU64>,
}

impl Prompter {
    fn show(sink: &Sink, request: Option<AuthRequest>) {
        sink.update(Update::KeyringAuth(request));
    }
}

/// Tell `caller` its prompt is ready, or answered, without waiting on it: the
/// client answers by calling back.
fn ready(
    conn: &Connection,
    shared: &Arc<Mutex<Shared>>,
    sink: &Sink,
    serial: &Arc<AtomicU64>,
    caller: Caller,
    reply: &'static str,
    exchange: String,
) {
    let conn = conn.clone();
    let shared = shared.clone();
    let sink = sink.clone();
    let serial = serial.clone();
    tokio::spawn(async move {
        let props: HashMap<&str, Variant<'_>> = HashMap::new();
        let sent: zbus::Result<()> = dbus::call(
            &conn,
            &caller.name,
            caller.path.as_str(),
            CALLBACK,
            "PromptReady",
            &(reply, props, exchange.as_str()),
        )
        .await;
        if let Err(err) = sent {
            // A client that cannot hear is done prompting.
            debug!(%err, "the keyring prompt's caller did not answer");
            stop(&conn, &shared, &sink, &serial, &caller, false);
        }
    });
}

/// Put the next waiting caller's prompt in front.
fn next(conn: &Connection, shared: &Arc<Mutex<Shared>>, sink: &Sink, serial: &Arc<AtomicU64>) {
    let begin = {
        let mut held = lock(shared);
        if held.active.is_some() {
            return;
        }
        let Some(caller) = held.waiting.pop_front() else {
            return;
        };
        let Some(exchange) = Exchange::new() else {
            warn!("no randomness for the keyring prompt");
            return;
        };
        let begin = exchange.begin();
        held.active = Some(Active {
            caller: caller.clone(),
            exchange,
            props: HashMap::new(),
            confirm: false,
            showing: None,
            first: None,
            failures: 0,
        });
        (caller, begin)
    };
    ready(conn, shared, sink, serial, begin.0, "", begin.1);
}

/// End `caller`'s prompting, telling it so when `done`.
fn stop(
    conn: &Connection,
    shared: &Arc<Mutex<Shared>>,
    sink: &Sink,
    serial: &Arc<AtomicU64>,
    caller: &Caller,
    done: bool,
) {
    let was_active = {
        let mut held = lock(shared);
        held.waiting.retain(|c| c != caller);
        if held.active.as_ref().is_some_and(|a| a.caller == *caller) {
            held.active = None;
            true
        } else {
            false
        }
    };
    if was_active {
        Prompter::show(sink, None);
    }
    if done {
        let conn2 = conn.clone();
        let caller = caller.clone();
        tokio::spawn(async move {
            let _: zbus::Result<()> = dbus::call(
                &conn2,
                &caller.name,
                caller.path.as_str(),
                CALLBACK,
                "PromptDone",
                &(),
            )
            .await;
        });
    }
    next(conn, shared, sink, serial);
}

/// Drop every waiting or active prompt owned by a D-Bus client that vanished.
fn drop_name(
    conn: &Connection,
    shared: &Arc<Mutex<Shared>>,
    sink: &Sink,
    serial: &Arc<AtomicU64>,
    name: &str,
) {
    let was_active = {
        let mut held = lock(shared);
        held.waiting.retain(|c| c.name != name);
        if held.active.as_ref().is_some_and(|a| a.caller.name == name) {
            held.active = None;
            true
        } else {
            false
        }
    };
    if was_active {
        Prompter::show(sink, None);
        next(conn, shared, sink, serial);
    }
}

fn caller(header: &Header<'_>, path: &ObjectPath<'_>) -> fdo::Result<Caller> {
    let name = header
        .sender()
        .ok_or_else(|| fdo::Error::Failed("no sender".to_owned()))?;
    Ok(Caller {
        name: name.to_string(),
        path: path.to_owned().into(),
    })
}

#[interface(name = "org.gnome.keyring.internal.Prompter")]
impl Prompter {
    async fn begin_prompting(
        &self,
        callback: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        let caller = caller(&header, &callback)?;
        {
            let mut held = lock(&self.shared);
            let known = held.waiting.contains(&caller)
                || held.active.as_ref().is_some_and(|a| a.caller == caller);
            if known {
                return Err(fdo::Error::Failed(
                    "Already begun prompting for this prompt callback".to_owned(),
                ));
            }
            held.waiting.push_back(caller);
        }
        next(&self.conn, &self.shared, &self.sink, &self.serial);
        Ok(())
    }

    async fn perform_prompt(
        &self,
        callback: ObjectPath<'_>,
        kind: &str,
        properties: HashMap<String, OwnedVariant>,
        exchange: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        let caller = caller(&header, &callback)?;
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let shown = {
            let mut held = lock(&self.shared);
            let Some(active) = held.active.as_mut().filter(|a| a.caller == caller) else {
                return Err(fdo::Error::Failed("Not the prompt in front".to_owned()));
            };
            // Asked again after an answer: the answer was wrong.
            if active.showing.as_ref().is_some_and(|s| s.busy)
                && string(&properties, "warning").is_some()
            {
                active.failures += 1;
            }
            active.props.extend(properties);
            active.confirm = kind == "confirm";
            active.first = None;
            if !active.exchange.receive(exchange) && active.exchange.key().is_none() {
                return Err(fdo::Error::InvalidArgs("Bad secret exchange".to_owned()));
            }
            let shown = request(active, serial);
            active.showing = Some(shown.clone());
            shown
        };
        Prompter::show(&self.sink, Some(shown));
        Ok(())
    }

    async fn stop_prompting(
        &self,
        callback: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        let caller = caller(&header, &callback)?;
        stop(
            &self.conn,
            &self.shared,
            &self.sink,
            &self.serial,
            &caller,
            true,
        );
        Ok(())
    }
}

/// What to do about an answer typed into the prompt.
enum Step {
    /// Show this instead and wait for more.
    Again(AuthRequest),
    /// Give the client this reply and exchange.
    Reply(Caller, &'static str, String),
}

fn answer(active: &mut Active, answer: Option<Secret>, serial: u64) -> Option<Step> {
    let caller = active.caller.clone();
    let Some(answer) = answer else {
        active.showing = None;
        return Some(Step::Reply(caller, "no", active.exchange.send(None)?));
    };
    if active.confirm {
        active.showing = None;
        return Some(Step::Reply(caller, "yes", active.exchange.send(None)?));
    }
    if boolean(&active.props, "password-new") {
        match active.first.take() {
            None => {
                active.first = Some(answer);
                active.props.remove("warning");
                let next = request(active, serial);
                active.showing = Some(next.clone());
                return Some(Step::Again(next));
            }
            Some(first) if first.expose() != answer.expose() => {
                active.failures += 1;
                let mut next = request(active, serial);
                next.error = Some("The passwords do not match.".to_owned());
                active.showing = Some(next.clone());
                return Some(Step::Again(next));
            }
            Some(_) => {}
        }
    }
    let sealed = active.exchange.send(Some(answer.expose()))?;
    // Checked by the client; it asks again or stops.
    if let Some(showing) = &mut active.showing {
        showing.busy = true;
        showing.error = None;
    }
    Some(Step::Reply(caller, "yes", sealed))
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let serial = Arc::new(AtomicU64::new(0));
    let prompter = Prompter {
        conn: conn.clone(),
        sink: sink.clone(),
        shared: shared.clone(),
        serial: serial.clone(),
    };
    if let Err(err) = conn.object_server().at(PATH, prompter).await {
        warn!(%err, "could not serve the keyring prompter");
        return;
    }
    // Subscribe before claiming the name so a client cannot queue a prompt and
    // vanish before we watch for departures.
    let mut departed = match MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(2, "")
        .build()
    {
        Ok(rule) => match MessageStream::for_match_rule(rule, &conn, None).await {
            Ok(stream) => Some(stream),
            Err(err) => {
                warn!(%err, "cannot watch keyring caller departures");
                None
            }
        },
        Err(err) => {
            warn!(%err, "cannot build keyring departure match rule");
            None
        }
    };
    if let Err(err) = dbus::claim(&conn, NAME).await {
        warn!(%err, "could not take the keyring prompter's name");
        return;
    }
    loop {
        let command = tokio::select! {
            command = commands.recv() => command,
            msg = async {
                match departed.as_mut() {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            } => {
                match msg {
                    Some(Ok(message)) => {
                        if let Some((name, false)) = dbus::owner_changed(&message) {
                            drop_name(&conn, &shared, &sink, &serial, &name);
                        }
                    }
                    Some(Err(_)) => {}
                    None => departed = None,
                }
                continue;
            }
        };
        let Some(command) = command else { return };
        let (id, typed) = match command {
            Command::AuthRespond(id, typed) => (id, Some(typed)),
            Command::AuthCancel(id) => (id, None),
            other => {
                debug!(?other, "not a keyring command");
                continue;
            }
        };
        let step = {
            let mut held = lock(&shared);
            let Some(active) = held
                .active
                .as_mut()
                .filter(|a| a.showing.as_ref().is_some_and(|s| s.id == id))
            else {
                continue;
            };
            answer(active, typed, serial.fetch_add(1, Ordering::Relaxed))
        };
        match step {
            Some(Step::Again(next)) => Prompter::show(&sink, Some(next)),
            Some(Step::Reply(caller, reply, exchange)) => {
                let showing = lock(&shared)
                    .active
                    .as_ref()
                    .and_then(|a| a.showing.clone());
                Prompter::show(&sink, showing);
                ready(&conn, &shared, &sink, &serial, caller, reply, exchange);
            }
            None => warn!("could not seal the keyring answer"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    // oo7's own vectors (server/src/gnome/crypto), so both sides agree.
    const PRIVATE: [u8; 128] = [
        191, 143, 254, 234, 148, 241, 169, 47, 207, 248, 155, 147, 31, 135, 9, 252, 203, 38, 111,
        153, 120, 220, 173, 131, 233, 139, 1, 243, 247, 232, 70, 77, 196, 244, 247, 67, 232, 254,
        100, 194, 155, 37, 248, 243, 70, 206, 170, 133, 192, 248, 253, 74, 74, 194, 238, 165, 102,
        235, 143, 235, 218, 48, 229, 250, 61, 149, 201, 144, 222, 3, 137, 67, 253, 250, 90, 228,
        209, 56, 237, 242, 250, 100, 156, 123, 104, 67, 175, 211, 113, 52, 152, 107, 69, 13, 70,
        30, 89, 146, 193, 149, 62, 100, 247, 37, 57, 44, 71, 49, 101, 29, 80, 151, 240, 155, 160,
        221, 64, 62, 189, 137, 218, 236, 24, 104, 230, 80, 245, 162,
    ];
    const PEER: [u8; 128] = [
        90, 240, 105, 52, 245, 225, 112, 238, 63, 100, 6, 129, 215, 27, 199, 53, 210, 16, 60, 140,
        121, 222, 20, 224, 196, 152, 123, 154, 90, 212, 82, 183, 160, 222, 206, 83, 74, 110, 121,
        218, 76, 194, 34, 71, 194, 230, 224, 31, 24, 169, 58, 157, 181, 207, 104, 182, 223, 223,
        29, 254, 144, 74, 129, 204, 114, 165, 224, 109, 23, 123, 66, 139, 251, 65, 57, 203, 15, 19,
        210, 99, 128, 87, 198, 139, 175, 159, 219, 236, 206, 72, 219, 240, 169, 220, 93, 148, 166,
        176, 153, 89, 164, 13, 56, 145, 246, 167, 238, 221, 190, 117, 148, 10, 211, 24, 19, 84,
        204, 2, 111, 240, 32, 90, 252, 154, 81, 254, 230, 56,
    ];

    #[test]
    fn the_exchange_matches_oo7() {
        let mut ours = Exchange::with_private(&PRIVATE);
        assert_eq!(
            &ours.public()[..8],
            &[64, 119, 1, 90, 244, 5, 65, 235],
            "public key"
        );
        assert_eq!(ours.public().len(), 192);
        let peer = format!("[sx-aes-1]\npublic={}\n", BASE64.encode(PEER));
        assert!(ours.receive(&peer));
        assert_eq!(
            ours.key(),
            Some([
                246, 159, 99, 143, 217, 217, 155, 222, 215, 178, 246, 113, 252, 190, 156, 70
            ])
        );
    }

    #[test]
    fn a_password_crosses_sealed() {
        let mut client = Exchange::new().expect("random");
        let mut prompter = Exchange::new().expect("random");
        assert!(prompter.receive(&client.begin()));
        let sealed = prompter.send(Some("hunter2")).expect("sealed");
        assert!(!sealed.contains("hunter2"));
        assert!(client.receive(&sealed));
        assert_eq!(client.open(&sealed).as_deref(), Some(&b"hunter2"[..]));
    }

    fn active(new: bool) -> Active {
        let mut exchange = Exchange::new().expect("random");
        let client = Exchange::new().expect("random");
        assert!(exchange.receive(&client.begin()));
        let mut props = HashMap::new();
        props.insert("password-new".to_owned(), OwnedVariant::from(new));
        props.insert(
            "message".to_owned(),
            OwnedVariant::try_from(Variant::from("Choose password for new keyring"))
                .expect("value"),
        );
        Active {
            caller: Caller {
                name: ":1.2".to_owned(),
                path: OwnedObjectPath::try_from("/p0").expect("path"),
            },
            exchange,
            props,
            confirm: false,
            showing: None,
            first: None,
            failures: 0,
        }
    }

    #[test]
    fn a_new_password_is_typed_twice_and_must_match() {
        let mut active = active(true);
        let shown = request(&active, 0);
        assert_eq!(
            shown.title.as_deref(),
            Some("Choose password for new keyring")
        );
        assert_eq!(shown.prompt, "New password");
        let Some(Step::Again(again)) = answer(&mut active, Some(Secret::new("one")), 1) else {
            panic!("asks again");
        };
        assert_eq!(again.prompt, "Type the new password again");
        let Some(Step::Again(wrong)) = answer(&mut active, Some(Secret::new("two")), 2) else {
            panic!("refuses a mismatch");
        };
        assert_eq!(wrong.error.as_deref(), Some("The passwords do not match."));
        assert_eq!(wrong.prompt, "New password");
        assert!(matches!(
            answer(&mut active, Some(Secret::new("one")), 3),
            Some(Step::Again(_))
        ));
        let Some(Step::Reply(_, reply, sealed)) = answer(&mut active, Some(Secret::new("one")), 4)
        else {
            panic!("answers");
        };
        assert_eq!(reply, "yes");
        assert!(sealed.contains("secret="));
    }

    #[test]
    fn cancelling_says_no_without_a_secret() {
        let mut active = active(false);
        let Some(Step::Reply(_, reply, sealed)) = answer(&mut active, None, 1) else {
            panic!("answers");
        };
        assert_eq!(reply, "no");
        assert!(!sealed.contains("secret="));
    }
}
