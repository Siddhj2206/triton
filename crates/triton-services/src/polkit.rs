//! The polkit authentication agent: when something needs a password, polkit
//! asks the session's agent. The shell shows the prompt; polkit's own helper
//! checks the answer, so the shell never decides who is authorised.

// zbus names every parameter it is handed, and its macro reads the unused ones.

use std::collections::HashMap;

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use zbus::message::Header;
use zbus::{Connection, DBusError, OwnedVariant, Variant, interface};

use crate::dbus;
use crate::model::{Asker, AuthRequest, Command, PromptId, PromptKind, Secret, Update};
use crate::runtime::Sink;

const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const AUTHORITY_IFACE: &str = "org.freedesktop.PolicyKit1.Authority";
const AGENT_PATH: &str = "/org/triton/PolicyKit1/AuthenticationAgent";
/// Answers that may wait to be read.
const ANSWERS: usize = 4;

/// Wrong answers before the request is given up.
const ATTEMPTS: u32 = 3;
const MAX_TEXT: usize = 400;

/// Where polkit's helper is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    /// The helper's socket, on systems that start it by activation.
    pub socket: Option<PathBuf>,
    /// The setuid helper, run when there is no socket.
    pub program: PathBuf,
}

impl Default for Helper {
    fn default() -> Self {
        let program = [
            "/usr/lib/polkit-1/polkit-agent-helper-1",
            "/usr/libexec/polkit-agent-helper-1",
            "/usr/lib/policykit-1/polkit-agent-helper-1",
            "/run/wrappers/bin/polkit-agent-helper-1",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .unwrap_or_default();
        Self {
            socket: Some(PathBuf::from("/run/polkit/agent-helper.socket")),
            program,
        }
    }
}

/// polkit identity: a kind and its details.
type Identity = (String, HashMap<String, OwnedVariant>);

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Cancelled(String),
    Failed(String),
}

/// What the user, or polkit, did about the prompt.
enum Answer {
    Password(Secret),
    Cancel,
}

#[derive(Default)]
struct Shared {
    /// The prompt on screen: its serial, polkit's cookie, and its inbox.
    current: Option<(PromptId, String, mpsc::Sender<Answer>)>,
    /// Requests waiting their turn, by cookie: `true` once polkit withdrew
    /// one. A cookie is here only while its request waits, so nothing piles up.
    waiting: HashMap<String, bool>,
}

struct Agent {
    sink: Sink,
    helper: Helper,
    shared: Arc<Mutex<Shared>>,
    serial: AtomicU64,
    /// One prompt at a time.
    turn: tokio::sync::Mutex<()>,
}

use crate::lock;

fn truncate(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}

/// The login name of `uid`, through the system's name services.
async fn user_name(uid: u32) -> Option<String> {
    // Keep NSS fallback for accounts provided by homed or a directory.
    if let Ok(Some(name)) = tokio::task::spawn_blocking(move || {
        crate::sysmon::procs::users(std::path::Path::new("/etc/passwd")).remove(&uid)
    })
    .await
    {
        return Some(name);
    }
    let output = tokio::process::Command::new("getent")
        .kill_on_drop(true)
        .args(["passwd", &uid.to_string()])
        .output()
        .await
        .ok()?;
    let line = String::from_utf8(output.stdout).ok()?;
    let name = line.split(':').next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Ourselves if polkit would accept that, else the first user it would.
fn choose(identities: &[Identity]) -> Option<u32> {
    let users: Vec<u32> = identities
        .iter()
        .filter(|(kind, _)| kind == "unix-user")
        .filter_map(|(_, details)| details.get("uid")?.downcast_ref::<u32>().ok())
        .collect();
    Some(rustix::process::getuid().as_raw())
        .filter(|uid| users.contains(uid))
        .or_else(|| users.first().copied())
}

/// Undo the C escaping the helper writes its lines with.
fn unescape(line: &str) -> String {
    let mut out = Vec::with_capacity(line.len());
    let mut bytes = line.bytes().peekable();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match bytes.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(first @ b'0'..=b'7') => {
                let mut value = u32::from(first - b'0');
                for _ in 0..2 {
                    if let Some(digit) = bytes.next_if(|b| (b'0'..=b'7').contains(b)) {
                        value = value * 8 + u32::from(digit - b'0');
                    }
                }
                out.push(value as u8);
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A running conversation with the helper.
struct Session {
    lines: tokio::io::Lines<BufReader<Box<dyn AsyncRead + Send + Unpin>>>,
    input: Box<dyn AsyncWrite + Send + Unpin>,
    /// Kept so that dropping the session ends the helper.
    _child: Option<tokio::process::Child>,
}

impl Session {
    async fn start(helper: &Helper, user: &str, cookie: &str) -> std::io::Result<Self> {
        let socket = match &helper.socket {
            Some(path) => UnixStream::connect(path).await.ok(),
            None => None,
        };
        let (output, mut input, child, greeting): (
            Box<dyn AsyncRead + Send + Unpin>,
            Box<dyn AsyncWrite + Send + Unpin>,
            _,
            _,
        ) = if let Some(stream) = socket {
            let (read, write) = stream.into_split();
            let greeting = format!("{user}\n{cookie}\n");
            (Box::new(read), Box::new(write), None, greeting)
        } else {
            let mut child = tokio::process::Command::new(&helper.program)
                .arg(user)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()?;
            let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
                return Err(std::io::Error::other("the helper has no pipes"));
            };
            // The cookie goes in on stdin so it never shows in a process list.
            (
                Box::new(stdout),
                Box::new(stdin),
                Some(child),
                format!("{cookie}\n"),
            )
        };
        input.write_all(greeting.as_bytes()).await?;
        input.flush().await?;
        Ok(Self {
            lines: BufReader::new(output).lines(),
            input,
            _child: child,
        })
    }

    async fn answer(&mut self, password: &Secret) -> std::io::Result<()> {
        self.input.write_all(password.expose().as_bytes()).await?;
        self.input.write_all(b"\n").await?;
        self.input.flush().await
    }
}

enum Outcome {
    Accepted,
    Rejected,
    Cancelled,
}

impl Agent {
    fn show(&self, request: &AuthRequest) {
        self.sink.update(Update::Auth(Some(request.clone())));
    }

    /// One run of the helper.
    async fn attempt(
        &self,
        request: &mut AuthRequest,
        cookie: &str,
        answers: &mut mpsc::Receiver<Answer>,
    ) -> std::io::Result<Outcome> {
        let mut session = Session::start(&self.helper, &request.user, cookie).await?;
        let mut asked = false;
        loop {
            tokio::select! {
                line = session.lines.next_line() => {
                    let Some(line) = line? else { return Ok(Outcome::Rejected) };
                    let line = unescape(&line);
                    let (word, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
                    let rest = truncate(rest.trim().trim_end_matches(':'));
                    match word {
                        "PAM_PROMPT_ECHO_OFF" | "PAM_PROMPT_ECHO_ON" => {
                            asked = true;
                            request.echo = word == "PAM_PROMPT_ECHO_ON";
                            request.prompt = rest;
                            request.busy = false;
                        }
                        "PAM_ERROR_MSG" => request.error = Some(rest),
                        "PAM_TEXT_INFO" => request.info = Some(rest),
                        "SUCCESS" => return Ok(Outcome::Accepted),
                        "FAILURE" => return Ok(Outcome::Rejected),
                        _ => continue,
                    }
                    self.show(request);
                }
                answer = answers.recv() => match answer {
                    Some(Answer::Password(password)) if asked => {
                        asked = false;
                        session.answer(&password).await?;
                        request.busy = true;
                        request.info = None;
                        request.error = None;
                        self.show(request);
                    }
                    Some(Answer::Password(_)) => {}
                    Some(Answer::Cancel) | None => return Ok(Outcome::Cancelled),
                },
            }
        }
    }

    async fn converse(
        &self,
        mut request: AuthRequest,
        cookie: &str,
        mut answers: mpsc::Receiver<Answer>,
    ) -> Result<(), AgentError> {
        for _ in 0..ATTEMPTS {
            request.busy = true;
            request.info = None;
            self.show(&request);
            match self.attempt(&mut request, cookie, &mut answers).await {
                Ok(Outcome::Accepted) => return Ok(()),
                Ok(Outcome::Cancelled) => {
                    return Err(AgentError::Cancelled("dismissed".to_owned()));
                }
                Ok(Outcome::Rejected) => {
                    request.failures += 1;
                    request.error = Some("Incorrect password. Try again.".to_owned());
                }
                Err(err) => {
                    warn!(%err, "the polkit helper failed");
                    return Err(AgentError::Failed("could not run the helper".to_owned()));
                }
            }
        }
        // Answering without an authorisation is a refusal to polkit.
        Ok(())
    }
}

// zbus names the parameters it is handed, used or not.
#[interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[allow(
        clippy::too_many_arguments,
        reason = "the signature is fixed by polkit"
    )]
    async fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<Identity>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        // Only polkit itself may put a password prompt on screen.
        if !dbus::from_owner(conn, &header, AUTHORITY).await {
            return Err(AgentError::Failed("not polkit".to_owned()));
        }
        let user = match choose(&identities) {
            Some(uid) => user_name(uid).await,
            None => None,
        };
        let Some(user) = user else {
            return Err(AgentError::Failed("no user to authenticate as".to_owned()));
        };

        lock(&self.shared).waiting.insert(cookie.clone(), false);
        let _turn = self.turn.lock().await;
        // A person answers one prompt at a time; more queued is a stuck key.
        let (tx, answers) = mpsc::channel(ANSWERS);
        let serial = PromptId {
            asker: Asker::Polkit,
            serial: self.serial.fetch_add(1, Ordering::Relaxed) + 1,
        };
        {
            let mut shared = lock(&self.shared);
            if shared.waiting.remove(&cookie) == Some(true) {
                return Err(AgentError::Cancelled("withdrawn".to_owned()));
            }
            shared.current = Some((serial, cookie.clone(), tx));
        }
        let request = AuthRequest {
            id: serial,
            kind: PromptKind::Password,
            action_id,
            title: None,
            message: truncate(&message),
            user,
            prompt: String::new(),
            echo: false,
            info: None,
            error: None,
            failures: 0,
            busy: true,
        };
        let outcome = self.converse(request, &cookie, answers).await;
        lock(&self.shared).current = None;
        self.sink.update(Update::Auth(None));
        outcome
    }

    async fn cancel_authentication(
        &self,
        cookie: String,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) {
        if !dbus::from_owner(conn, &header, AUTHORITY).await {
            return;
        }
        let mut shared = lock(&self.shared);
        match &shared.current {
            Some((_, current, tx)) if *current == cookie => {
                let _ = tx.try_send(Answer::Cancel);
            }
            _ => {
                if let Some(withdrawn) = shared.waiting.get_mut(&cookie) {
                    *withdrawn = true;
                }
            }
        }
    }
}

/// The login session this shell belongs to.
async fn session_id(conn: &Connection) -> Option<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID")
        && !id.is_empty()
    {
        return Some(id);
    }
    let props = dbus::get_all(
        conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1/session/auto",
        "org.freedesktop.login1.Session",
    )
    .await
    .ok()?;
    dbus::string(&props, "Id")
}

async fn register(conn: &Connection) -> zbus::Result<()> {
    let Some(session) = session_id(conn).await else {
        return Err(zbus::Error::Failure("no login session".to_owned()));
    };
    let details = HashMap::from([("session-id", Variant::from(session))]);
    let subject = ("unix-session", details);
    let locale = std::env::var("LANG").unwrap_or_else(|_| "C".to_owned());
    conn.call_method(
        Some(AUTHORITY),
        AUTHORITY_PATH,
        Some(AUTHORITY_IFACE),
        "RegisterAuthenticationAgent",
        &(subject, locale.as_str(), AGENT_PATH),
    )
    .await
    .map(drop)
}

pub(crate) async fn run(
    conn: Connection,
    helper: Helper,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let agent = Agent {
        sink,
        helper,
        shared: shared.clone(),
        serial: AtomicU64::new(0),
        turn: tokio::sync::Mutex::new(()),
    };
    if let Err(err) = conn.object_server().at(AGENT_PATH, agent).await {
        warn!(%err, "could not serve the polkit agent");
        return;
    }
    let mut restarts = match dbus::arrivals(&conn, AUTHORITY).await {
        Ok(restarts) => restarts,
        Err(err) => {
            warn!(%err, "cannot watch polkit");
            return;
        }
    };
    // Another agent holding the session is not an error worth shouting about.
    if let Err(err) = register(&conn).await {
        info!(%err, "not the polkit agent");
    }
    loop {
        let command = tokio::select! {
            command = commands.recv() => command,
            Some(_) = restarts.next() => {
                if let Err(err) = register(&conn).await {
                    info!(%err, "not the polkit agent");
                }
                continue;
            }
        };
        let Some(command) = command else { return };
        let (serial, answer) = match command {
            Command::AuthRespond(serial, password) => (serial, Answer::Password(password)),
            Command::AuthCancel(serial) => (serial, Answer::Cancel),
            other => {
                debug!(?other, "not a polkit command");
                continue;
            }
        };
        if let Some((current, _, tx)) = &lock(&shared).current
            && *current == serial
        {
            let _ = tx.try_send(answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_lines_lose_their_c_escapes() {
        assert_eq!(unescape(r"PAM_TEXT_INFO a\nb\\c"), "PAM_TEXT_INFO a\nb\\c");
        assert_eq!(unescape(r"Mot de passe\302\240:"), "Mot de passe\u{a0}:");
    }
}
