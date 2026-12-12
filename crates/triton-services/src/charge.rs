//! The battery's charge limit, in sysfs. `UPower` can only switch the
//! hardware database's own threshold on, so this writes the number asked for,
//! as root through `pkexec`, and has `tmpfiles.d` write it again at boot.

use std::path::{Path, PathBuf};

use tracing::warn;

const FILE: &str = "charge_control_end_threshold";
/// `$1` the sysfs file, `$2` the percent, `$3` the `tmpfiles.d` entry.
const SCRIPT: &str = r#"set -e
echo "$2" > "$1"
if [ "$2" -lt 100 ]; then
    printf 'w %s - - - - %s\n' "$1" "$2" > "$3"
else
    rm -f "$3"
fi"#;

/// Where the limit is read and how it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChargeControl {
    pub supplies: PathBuf,
    /// Runs what follows as root.
    pub elevate: PathBuf,
    pub keep: PathBuf,
}

impl Default for ChargeControl {
    fn default() -> Self {
        Self {
            supplies: PathBuf::from("/sys/class/power_supply"),
            elevate: PathBuf::from("pkexec"),
            keep: PathBuf::from("/etc/tmpfiles.d/triton-charge-limit.conf"),
        }
    }
}

fn says(path: &Path, word: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| text.trim() == word)
}

impl ChargeControl {
    /// The machine's own battery's limit file, not a mouse's.
    fn file(&self) -> Option<PathBuf> {
        let mut supplies: Vec<PathBuf> = std::fs::read_dir(&self.supplies)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|dir| says(&dir.join("type"), "Battery"))
            .filter(|dir| !says(&dir.join("scope"), "Device"))
            .map(|dir| dir.join(FILE))
            .filter(|file| file.is_file())
            .collect();
        supplies.sort();
        supplies.into_iter().next()
    }

    pub(crate) fn read(&self) -> Option<u8> {
        let text = std::fs::read_to_string(self.file()?).ok()?;
        text.trim().parse().ok()
    }

    /// Ask for `percent`; the user may be prompted for a password.
    pub(crate) async fn write(&self, percent: u8) -> bool {
        let Some(file) = self.file() else {
            return false;
        };
        let status = tokio::process::Command::new(&self.elevate)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .env("LC_ALL", "C")
            .args(["sh", "-c", SCRIPT, "sh"])
            .arg(file)
            .arg(percent.clamp(50, 100).to_string())
            .arg(&self.keep)
            .status()
            .await;
        let set = status.as_ref().is_ok_and(std::process::ExitStatus::success);
        if !set {
            warn!(?status, "the charge limit was not set");
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_limit_is_written_and_kept_until_lifted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let battery = dir.path().join("supplies/BAT0");
        std::fs::create_dir_all(&battery).expect("dir");
        std::fs::write(battery.join("type"), "Battery\n").expect("write");
        std::fs::write(battery.join(FILE), "100\n").expect("write");
        let control = ChargeControl {
            supplies: dir.path().join("supplies"),
            elevate: PathBuf::from("env"),
            keep: dir.path().join("keep.conf"),
        };
        control.write(90).await;
        assert_eq!(control.read(), Some(90));
        let kept = std::fs::read_to_string(&control.keep).expect("kept");
        assert!(kept.starts_with("w /") && kept.ends_with(" 90\n"), "{kept}");
        control.write(100).await;
        assert!(!control.keep.exists());
    }
}
