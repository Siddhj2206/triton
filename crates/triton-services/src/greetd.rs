//! The login manager's side of signing in: greetd's socket protocol (a native
//! `u32` length, then JSON), and the sessions there are to start.
//!
//! Blocking: run it off the UI thread.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::apps::parse_exec;
use crate::model::Secret;

/// No reply of greetd's comes near this.
const MAX_REPLY: u32 = 64 * 1024;

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request<'a> {
    CreateSession {
        username: &'a str,
    },
    PostAuthMessageResponse {
        response: Option<&'a str>,
    },
    StartSession {
        cmd: &'a [String],
        env: &'a [String],
    },
    CancelSession,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Response {
    Success,
    Error {
        error_type: String,
        description: String,
    },
    AuthMessage {
        auth_message_type: String,
        auth_message: String,
    },
}

#[derive(Debug, Error)]
pub enum LoginError {
    #[error("wrong password")]
    Refused,
    /// Something a password cannot answer: an expired one, a second factor.
    #[error("{0}")]
    Unanswerable(String),
    #[error("{0}")]
    Failed(String),
    #[error("cannot talk to greetd")]
    Io(#[from] io::Error),
}

/// One connection to greetd.
#[derive(Debug)]
pub struct Greetd<S = UnixStream> {
    stream: S,
}

impl Greetd<UnixStream> {
    pub fn connect(socket: &Path) -> io::Result<Self> {
        UnixStream::connect(socket).map(Self::new)
    }
}

impl<S: Read + Write> Greetd<S> {
    pub fn new(stream: S) -> Self {
        Self { stream }
    }

    /// Sign `username` in with `password` and start `command` as their
    /// session. greetd starts it once this greeter has exited.
    pub fn login(
        &mut self,
        username: &str,
        password: &Secret,
        command: &[String],
        env: &[String],
        say: &mut dyn FnMut(&str),
    ) -> Result<(), LoginError> {
        let outcome = self.authenticate(username, password, say).and_then(|()| {
            match self.exchange(&Request::StartSession { cmd: command, env })? {
                Response::Success => Ok(()),
                Response::Error { description, .. } => Err(LoginError::Failed(description)),
                Response::AuthMessage { auth_message, .. } => {
                    Err(LoginError::Unanswerable(auth_message))
                }
            }
        });
        if outcome.is_err() {
            // So the next attempt can begin. greetd may refuse the cancel of
            // a session it has already dropped, which is just as good.
            let _ = self.exchange(&Request::CancelSession);
        }
        outcome
    }

    fn authenticate(
        &mut self,
        username: &str,
        password: &Secret,
        say: &mut dyn FnMut(&str),
    ) -> Result<(), LoginError> {
        let mut reply = self.exchange(&Request::CreateSession { username })?;
        let mut password = Some(password);
        // PAM may say any number of things before it is done.
        for _ in 0..16 {
            reply = match reply {
                Response::Success => return Ok(()),
                Response::Error {
                    error_type,
                    description,
                } => {
                    return Err(if error_type == "auth_error" {
                        LoginError::Refused
                    } else {
                        LoginError::Failed(description)
                    });
                }
                Response::AuthMessage {
                    auth_message_type,
                    auth_message,
                } => {
                    let response = match auth_message_type.as_str() {
                        // "Touch your key" and the like: pass it on and wait.
                        "info" | "error" => {
                            say(&auth_message);
                            None
                        }
                        // The one password is all there is to answer with.
                        _ => match password.take() {
                            Some(password) => Some(password.expose()),
                            None => return Err(LoginError::Unanswerable(auth_message)),
                        },
                    };
                    self.exchange(&Request::PostAuthMessageResponse { response })?
                }
            };
        }
        Err(LoginError::Failed(
            "greetd would not stop asking".to_owned(),
        ))
    }

    fn exchange(&mut self, request: &Request<'_>) -> io::Result<Response> {
        let body = serde_json::to_vec(request)?;
        let length = u32::try_from(body.len()).map_err(io::Error::other)?;
        self.stream.write_all(&length.to_ne_bytes())?;
        self.stream.write_all(&body)?;
        self.stream.flush()?;

        let mut length = [0; 4];
        self.stream.read_exact(&mut length)?;
        let length = u32::from_ne_bytes(length);
        if length > MAX_REPLY {
            return Err(io::Error::other("oversized reply"));
        }
        let mut body = vec![0; length as usize];
        self.stream.read_exact(&mut body)?;
        Ok(serde_json::from_slice(&body)?)
    }
}

/// A session that can be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The file's name without `.desktop`.
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
}

impl Session {
    fn parse(id: &str, text: &str) -> Option<Self> {
        let mut inside = false;
        let (mut name, mut command) = (None, Vec::new());
        for line in text.lines() {
            if line.starts_with('[') {
                inside = line.trim() == "[Desktop Entry]";
            } else if inside && let Some((key, value)) = line.split_once('=') {
                match key.trim() {
                    "Name" => name = Some(value.trim().to_owned()),
                    "Exec" => command = parse_exec(value.trim()),
                    "Hidden" | "NoDisplay" if value.trim() == "true" => return None,
                    _ => {}
                }
            }
        }
        (!command.is_empty()).then(|| Self {
            id: id.to_owned(),
            name: name.unwrap_or_else(|| id.to_owned()),
            command,
        })
    }
}

/// The sessions installed in `directories`, by name. The first file of an id
/// wins.
pub fn sessions(directories: &[PathBuf]) -> Vec<Session> {
    let mut found: Vec<Session> = Vec::new();
    for directory in directories {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_none_or(|e| e != "desktop") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if found.iter().any(|s| s.id == id) {
                continue;
            }
            let session = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| Session::parse(id, &text));
            found.extend(session);
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    /// Answer each request with the next reply and keep what was asked.
    fn serve(replies: &'static [&'static str]) -> (UnixStream, thread::JoinHandle<Vec<String>>) {
        let (client, mut server) = UnixStream::pair().expect("socket pair");
        let asked = thread::spawn(move || {
            let mut asked = Vec::new();
            let mut length = [0; 4];
            while server.read_exact(&mut length).is_ok() {
                let mut body = vec![0; u32::from_ne_bytes(length) as usize];
                server.read_exact(&mut body).expect("body");
                let reply = replies.get(asked.len()).copied().unwrap_or(SUCCESS);
                asked.push(String::from_utf8(body).expect("utf8"));
                let length = u32::try_from(reply.len()).expect("short");
                server.write_all(&length.to_ne_bytes()).expect("length");
                server.write_all(reply.as_bytes()).expect("reply");
            }
            asked
        });
        (client, asked)
    }

    const SUCCESS: &str = r#"{"type":"success"}"#;
    const SECRET: &str =
        r#"{"type":"auth_message","auth_message_type":"secret","auth_message":"Password:"}"#;
    const INFO: &str =
        r#"{"type":"auth_message","auth_message_type":"info","auth_message":"Welcome"}"#;
    const WRONG: &str = r#"{"type":"error","error_type":"auth_error","description":"nope"}"#;

    fn attempt(replies: &'static [&'static str]) -> (Result<(), LoginError>, Vec<String>) {
        let (client, asked) = serve(replies);
        let mut greetd = Greetd::new(client);
        let command = ["niri-session".to_owned()];
        let outcome = greetd.login(
            "ada",
            &Secret::new("pw".to_owned()),
            &command,
            &[],
            &mut |_| {},
        );
        drop(greetd);
        (outcome, asked.join().expect("server"))
    }

    #[test]
    fn a_password_starts_the_session() {
        let (outcome, asked) = attempt(&[SECRET, INFO, SUCCESS, SUCCESS]);
        assert!(outcome.is_ok());
        assert_eq!(
            asked,
            [
                r#"{"type":"create_session","username":"ada"}"#,
                r#"{"type":"post_auth_message_response","response":"pw"}"#,
                r#"{"type":"post_auth_message_response","response":null}"#,
                r#"{"type":"start_session","cmd":["niri-session"],"env":[]}"#,
            ]
        );
    }

    #[test]
    fn a_wrong_password_cancels_the_session() {
        let (outcome, asked) = attempt(&[SECRET, WRONG]);
        assert!(matches!(outcome, Err(LoginError::Refused)));
        assert_eq!(
            asked.last().map(String::as_str),
            Some(r#"{"type":"cancel_session"}"#)
        );
    }

    #[test]
    fn a_second_question_cannot_be_answered() {
        let (outcome, asked) = attempt(&[SECRET, SECRET]);
        assert!(matches!(outcome, Err(LoginError::Unanswerable(q)) if q == "Password:"));
        assert_eq!(asked.len(), 3);
    }

    #[test]
    fn sessions_come_from_their_desktop_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let write = |name: &str, text: &str| {
            std::fs::write(dir.path().join(name), text).expect("write");
        };
        write(
            "niri.desktop",
            "[Desktop Entry]\nName=Niri\nExec=niri-session\n",
        );
        write(
            "gone.desktop",
            "[Desktop Entry]\nName=Gone\nExec=x\nHidden=true\n",
        );
        write("notes.txt", "[Desktop Entry]\nExec=x\n");
        let found = sessions(&[dir.path().to_owned()]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Niri");
        assert_eq!(found[0].command, ["niri-session"]);
    }
}
