//! How each drive is wearing, from `UDisks2`'s SMART readings: NVMe
//! controllers and ATA drives (GNOME Disks' "SMART Data").

use std::collections::HashMap;

use zbus::Connection;

use super::{Celsius, DriveHealth};
use crate::dbus;

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
const ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";

/// Kelvin, as `UDisks2` gives it, in tenths of a degree Celsius.
fn celsius(kelvin: f64) -> Option<Celsius> {
    (kelvin > 0.0).then(|| ((kelvin - 273.15) * 10.0).round() as Celsius)
}

fn u64_of(props: &dbus::Props, name: &str) -> Option<u64> {
    props.get(name).and_then(|v| v.downcast_ref::<u64>().ok())
}

fn u16_of(props: &dbus::Props, name: &str) -> Option<u16> {
    props.get(name).and_then(|v| v.downcast_ref::<u16>().ok())
}

fn strings(props: &dbus::Props, name: &str) -> Vec<String> {
    props
        .get(name)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
}

/// The NVMe warnings in words.
fn warning(code: &str) -> String {
    match code {
        "spare" => "Spare blocks running low",
        "temperature" => "Too hot",
        "degraded" => "Reliability degraded",
        "readonly" => "Read-only",
        "volatile_mem" => "Volatile memory backup failed",
        "pmr_readonly" => "Persistent memory read-only",
        other => other,
    }
    .to_owned()
}

/// Every drive `UDisks2` knows that reports SMART.
pub(super) async fn read(conn: &Connection) -> Vec<DriveHealth> {
    let Ok(objects) = dbus::managed_objects(conn, UDISKS, ROOT).await else {
        return Vec::new();
    };
    // Each drive's whole-disk block device, for its kernel name.
    let mut names: HashMap<String, String> = HashMap::new();
    for interfaces in objects.values() {
        let Some(block) = interfaces.get(BLOCK) else {
            continue;
        };
        if interfaces.contains_key(PARTITION) {
            continue;
        }
        let (Some(drive), Some(device)) = (
            dbus::object_path(block, "Drive"),
            dbus::bytes(block, "Device"),
        ) else {
            continue;
        };
        let device = String::from_utf8_lossy(device.strip_suffix(&[0]).unwrap_or(&device))
            .trim_start_matches("/dev/")
            .to_owned();
        names.entry(drive).or_insert(device);
    }
    let mut out = Vec::new();
    for (path, interfaces) in &objects {
        let Some(drive) = interfaces.get(DRIVE) else {
            continue;
        };
        let name = names.get(path.as_str()).cloned().unwrap_or_default();
        let model = dbus::string(drive, "Model").filter(|m| !m.is_empty());
        if let Some(nvme) = interfaces.get(NVME) {
            let mut health = DriveHealth {
                name,
                model,
                temp: u16_of(nvme, "SmartTemperature").and_then(|k| celsius(f64::from(k))),
                power_on_hours: u64_of(nvme, "SmartPowerOnHours"),
                warnings: strings(nvme, "SmartCriticalWarning")
                    .iter()
                    .map(|w| warning(w))
                    .collect(),
                ..DriveHealth::default()
            };
            // The wear figures take a call; the drive answers it to anyone at
            // the seat.
            let attributes: zbus::Result<dbus::Props> = dbus::call(
                conn,
                UDISKS,
                path.as_str(),
                NVME,
                "SmartGetAttributes",
                &(HashMap::<&str, zbus::Variant<'_>>::new(),),
            )
            .await;
            if let Ok(attributes) = attributes {
                health.used = dbus::byte(&attributes, "percent_used");
                health.spare = dbus::byte(&attributes, "avail_spare");
                health.media_errors = u64_of(&attributes, "media_errors");
                health.unsafe_shutdowns = u64_of(&attributes, "unsafe_shutdowns");
                health.power_cycles = u64_of(&attributes, "power_cycles");
            }
            out.push(health);
        } else if let Some(ata) = interfaces.get(ATA) {
            if !dbus::boolean(ata, "SmartSupported") {
                continue;
            }
            let failing = dbus::boolean(ata, "SmartFailing");
            out.push(DriveHealth {
                name,
                model,
                temp: dbus::double(ata, "SmartTemperature").and_then(celsius),
                power_on_hours: u64_of(ata, "SmartPowerOnSeconds").map(|s| s / 3600),
                warnings: if failing {
                    vec!["Failing".to_owned()]
                } else {
                    Vec::new()
                },
                ..DriveHealth::default()
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kelvin_reads_as_tenths_of_a_degree() {
        assert_eq!(celsius(328.0), Some(549));
        assert_eq!(celsius(0.0), None);
        assert_eq!(warning("spare"), "Spare blocks running low");
    }
}

#[cfg(test)]
mod real {
    #[test]
    #[ignore = "reads the real system bus"]
    fn the_real_drives_report_health() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let conn = zbus::Connection::system().await.unwrap();
            let list = super::read(&conn).await;
            println!("{list:#?}");
            assert!(!list.is_empty());
        });
    }
}
