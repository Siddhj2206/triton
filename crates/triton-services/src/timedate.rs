//! The time zone and network time (`systemd-timedated`), and where the machine
//! is (`GeoClue`) for choosing the zone by itself.

use futures_util::StreamExt as _;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::OwnedObjectPath;
use zbus::{Connection, MatchRule, MessageStream, Variant, message};

use crate::dbus::{self, Changes};
use crate::model::{Command, TimeState, Update};
use crate::model::{Coordinates, Event, Failure};
use crate::runtime::{Shown, Sink};

const TIMEDATE: &str = "org.freedesktop.timedate1";
const PATH: &str = "/org/freedesktop/timedate1";
const GEOCLUE: &str = "org.freedesktop.GeoClue2";
const CLIENT: &str = "org.freedesktop.GeoClue2.Client";
/// `GCLUE_ACCURACY_LEVEL_CITY`.
const CITY: u32 = 4;
const LOCATE_WAIT: Duration = Duration::from_secs(30);

/// `start`: start timedated if it has exited, as it does when idle.
async fn read(conn: &Connection, start: bool) -> Option<TimeState> {
    let props = if start {
        dbus::get_all(conn, TIMEDATE, PATH, TIMEDATE).await
    } else {
        dbus::get_all_running(conn, TIMEDATE, PATH, TIMEDATE).await
    };
    let props = props
        .inspect_err(|err| debug!(%err, "timedated unavailable"))
        .ok()?;
    Some(TimeState {
        zone: dbus::string(&props, "Timezone")?,
        ntp: dbus::boolean(&props, "NTP"),
        can_ntp: dbus::boolean(&props, "CanNTP"),
    })
}

/// Latitude and longitude, to the nearest city.
async fn locate(conn: &Connection) -> zbus::Result<(f64, f64)> {
    let client: OwnedObjectPath = dbus::call(
        conn,
        GEOCLUE,
        "/org/freedesktop/GeoClue2/Manager",
        "org.freedesktop.GeoClue2.Manager",
        "GetClient",
        &(),
    )
    .await?;
    let path = client.as_str();
    for (name, value) in [
        ("DesktopId", Variant::from("triton")),
        ("RequestedAccuracyLevel", Variant::from(CITY)),
    ] {
        dbus::set_property(conn, GEOCLUE, path, CLIENT, name, value).await?;
    }
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(GEOCLUE)
        .path(path)
        .member("LocationUpdated")
        .build()?;
    let mut updates = MessageStream::for_match_rule(rule, conn, None).await?;
    let started: () = dbus::call(conn, GEOCLUE, path, CLIENT, "Start", &()).await?;
    let () = started;
    let signal = tokio::time::timeout(LOCATE_WAIT, updates.next())
        .await
        .ok()
        .flatten()
        .ok_or_else(|| zbus::Error::Failure("no location in time".to_owned()))??;
    let (_, at): (OwnedObjectPath, OwnedObjectPath) = signal.body().deserialize()?;
    let props = dbus::get_all(
        conn,
        GEOCLUE,
        at.as_str(),
        "org.freedesktop.GeoClue2.Location",
    )
    .await?;
    let stopped: zbus::Result<()> = dbus::call(conn, GEOCLUE, path, CLIENT, "Stop", &()).await;
    if let Err(err) = stopped {
        debug!(%err, "stopping the location client");
    }
    match (
        dbus::double(&props, "Latitude"),
        dbus::double(&props, "Longitude"),
    ) {
        (Some(latitude), Some(longitude)) => Ok((latitude, longitude)),
        _ => Err(zbus::Error::Failure("no coordinates".to_owned())),
    }
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut changes = match Changes::on_demand(&conn, TIMEDATE).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch timedated");
            return;
        }
    };
    let mut shown = Shown::new(sink.clone(), Update::Time);
    shown.show(read(&conn, true).await);
    loop {
        let asked = tokio::select! {
            more = changes.next() => {
                if !more {
                    return;
                }
                false
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                // The last argument lets polkit ask.
                let done: zbus::Result<()> = match command {
                    Command::SetTimezone(zone) => {
                        dbus::call(&conn, TIMEDATE, PATH, TIMEDATE, "SetTimezone", &(zone, true))
                            .await
                    }
                    Command::SetNtp(on) => {
                        dbus::call(&conn, TIMEDATE, PATH, TIMEDATE, "SetNTP", &(on, true)).await
                    }
                    Command::Locate => {
                        let conn = conn.clone();
                        let sink = sink.clone();
                        // Finding out takes a while; nothing waits for it.
                        tokio::spawn(async move {
                            match locate(&conn).await {
                                Ok((latitude, longitude)) => sink.event(Event::Located(
                                    Coordinates { latitude, longitude },
                                )),
                                Err(err) => {
                                    warn!(%err, "cannot find the location");
                                    sink.event(Event::Failed(Failure::Location));
                                }
                            }
                        });
                        Ok(())
                    }
                    other => {
                        debug!(?other, "not a time command");
                        Ok(())
                    }
                };
                if let Err(err) = done {
                    warn!(%err, "cannot change the time settings");
                    sink.event(Event::Failed(Failure::Time));
                }
                true
            }
        };
        // A change seen from timedated means it is running; reading it gone
        // keeps what it last said.
        match read(&conn, asked).await {
            Some(time) => shown.show(Some(time)),
            None if asked => shown.show(None),
            None => {}
        }
    }
}
