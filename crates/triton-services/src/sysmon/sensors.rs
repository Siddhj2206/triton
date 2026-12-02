//! Temperatures, fans and power from the kernel's hardware monitors
//! (`/sys/class/hwmon`), as `sensors` lists them.

use std::path::Path;

use super::{Celsius, Sensor, SensorKind};

fn read_trim(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned())
}

/// Every reading of every chip, by chip then label.
pub(super) fn read(sys: &Path) -> Vec<Sensor> {
    let Ok(chips) = std::fs::read_dir(sys.join("class/hwmon")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for chip in chips.flatten().map(|e| e.path()) {
        let Some(name) = read_trim(&chip.join("name")) else {
            continue;
        };
        let Ok(files) = std::fs::read_dir(&chip) else {
            continue;
        };
        for file in files.flatten() {
            let file = file.file_name();
            let Some(file) = file.to_str() else { continue };
            let Some(base) = file.strip_suffix("_input") else {
                continue;
            };
            let (kind, scale) = if base.starts_with("temp") {
                // Millidegrees, kept in tenths.
                (SensorKind::Temperature, 100)
            } else if base.starts_with("fan") {
                (SensorKind::Fan, 1)
            } else if base.starts_with("power") {
                // Microwatts, kept in milliwatts.
                (SensorKind::Power, 1000)
            } else {
                continue;
            };
            let Some(value) = read_trim(&chip.join(file)).and_then(|v| v.parse::<i64>().ok())
            else {
                continue;
            };
            let label =
                read_trim(&chip.join(format!("{base}_label"))).unwrap_or_else(|| base.to_owned());
            out.push(Sensor {
                chip: name.clone(),
                label,
                kind,
                value: value / scale,
            });
        }
    }
    out.sort_by(|a, b| (&a.chip, &a.label).cmp(&(&b.chip, &b.label)));
    out
}

/// The processor's temperature: the package as AMD and Intel report it.
pub(super) fn cpu_temp(sensors: &[Sensor]) -> Option<Celsius> {
    let temp = |chip: &str, label: Option<&str>| {
        sensors
            .iter()
            .find(|s| {
                s.kind == SensorKind::Temperature
                    && s.chip == chip
                    && label.is_none_or(|l| s.label == l)
            })
            .and_then(|s| Celsius::try_from(s.value).ok())
    };
    temp("k10temp", Some("Tctl"))
        .or_else(|| temp("k10temp", None))
        .or_else(|| temp("zenpower", None))
        .or_else(|| temp("coretemp", Some("Package id 0")))
        .or_else(|| temp("coretemp", None))
        .or_else(|| temp("cpu_thermal", None))
        .or_else(|| temp("acpitz", None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_give_labelled_readings_in_plain_units() {
        let root = tempfile::tempdir().unwrap();
        let chip = root.path().join("class/hwmon/hwmon3");
        std::fs::create_dir_all(&chip).unwrap();
        std::fs::write(chip.join("name"), "k10temp\n").unwrap();
        std::fs::write(chip.join("temp1_input"), "52375\n").unwrap();
        std::fs::write(chip.join("temp1_label"), "Tctl\n").unwrap();
        std::fs::write(chip.join("fan1_input"), "2400\n").unwrap();
        std::fs::write(chip.join("power1_input"), "12500000\n").unwrap();
        let read = read(root.path());
        assert_eq!(read.len(), 3);
        assert_eq!(cpu_temp(&read), Some(523));
        let power = read.iter().find(|s| s.kind == SensorKind::Power).unwrap();
        assert_eq!(power.value, 12_500, "milliwatts");
    }
}
