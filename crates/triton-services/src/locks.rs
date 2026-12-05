//! Caps Lock and Num Lock, from the keyboard lights the kernel keeps in
//! `/sys/class/leds` (dux-shell's `capsLockState`). The lights carry no
//! change events (no `sysfs_notify`, no inotify), niri's IPC carries no lock
//! state, and the shell hears `wl_keyboard.modifiers` only while it has the
//! keyboard, so the lights are read a few times a second: from files opened
//! once, without listing the directory each time.

use std::fs::File;
use std::os::unix::fs::FileExt as _;
use std::path::Path;
use std::time::Duration;

use crate::model::{Locks, Update};
use crate::runtime::Sink;

const LEDS: &str = "/sys/class/leds";

/// Quick enough to answer the key, slow enough to cost nothing.
const EVERY: Duration = Duration::from_millis(250);
/// How often to look for keyboards plugged in or out.
const RESCAN: u32 = 40;

/// The `brightness` file of each keyboard's lights of one kind.
#[derive(Debug, Default)]
struct Lights(Vec<File>);

impl Lights {
    /// The `kind` lights (`capslock`, `numlock`) of every keyboard.
    fn find(dir: &Path, kind: &str) -> Self {
        let suffix = format!("::{kind}");
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Self::default();
        };
        Self(
            entries
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(&suffix))
                .filter_map(|e| File::open(e.path().join("brightness")).ok())
                .collect(),
        )
    }

    /// Whether any is on; `None` when there is none.
    fn lit(&self) -> Option<bool> {
        if self.0.is_empty() {
            return None;
        }
        Some(self.0.iter().any(|file| {
            let mut buf = [0_u8; 8];
            let read = file.read_at(&mut buf, 0).unwrap_or(0);
            std::str::from_utf8(&buf[..read])
                .ok()
                .and_then(|v| v.trim().parse::<u32>().ok())
                .is_some_and(|b| b > 0)
        }))
    }
}

/// The lights of every keyboard.
struct Keyboards {
    caps: Lights,
    num: Lights,
}

impl Keyboards {
    fn find(dir: &Path) -> Self {
        Self {
            caps: Lights::find(dir, "capslock"),
            num: Lights::find(dir, "numlock"),
        }
    }

    fn read(&self) -> Locks {
        Locks {
            caps: self.caps.lit(),
            num: self.num.lit(),
        }
    }
}

pub(crate) async fn watch(sink: Sink) {
    let dir = Path::new(LEDS);
    let mut keyboards = Keyboards::find(dir);
    let mut last = None;
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut turn = 0_u32;
    loop {
        let now = keyboards.read();
        if now.caps.is_none() && now.num.is_none() {
            if last.is_some() && last != Some(now) {
                sink.update(Update::Locks(now));
                last = Some(now);
            }
            // No keyboard lights right now: sleep until the next hotplug rescan.
            tokio::time::sleep(EVERY * RESCAN).await;
            keyboards = Keyboards::find(dir);
            turn = 0;
            tick.reset();
            continue;
        }
        if last != Some(now) {
            sink.update(Update::Locks(now));
            last = Some(now);
        }
        tick.tick().await;
        turn = (turn + 1) % RESCAN;
        if turn == 0 {
            keyboards = Keyboards::find(dir);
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
        let keyboards = Keyboards::find(dir.path());
        assert_eq!(
            keyboards.read(),
            Locks {
                caps: Some(true),
                num: Some(false)
            }
        );
        std::fs::write(dir.path().join("input10::capslock/brightness"), "0").expect("write");
        assert_eq!(
            keyboards.read().caps,
            Some(false),
            "read again from the open file"
        );
        assert_eq!(Lights::find(dir.path(), "scrolllock").lit(), None);
    }
}
