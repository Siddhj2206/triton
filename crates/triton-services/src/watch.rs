//! Noticing that a file was written, by an editor or anyone else.

use std::ffi::{OsStr, OsString};
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use tracing::warn;

/// Call `changed` each time one of `files` has been written or put in place,
/// on a thread of its own that sleeps in between. Their directories must
/// exist; the files need not. A symbolic link is followed to what it names, as
/// it stands now.
///
/// # Errors
/// When a directory cannot be watched or the thread cannot start.
pub fn watch_files(files: &[PathBuf], changed: impl Fn() + Send + 'static) -> io::Result<()> {
    let queue = inotify::init(CreateFlags::CLOEXEC)?;
    let mut wanted: Vec<(i32, OsString)> = Vec::new();
    for file in files {
        let target = std::fs::canonicalize(file).ok().filter(|t| t != file);
        for path in std::iter::once(file).chain(target.as_ref()) {
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
                continue;
            };
            // Editors either write in place or rename another file over it.
            let flags = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO;
            let watch = inotify::add_watch(&queue, dir, flags)?;
            wanted.push((watch, name.to_owned()));
        }
    }
    std::thread::Builder::new()
        .name("triton-watch".to_owned())
        .spawn(move || {
            let mut buffer = [MaybeUninit::uninit(); 4096];
            let mut events = inotify::Reader::new(queue, &mut buffer);
            loop {
                let event = match events.next() {
                    Ok(event) => event,
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(err) => {
                        warn!(%err, "stopped watching the settings files");
                        return;
                    }
                };
                let Some(name) = event.file_name() else {
                    continue;
                };
                let name = OsStr::from_bytes(name.to_bytes());
                if wanted.iter().any(|(wd, w)| *wd == event.wd() && w == name) {
                    changed();
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn writes_and_renames_are_noticed_and_other_files_are_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.kdl");
        let (tx, rx) = mpsc::channel();
        watch_files(std::slice::from_ref(&file), move || {
            let _ = tx.send(());
        })
        .expect("watch");
        let noticed = || rx.recv_timeout(Duration::from_secs(2)).is_ok();

        std::fs::write(dir.path().join("other"), "x").expect("write");
        std::fs::write(&file, "a").expect("write");
        assert!(noticed());
        assert!(rx.try_recv().is_err(), "once, and not for the other file");

        let swap = dir.path().join("config.kdl.new");
        std::fs::write(&swap, "b").expect("write");
        std::fs::rename(&swap, &file).expect("rename");
        assert!(noticed());
    }
}
