//! What is watching: the camera, from `PipeWire` as GNOME's
//! `Shell.CameraMonitor` reads it, and location, from GeoClue's `InUse`
//! (`status/camera.js`, `status/location.js`).

use std::collections::HashMap;
use std::io::BufReader;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;
use tracing::debug;
use zbus::Connection;

use crate::dbus::{self, Changes};
use crate::model::Update;
use crate::runtime::{Shown, Sink};

const GEOCLUE: &str = "org.freedesktop.GeoClue2";
const GEOCLUE_MANAGER: &str = "/org/freedesktop/GeoClue2/Manager";
const GEOCLUE_IFACE: &str = "org.freedesktop.GeoClue2.Manager";

/// How long to wait before starting `pw-dump` again once it ends.
const RETRY: Duration = Duration::from_secs(5);

/// Cameras by `PipeWire` id, and whether each is streaming.
#[derive(Debug, Default)]
struct Cameras(HashMap<u64, bool>);

impl Cameras {
    /// Take one batch of `pw-dump` objects.
    fn apply(&mut self, objects: &[Value]) {
        for object in objects {
            let Some(id) = object.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let info = object.get("info").filter(|i| !i.is_null());
            let Some(info) = info else {
                self.0.remove(&id);
                continue;
            };
            if object.get("type").and_then(Value::as_str) != Some("PipeWire:Interface:Node") {
                continue;
            }
            let props = info.get("props");
            let text = |key| props.and_then(|p| p.get(key)).and_then(Value::as_str);
            let camera = match (text("media.role"), text("device.api"), text("media.class")) {
                (Some(role), ..) => role == "Camera",
                (_, Some(api), Some("Video/Source")) => matches!(api, "v4l2" | "libcamera"),
                // An update that leaves the properties out keeps what it was.
                _ => self.0.contains_key(&id),
            };
            if !camera {
                self.0.remove(&id);
                continue;
            }
            let running = match info.get("state").and_then(Value::as_str) {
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

/// Follow `pw-dump --monitor`, read on a blocking thread since it never
/// ends, starting it again a while after it does.
pub(crate) async fn watch_camera(sink: Sink) {
    loop {
        let watching = sink.clone();
        let ran = tokio::task::spawn_blocking(move || follow_camera(&watching)).await;
        // Without pw-dump there is nothing to try again.
        if !ran.unwrap_or(false) {
            return;
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// `false` when `pw-dump` cannot be started.
fn follow_camera(sink: &Sink) -> bool {
    let child = Command::new("pw-dump")
        .arg("--monitor")
        .arg("--no-colors")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(err) => {
            debug!(%err, "pw-dump is not there; no camera indicator");
            return false;
        }
    };
    let Some(stdout) = child.stdout.take() else {
        return false;
    };
    let mut cameras = Cameras::default();
    let mut shown = None;
    let batches =
        serde_json::Deserializer::from_reader(BufReader::new(stdout)).into_iter::<Vec<Value>>();
    for batch in batches {
        let Ok(batch) = batch else { break };
        cameras.apply(&batch);
        let in_use = cameras.in_use();
        if shown != Some(in_use) {
            shown = Some(in_use);
            sink.update(Update::Camera(in_use));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    sink.update(Update::Camera(false));
    true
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
        let dump: Vec<Value> = serde_json::from_str(
            r#"[{"id":73,"type":"PipeWire:Interface:Node","info":{"state":"suspended",
                "props":{"media.class":"Video/Source","media.role":"Camera"}}},
               {"id":80,"type":"PipeWire:Interface:Node","info":{"state":"running",
                "props":{"media.class":"Video/Source","node.name":"niri"}}}]"#,
        )
        .expect("json");
        cameras.apply(&dump);
        assert!(!cameras.in_use(), "a screencast is not the camera");
        let update: Vec<Value> = serde_json::from_str(
            r#"[{"id":73,"type":"PipeWire:Interface:Node","info":{"state":"running"}}]"#,
        )
        .expect("json");
        cameras.apply(&update);
        assert!(cameras.in_use());
        let gone: Vec<Value> = serde_json::from_str(r#"[{"id":73,"info":null}]"#).expect("json");
        cameras.apply(&gone);
        assert!(!cameras.in_use());
    }
}
