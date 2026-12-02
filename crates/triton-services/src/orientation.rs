//! Which way up the machine is held, from `iio-sensor-proxy`'s accelerometer,
//! for turning the built-in screen as mutter's orientation manager does.

use tracing::{debug, warn};
use zbus::Connection;

use crate::dbus::{self, Changes};
use crate::model::{Orientation, Update};
use crate::runtime::Sink;

const SERVICE: &str = "net.hadess.SensorProxy";
const PATH: &str = "/net/hadess/SensorProxy";

fn parse(name: &str) -> Option<Orientation> {
    match name {
        "normal" => Some(Orientation::Normal),
        "bottom-up" => Some(Orientation::BottomUp),
        "left-up" => Some(Orientation::LeftUp),
        "right-up" => Some(Orientation::RightUp),
        _ => None,
    }
}

/// `None` without an accelerometer; `Some(None)` while it has no reading.
async fn read(conn: &Connection) -> Option<Option<Orientation>> {
    let props = dbus::get_all(conn, SERVICE, PATH, SERVICE).await.ok()?;
    if !dbus::boolean(&props, "HasAccelerometer") {
        return None;
    }
    // Readings come only to those who claimed it; claiming again is harmless.
    let claimed: zbus::Result<()> =
        dbus::call(conn, SERVICE, PATH, SERVICE, "ClaimAccelerometer", &()).await;
    if let Err(err) = claimed {
        warn!(%err, "cannot claim the accelerometer");
    }
    Some(dbus::string(&props, "AccelerometerOrientation").and_then(|o| parse(&o)))
}

pub(crate) async fn run(conn: Connection, sink: Sink) {
    let mut changes = match Changes::watch(&conn, SERVICE).await {
        Ok(changes) => changes,
        Err(err) => {
            debug!(%err, "cannot watch the sensor proxy");
            return;
        }
    };
    let mut last = None;
    loop {
        let now = read(&conn).await;
        let shown = now.map(|o| o.unwrap_or_default());
        // No reading yet keeps the last one.
        if now != Some(None) && shown != last {
            last = shown;
            sink.update(Update::Orientation(shown));
        }
        if !changes.next().await {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_proxy_names() {
        assert_eq!(parse("left-up"), Some(Orientation::LeftUp));
        assert_eq!(parse("undefined"), None);
    }
}
