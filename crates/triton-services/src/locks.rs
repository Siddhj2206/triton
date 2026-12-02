//! Caps Lock and Num Lock, from the keyboard lights the kernel keeps in
//! `/sys/class/leds` (dux-shell's `capsLockState`). The lights carry no
//! change events, so they are read a few times a second.

use std::path::Path;
use std::time::Duration;

use crate::model::{Locks, Update};
use crate::runtime::Sink;

const LEDS: &str = "/sys/class/leds";

/// Quick enough to answer the key, slow enough to cost nothing.
const EVERY: Duration = Duration::from_millis(250);

/// Whether any keyboard has the `kind` light (`capslock`, `numlock`) on;
/// `None` when no keyboard has one.
fn lit(dir: &Path, kind: &str) -> Option<bool> {
    let suffix = format!("::{kind}");
    let mut seen = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().ends_with(&suffix) {
            continue;
        }
        let on = std::fs::read_to_string(entry.path().join("brightness"))
            .is_ok_and(|v| v.trim().parse::<u32>().is_ok_and(|b| b > 0));
        seen = Some(seen.unwrap_or(false) || on);
    }
    seen
}

pub(crate) fn read(dir: &Path) -> Locks {
    Locks {
        caps: lit(dir, "capslock"),
        num: lit(dir, "numlock"),
    }
}

pub(crate) async fn watch(sink: Sink) {
    let dir = Path::new(LEDS);
    let mut last = None;
    let mut tick = tokio::time::interval(EVERY);
    loop {
        tick.tick().await;
        let now = read(dir);
        if now.caps.is_none() && now.num.is_none() {
            return;
        }
        if last != Some(now) {
            sink.update(Update::Locks(now));
            last = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_keyboard_with_the_light_on_counts() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, value) in [
            ("input2::capslock", "0"),
            ("input10::capslock", "1"),
            ("input2::numlock", "0"),
            ("asus::kbd_backlight", "3"),
        ] {
            let led = dir.path().join(name);
            std::fs::create_dir(&led).expect("led");
            std::fs::write(led.join("brightness"), value).expect("brightness");
        }
        assert_eq!(
            read(dir.path()),
            Locks {
                caps: Some(true),
                num: Some(false)
            }
        );
        assert_eq!(lit(dir.path(), "scrolllock"), None);
    }
}
