//! What is watching: the camera, from `PipeWire` as GNOME's
//! `Shell.CameraMonitor` reads it, and location, from GeoClue's `InUse`
//! (`status/camera.js`, `status/location.js`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tracing::debug;
use zbus::Connection;

use crate::dbus::{self, Changes};
use crate::model::Update;
use crate::runtime::{Shown, Sink};

const GEOCLUE: &str = "org.freedesktop.GeoClue2";
const GEOCLUE_MANAGER: &str = "/org/freedesktop/GeoClue2/Manager";
const GEOCLUE_IFACE: &str = "org.freedesktop.GeoClue2.Manager";

/// How long to wait before starting `pw-dump` again once it ends, doubling
/// while it keeps ending at once (`PipeWire` is down), as sound does.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MOST: Duration = Duration::from_secs(30);
/// A run this long was a working one: the next wait starts short again.
const RAN_WELL: Duration = Duration::from_secs(30);

/// One object of a `pw-dump` batch, only as far as the camera needs it:
/// everything else in it (params, metadata, ports) is skipped unparsed.
#[derive(Debug, Deserialize)]
struct Object {
    id: u64,
    #[serde(rename = "type")]
    kind: Option<String>,
    /// Absent or `null` when the object is gone.
    info: Option<Info>,
}

#[derive(Debug, Deserialize)]
struct Info {
    state: Option<String>,
    props: Option<Props>,
}

#[derive(Debug, Deserialize)]
struct Props {
    #[serde(rename = "media.role")]
    role: Option<String>,
    #[serde(rename = "device.api")]
    api: Option<String>,
    #[serde(rename = "media.class")]
    class: Option<String>,
}

/// Cameras by `PipeWire` id, and whether each is streaming.
#[derive(Debug, Default)]
struct Cameras(HashMap<u64, bool>);

impl Cameras {
    /// Take one batch of `pw-dump` objects.
    fn apply(&mut self, objects: &[Object]) {
        for object in objects {
            let id = object.id;
            let Some(info) = &object.info else {
                self.0.remove(&id);
                continue;
            };
            if object.kind.as_deref() != Some("PipeWire:Interface:Node") {
                continue;
            }
            let props = info.props.as_ref();
            let camera = match (
                props.and_then(|p| p.role.as_deref()),
                props.and_then(|p| p.api.as_deref()),
                props.and_then(|p| p.class.as_deref()),
            ) {
                (Some(role), ..) => role == "Camera",
                (_, Some(api), Some("Video/Source")) => matches!(api, "v4l2" | "libcamera"),
                // An update that leaves the properties out keeps what it was.
                _ => self.0.contains_key(&id),
            };
            if !camera {
                self.0.remove(&id);
                continue;
            }
            let running = match info.state.as_deref() {
                Some(state) => state == "running",
                None => self.0.get(&id).copied().unwrap_or(false),
            };
            self.0.insert(id, running);
        }
    }

    fn in_use(&self) -> bool {
        self.0.values().any(|running| *running)
    }
}

/// Follow `pw-dump --monitor`, starting it again a while after it ends.
/// It is killed when this task is dropped, with the services.
pub(crate) async fn watch_camera(pw_dump: PathBuf, sink: Sink) {
    let mut retry = crate::runtime::Backoff::new(RETRY_FIRST, RETRY_MOST);
    loop {
        let started = tokio::time::Instant::now();
        // Without pw-dump there is nothing to try again.
        if !follow_camera(&pw_dump, &sink).await {
            return;
        }
        if started.elapsed() >= RAN_WELL {
            retry.reset();
        }
        tokio::time::sleep(retry.take()).await;
    }
}

/// `false` when `pw-dump` cannot be started.
async fn follow_camera(pw_dump: &Path, sink: &Sink) -> bool {
    let child = Command::new(pw_dump)
        .arg("--monitor")
        .arg("--no-colors")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(err) => {
            debug!(%err, "pw-dump is not there; no camera indicator");
            return false;
        }
    };
    let Some(mut stdout) = child.stdout.take() else {
        return false;
    };
    let mut cameras = Cameras::default();
    let mut batches = Batches::default();
    let mut shown = crate::runtime::Shown::new(sink.clone(), Update::Camera);
    let mut chunk = vec![0_u8; 64 * 1024];
    loop {
        let read = match stdout.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let Some(complete) = batches.push(&chunk[..read]) else {
            break;
        };
        for batch in complete {
            cameras.apply(&batch);
        }
        shown.show(cameras.in_use());
    }
    let _ = child.kill().await;
    sink.update(Update::Camera(false));
    true
}

/// The largest unfinished batch kept while the rest of it comes.
const MOST_PENDING: usize = 64 * 1024 * 1024;

/// `pw-dump`'s output as it comes, cut into the JSON arrays it writes one
/// after another.
#[derive(Debug, Default)]
struct Batches {
    pending: Vec<u8>,
    depth: usize,
    quoted: bool,
    escaped: bool,
}

impl Batches {
    /// Take more output; the batches it completes, or `None` once it is not
    /// JSON.
    fn push(&mut self, bytes: &[u8]) -> Option<Vec<Vec<Object>>> {
        // Frame arrays incrementally. Serde validates each complete array once.
        let mut complete = Vec::new();
        for &byte in bytes {
            if self.depth == 0 {
                if byte.is_ascii_whitespace() {
                    continue;
                }
                if byte != b'[' {
                    return None;
                }
            }
            self.pending.push(byte);
            if self.is_overfull() {
                return None;
            }
            if self.escaped {
                self.escaped = false;
            } else if self.quoted && byte == b'\\' {
                self.escaped = true;
            } else if byte == b'"' {
                self.quoted = !self.quoted;
            } else if !self.quoted {
                match byte {
                    b'[' => self.depth += 1,
                    b']' => {
                        self.depth -= 1;
                        if self.depth == 0 {
                            complete.push(serde_json::from_slice(&self.pending).ok()?);
                            self.pending.clear();
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(complete)
    }

    fn is_overfull(&self) -> bool {
        self.pending.len() > MOST_PENDING
    }
}

/// Never starts GeoClue: not running, it is not in use.
async fn location_in_use(conn: &Connection) -> bool {
    dbus::get_all_running(conn, GEOCLUE, GEOCLUE_MANAGER, GEOCLUE_IFACE)
        .await
        .is_ok_and(|props| dbus::boolean(&props, "InUse"))
}

/// Follow GeoClue's `InUse` while it runs. It starts when an app asks where
/// the machine is and exits when none does.
pub(crate) async fn watch_location(conn: Connection, sink: Sink) {
    let Ok(mut changes) = Changes::watch(&conn, GEOCLUE).await else {
        return;
    };
    let mut shown = Shown::new(sink, Update::Location);
    shown.show(location_in_use(&conn).await);
    while changes.next().await {
        shown.show(location_in_use(&conn).await);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_counts_while_it_streams() {
        let mut cameras = Cameras::default();
        let dump: Vec<Object> = serde_json::from_str(
            r#"[{"id":73,"type":"PipeWire:Interface:Node","info":{"state":"suspended",
                "props":{"media.class":"Video/Source","media.role":"Camera"}}},
               {"id":80,"type":"PipeWire:Interface:Node","info":{"state":"running",
                "props":{"media.class":"Video/Source","node.name":"niri"}}}]"#,
        )
        .expect("json");
        cameras.apply(&dump);
        assert!(!cameras.in_use(), "a screencast is not the camera");
        let update: Vec<Object> = serde_json::from_str(
            r#"[{"id":73,"type":"PipeWire:Interface:Node","info":{"state":"running"}}]"#,
        )
        .expect("json");
        cameras.apply(&update);
        assert!(cameras.in_use());
        let gone: Vec<Object> = serde_json::from_str(r#"[{"id":73,"info":null}]"#).expect("json");
        cameras.apply(&gone);
        assert!(!cameras.in_use());
    }

    #[test]
    fn batches_are_read_as_they_come_in_pieces() {
        let output = br#"[{"id":73,"type":"PipeWire:Interface:Node","info":{"state":"running",
            "props":{"media.role":"Camera"}}}]
            [{"id":73,"info":null}]
"#;
        let (first, rest) = output.split_at(40);
        let mut batches = Batches::default();
        assert!(
            batches.push(first).expect("json").is_empty(),
            "not whole yet"
        );
        let complete = batches.push(rest).expect("json");
        assert_eq!(complete.len(), 2);
        let mut cameras = Cameras::default();
        cameras.apply(&complete[0]);
        assert!(cameras.in_use());
        cameras.apply(&complete[1]);
        assert!(!cameras.in_use());
        assert!(batches.pending.iter().all(u8::is_ascii_whitespace));
        assert!(batches.push(b"not json").is_none());
    }

    #[test]
    fn framing_handles_escape_sequences_and_nested_arrays_byte_by_byte() {
        let mut batches = Batches::default();
        let mut result = Vec::new();
        for byte in br#"[{"id":1,"extra":["]","\\","\"["]}] []"# {
            result.extend(batches.push(&[*byte]).expect("valid batch"));
        }
        assert_eq!(result.len(), 2);
        assert_eq!(result[0][0].id, 1);
        assert!(result[1].is_empty());
    }

    #[test]
    fn the_rest_of_a_dump_is_skipped() {
        let dump: Vec<Object> = serde_json::from_str(
            r#"[{"id":31,"type":"PipeWire:Interface:Metadata","version":3,"permissions":["r"],
                "props":{"metadata.name":"default"},
                "metadata":[{"subject":0,"key":"default.audio.sink","value":{"name":"x"}}]},
               {"id":40,"type":"PipeWire:Interface:Node","info":{"max-input-ports":0,
                "state":"running","error":null,"params":{"Props":[{"volume":1.0}]},
                "props":{"media.class":"Video/Source","device.api":"v4l2","object.id":40}}}]"#,
        )
        .expect("json");
        let mut cameras = Cameras::default();
        cameras.apply(&dump);
        assert!(cameras.in_use());
    }
}
