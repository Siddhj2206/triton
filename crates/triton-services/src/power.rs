//! `UPower` (battery) and `power-profiles-daemon` (or `tuned-ppd`).

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;
use zbus::{OwnedVariant, Variant};

use crate::charge::ChargeControl;
use crate::dbus::{self, Changes, Props};
use crate::model::{Battery, Command, KeyboardLight, Power, PowerProfile, Update};
use crate::model::{Event, Failure};
use crate::runtime::{Sink, drain_latest};

const UPOWER: &str = "org.freedesktop.UPower";
const KBD_PATH: &str = "/org/freedesktop/UPower/KbdBacklight";
const KBD: &str = "org.freedesktop.UPower.KbdBacklight";
const DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const UPOWER_DEVICE: &str = "org.freedesktop.UPower.Device";
const PROFILES: &str = "org.freedesktop.UPower.PowerProfiles";
const PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
/// Who holds power saver, as power-profiles-daemon shows it.
const HOLDER: &str = "org.triton.Shell";

const TYPE_BATTERY: u32 = 2;
const STATE_CHARGING: u32 = 1;
const STATE_FULL: u32 = 4;
const STATE_PENDING_CHARGE: u32 = 5;

fn battery(props: &Props) -> Option<Battery> {
    if !dbus::boolean(props, "IsPresent") || dbus::unsigned(props, "Type") != Some(TYPE_BATTERY) {
        return None;
    }
    let state = dbus::unsigned(props, "State").unwrap_or(0);
    let charging = matches!(state, STATE_CHARGING | STATE_FULL | STATE_PENDING_CHARGE);
    let time = if state == STATE_CHARGING {
        dbus::int64(props, "TimeToFull")
    } else {
        dbus::int64(props, "TimeToEmpty")
    };
    Some(Battery {
        percent: dbus::double(props, "Percentage")
            .unwrap_or(0.0)
            .round()
            .clamp(0.0, 100.0) as u8,
        charging,
        seconds_left: time.and_then(|t| u64::try_from(t).ok()).filter(|t| *t > 0),
    })
}

fn profile_list(props: &Props) -> Vec<PowerProfile> {
    let Some(value) = props.get("Profiles").and_then(|v| v.try_clone().ok()) else {
        return Vec::new();
    };
    let Ok(entries) = Vec::<std::collections::HashMap<String, OwnedVariant>>::try_from(value)
    else {
        return Vec::new();
    };
    let mut profiles: Vec<PowerProfile> = entries
        .iter()
        .filter_map(|entry| dbus::string(entry, "Profile"))
        .filter_map(|name| PowerProfile::from_wire(&name))
        .collect();
    profiles.dedup();
    profiles
}

/// Its changes arrive as `UPower` signals like any other.
async fn keyboard_light(conn: &Connection) -> Option<KeyboardLight> {
    let get = async |method| -> Option<u8> {
        let value: zbus::Result<i32> = dbus::call(conn, UPOWER, KBD_PATH, KBD, method, &()).await;
        u8::try_from(value.ok()?).ok()
    };
    let max = get("GetMaxBrightness").await.filter(|max| *max > 0)?;
    let level = get("GetBrightness").await?.min(max);
    Some(KeyboardLight { level, max })
}

/// The hold on power saver for a low battery.
#[derive(Debug, Default)]
struct Saver {
    /// The shell asks for it.
    wanted: bool,
    /// power-profiles-daemon's cookie for it; gone with the daemon.
    cookie: Option<u32>,
}

impl Saver {
    fn held(&self) -> bool {
        self.cookie.is_some()
    }

    async fn hold(&mut self, conn: &Connection) {
        let reason = "The battery is low";
        let cookie: zbus::Result<u32> = dbus::call(
            conn,
            PROFILES,
            PROFILES_PATH,
            PROFILES,
            "HoldProfile",
            &("power-saver", reason, HOLDER),
        )
        .await;
        match cookie {
            Ok(cookie) => self.cookie = Some(cookie),
            Err(err) => warn!(%err, "holding power saver failed"),
        }
    }

    async fn release(&mut self, conn: &Connection) {
        let Some(cookie) = self.cookie.take() else {
            return;
        };
        let released: zbus::Result<()> = dbus::call(
            conn,
            PROFILES,
            PROFILES_PATH,
            PROFILES,
            "ReleaseProfile",
            &(cookie,),
        )
        .await;
        if let Err(err) = released {
            warn!(%err, "letting go of power saver failed");
        }
    }
}

async fn read(conn: &Connection, charge: &ChargeControl, held: bool) -> Power {
    let critical: zbus::Result<String> =
        dbus::call(conn, UPOWER, UPOWER_PATH, UPOWER, "GetCriticalAction", &()).await;
    let mut power = Power {
        charge_limit: charge.read(),
        keyboard_light: keyboard_light(conn).await,
        saver_held: held,
        critical_action: critical.ok().filter(|a| !a.is_empty()),
        ..Power::default()
    };
    match dbus::get_all(conn, UPOWER, DISPLAY_DEVICE, UPOWER_DEVICE).await {
        Ok(props) => power.battery = battery(&props),
        Err(err) => debug!(%err, "UPower unavailable"),
    }
    match dbus::get_all(conn, PROFILES, PROFILES_PATH, PROFILES).await {
        Ok(props) => {
            power.profiles = profile_list(&props);
            power.active_profile = dbus::string(&props, "ActiveProfile")
                .and_then(|name| PowerProfile::from_wire(&name));
        }
        Err(err) => debug!(%err, "power profiles unavailable"),
    }
    power
}

pub(crate) async fn run(
    conn: Connection,
    charge: ChargeControl,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut changes = match Changes::watch_all(&conn, &[UPOWER, PROFILES]).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch UPower");
            return;
        }
    };
    let mut saver = Saver::default();
    let mut restarted = false;
    let mut state = read(&conn, &charge, saver.held()).await;
    // The password prompt is answered while this waits.
    let (written_tx, mut written) = mpsc::channel(1);
    sink.update(Update::Power(state.clone()));

    loop {
        tokio::select! {
            alive = changes.next_with(|message| {
                // A daemon that restarts has forgotten the hold.
                if let Some((PROFILES, back)) = dbus::owner_changed(message)
                    .as_ref()
                    .map(|(name, back)| (name.as_str(), *back))
                {
                    saver.cookie = None;
                    restarted = back;
                }
            }) => {
                if !alive {
                    return;
                }
                if std::mem::take(&mut restarted) && saver.wanted {
                    saver.hold(&conn).await;
                }
            }
            // sysfs does not announce the write.
            Some(()) = written.recv() => {}
            command = commands.recv() => {
                let Some(first) = command else { return };
                // A slider drag becomes one write.
                for command in drain_latest(first, &mut commands) {
                    match command {
                        Command::SetPowerProfile(profile) => {
                            let set = dbus::set_property(
                                &conn,
                                PROFILES,
                                PROFILES_PATH,
                                PROFILES,
                                "ActiveProfile",
                                Variant::from(profile.wire_name()),
                            )
                            .await;
                            if let Err(err) = set {
                                warn!(%err, "setting the power profile failed");
                                sink.event(Event::Failed(Failure::PowerProfile));
                            }
                        }
                        Command::HoldPowerSaver(true) => {
                            saver.wanted = true;
                            if saver.cookie.is_none() {
                                saver.hold(&conn).await;
                            }
                        }
                        Command::HoldPowerSaver(false) => {
                            saver.wanted = false;
                            saver.release(&conn).await;
                        }
                        Command::SetKeyboardLight(level) => {
                            let set: zbus::Result<()> = dbus::call(
                                &conn,
                                UPOWER,
                                KBD_PATH,
                                KBD,
                                "SetBrightness",
                                &(i32::from(level),),
                            )
                            .await;
                            if let Err(err) = set {
                                warn!(%err, "setting the keyboard light failed");
                                sink.event(Event::Failed(Failure::Brightness));
                            }
                        }
                        Command::SetChargeLimit(percent) => {
                            let charge = charge.clone();
                            let written = written_tx.clone();
                            let failed = sink.clone();
                            tokio::spawn(async move {
                                if !charge.write(percent).await {
                                    failed.event(Event::Failed(Failure::ChargeLimit));
                                }
                                let _ = written.send(()).await;
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        let next = read(&conn, &charge, saver.held()).await;
        if next != state {
            state = next;
            sink.update(Update::Power(state.clone()));
        }
    }
}
