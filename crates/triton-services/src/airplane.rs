//! Airplane mode: every radio the kernel's rfkill switches know, blocked or
//! not. `rfkill` changes them and reports changes; `/sys/class/rfkill` says
//! where they stand. The seat's user may do both without asking anyone.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout};
use tokio::sync::mpsc;
use tracing::warn;

use crate::model::{Command, Update};
use crate::model::{Event, Failure};
use crate::runtime::Sink;

/// `None` without a radio. On once each of them is blocked, by software or by a
/// switch on the machine.
fn read(root: &Path) -> Option<bool> {
    let blocked = |radio: &Path, file| {
        std::fs::read_to_string(radio.join(file)).is_ok_and(|value| value.trim() == "1")
    };
    let radios: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    (!radios.is_empty()).then(|| {
        radios
            .iter()
            .all(|radio| blocked(radio, "soft") || blocked(radio, "hard"))
    })
}

/// The running `rfkill event`; killed when dropped.
struct Watch {
    _child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

fn watch(rfkill: &Path) -> std::io::Result<Watch> {
    let mut child = tokio::process::Command::new(rfkill)
        .arg("event")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("rfkill event has no stdout"))?;
    Ok(Watch {
        _child: child,
        lines: BufReader::new(stdout).lines(),
    })
}

/// The next change; `None` once the watch ends.
async fn next_event(watch: &mut Option<Watch>) -> Option<()> {
    let Some(watch) = watch else {
        return std::future::pending().await;
    };
    watch.lines.next_line().await.ok()?.map(drop)
}

async fn set(rfkill: &Path, on: bool) -> std::io::Result<()> {
    let verb = if on { "block" } else { "unblock" };
    let status = tokio::process::Command::new(rfkill)
        .args([verb, "all"])
        .stdin(Stdio::null())
        .status()
        .await?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("rfkill {verb}: {status}")))
    }
}

pub(crate) async fn run(
    rfkill: PathBuf,
    root: PathBuf,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut watching = watch(&rfkill)
        .inspect_err(|err| warn!(%err, "cannot watch the radios"))
        .ok();
    let mut state = read(&root);
    sink.update(Update::Airplane(state));
    loop {
        tokio::select! {
            event = next_event(&mut watching) => {
                if event.is_none() {
                    warn!("rfkill event ended; radio changes are no longer followed");
                    watching = None;
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                if let Command::SetAirplane(on) = command
                    && let Err(err) = set(&rfkill, on).await
                {
                    warn!(%err, "airplane mode was not changed");
                    sink.event(Event::Failed(Failure::Airplane));
                }
            }
        }
        let next = read(&root);
        if next != state {
            state = next;
            sink.update(Update::Airplane(state));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn airplane_mode_is_every_radio_blocked() {
        let root = std::env::temp_dir().join(format!("triton-rfkill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(read(&root), None, "no rfkill at all");
        std::fs::create_dir_all(&root).expect("root");
        assert_eq!(read(&root), None, "no radios");

        let radio = |name: &str, soft: &str, hard: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).expect("radio");
            std::fs::write(dir.join("soft"), soft).expect("soft");
            std::fs::write(dir.join("hard"), hard).expect("hard");
        };
        radio("rfkill0", "1\n", "0\n");
        radio("rfkill1", "0\n", "0\n");
        assert_eq!(read(&root), Some(false), "one is still on");
        radio("rfkill1", "0\n", "1\n");
        assert_eq!(read(&root), Some(true), "a hardware switch counts");
        std::fs::remove_dir_all(&root).expect("clean up");
    }
}
