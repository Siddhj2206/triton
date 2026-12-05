//! Temperatures, fans and power from the kernel's hardware monitors
//! (`/sys/class/hwmon`), as `sensors` lists them.

use std::path::Path;

use super::{Celsius, Sensor, SensorKind};

fn read_trim(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned())
}

/// The chips [`cpu_temp`] looks in.
pub(super) const CPU_CHIPS: &[&str] = &["k10temp", "zenpower", "coretemp", "cpu_thermal", "acpitz"];
/// Drives' own sensors: each read is a command the drive wakes for.
pub(super) const DRIVE_CHIPS: &[&str] = &["nvme", "drivetemp"];

/// Which chips [`read`] opens.
#[derive(Debug, Clone, Copy)]
pub(super) enum Chips<'a> {
    #[cfg(test)]
    All,
    Only(&'a [&'a str]),
    /// Every chip but these: their readings are not opened at all.
    Except(&'a [&'a str]),
}

impl Chips<'_> {
    fn wants(self, name: &str) -> bool {
        match self {
            #[cfg(test)]
            Self::All => true,
            Self::Only(only) => only.contains(&name),
            Self::Except(except) => !except.contains(&name),
        }
    }
}

/// Every reading of the chips `which` names.
pub(super) fn read(sys: &Path, which: Chips<'_>) -> Vec<Sensor> {
    let Ok(chips) = std::fs::read_dir(sys.join("class/hwmon")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for chip in chips.flatten().map(|e| e.path()) {
        let Some(name) = read_trim(&chip.join("name")) else {
            continue;
        };
        if !which.wants(&name) {
            continue;
        }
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
        let drive = root.path().join("class/hwmon/hwmon4");
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("name"), "nvme\n").unwrap();
        std::fs::write(drive.join("temp1_input"), "40850\n").unwrap();
        let read_all = read(root.path(), Chips::All);
        assert_eq!(read_all.len(), 4);
        assert_eq!(cpu_temp(&read_all), Some(523));
        let power = read_all
            .iter()
            .find(|s| s.kind == SensorKind::Power)
            .unwrap();
        assert_eq!(power.value, 12_500, "milliwatts");
        // For the bar, the drive is not asked.
        let cpu_only = read(root.path(), Chips::Only(CPU_CHIPS));
        assert!(cpu_only.iter().all(|s| s.chip == "k10temp"));
        assert_eq!(cpu_temp(&cpu_only), Some(523));
    }

    #[test]
    fn excluded_chips_are_not_read() {
        let root = tempfile::tempdir().unwrap();
        let chip = |dir: &str, name: &str| {
            let chip = root.path().join("class/hwmon").join(dir);
            std::fs::create_dir_all(&chip).unwrap();
            std::fs::write(chip.join("name"), format!("{name}\n")).unwrap();
            chip
        };
        let board = chip("hwmon1", "nct6775");
        std::fs::write(board.join("fan2_input"), "900\n").unwrap();
        let drive = chip("hwmon2", "nvme");
        std::fs::write(drive.join("temp1_input"), "40850\n").unwrap();
        let cpu = chip("hwmon3", "k10temp");
        std::fs::write(cpu.join("temp1_input"), "52375\n").unwrap();

        let except = [CPU_CHIPS, DRIVE_CHIPS].concat();
        let other = read(root.path(), Chips::Except(&except));
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].chip, "nct6775");
        assert_eq!(read(root.path(), Chips::All).len(), 3);
    }
}
