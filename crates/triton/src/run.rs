//! Running another program without waiting for it.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

use tracing::warn;

/// Run `program` with `args` to its end on a thread named `thread`, so the
/// caller never waits and no zombie is left. Its output is thrown away; a
/// program that cannot start, or ends in failure, is logged. Returns whether
/// the thread started.
pub(crate) fn detached<I, S>(thread: &str, program: &'static str, args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let spawned = std::thread::Builder::new()
        .name(thread.to_owned())
        .spawn(move || match command.spawn().and_then(|mut c| c.wait()) {
            Ok(status) if !status.success() => warn!(program, %status, "failed"),
            Ok(_) => {}
            Err(err) => warn!(program, %err, "could not run"),
        });
    if let Err(err) = &spawned {
        warn!(program, %err, "no thread to run it on");
    }
    spawned.is_ok()
}
