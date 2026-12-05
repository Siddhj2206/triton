//! Emptying old trash and deleting old temporary files, as GNOME's
//! housekeeping daemon does for its Privacy settings. Under niri that daemon
//! does not run, so the shell does it, on a thread of its own: two minutes
//! after starting, every hour after, and as soon as the settings change.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use tracing::{debug, warn};

/// The ages on offer, in days; 0 is an hour, as in GNOME.
pub const PURGE_DAYS: [u32; 6] = [0, 1, 2, 7, 14, 30];

/// What is deleted by itself, and after how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Purge {
    pub trash: bool,
    pub temp: bool,
    /// Days; 0 is an hour.
    pub after_days: u32,
}

impl Default for Purge {
    /// GNOME's defaults: off, and 30 days once on.
    fn default() -> Self {
        Self {
            trash: false,
            temp: false,
            after_days: 30,
        }
    }
}

impl Purge {
    fn age(self) -> Duration {
        match self.after_days {
            0 => Duration::from_secs(60 * 60),
            days => Duration::from_secs(u64::from(days) * 24 * 60 * 60),
        }
    }
}

/// Where the trash and the temporary files are.
#[derive(Debug, Clone)]
pub struct Places {
    /// `$XDG_DATA_HOME/Trash`.
    pub trash: PathBuf,
    /// `/tmp` and `/var/tmp`.
    pub temp: Vec<PathBuf>,
    /// Only what this user owns is deleted.
    pub uid: u32,
}

impl Places {
    /// The user's own, or `None` without a home.
    pub fn of_user() -> Option<Self> {
        let home = triton_services::xdg::home()?;
        let uid = fs::metadata(&home).ok()?.uid();
        Some(Self {
            trash: triton_services::xdg::data_home()?.join("Trash"),
            temp: vec![std::env::temp_dir(), PathBuf::from("/var/tmp")],
            uid,
        })
    }
}

/// What a purge removed, for the log and the tests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub trashed: usize,
    pub temporary: usize,
}

/// Delete what `purge` asks for that is older than its age at `now`.
pub fn purge(purge: Purge, places: &Places, now: SystemTime) -> Removed {
    let cutoff = now
        .checked_sub(purge.age())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut removed = Removed::default();
    if purge.trash {
        removed.trashed = empty_trash(&places.trash, cutoff);
    }
    if purge.temp {
        for dir in &places.temp {
            removed.temporary += clear_temp(dir, places.uid, cutoff, true);
        }
    }
    removed
}

/// Each entry's `.trashinfo` is written when it is trashed, so its time is
/// the deletion date, without the local-time parsing the date inside needs.
fn empty_trash(trash: &Path, cutoff: SystemTime) -> usize {
    let Ok(infos) = fs::read_dir(trash.join("info")) else {
        return 0;
    };
    let mut count = 0;
    for info in infos.flatten() {
        let path = info.path();
        if path.extension().is_none_or(|e| e != "trashinfo") {
            continue;
        }
        let trashed = info.metadata().and_then(|m| m.modified());
        if trashed.is_ok_and(|t| t < cutoff) {
            let Some(name) = path.file_stem() else {
                continue;
            };
            match remove(&trash.join("files").join(name)) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    warn!(%err, path = %path.display(), "cannot empty from the trash");
                    continue;
                }
            }
            if fs::remove_file(&path).is_ok() {
                count += 1;
            }
        }
    }
    count
}

/// GNOME's rule: the user's own files untouched, read and changed before the
/// cutoff, and directories once emptied. The top directory stays.
fn clear_temp(dir: &Path, uid: u32, cutoff: SystemTime, top: bool) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        // Not followed: a link is removed as itself.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.uid() != uid {
            continue;
        }
        if meta.is_dir() {
            count += clear_temp(&path, uid, cutoff, false);
            continue;
        }
        if old(&meta, cutoff) && fs::remove_file(&path).is_ok() {
            count += 1;
        }
    }
    if !top
        && let Ok(meta) = fs::symlink_metadata(dir)
        && old(&meta, cutoff)
        // Fails while anything is left inside.
        && fs::remove_dir(dir).is_ok()
    {
        count += 1;
    }
    count
}

fn old(meta: &fs::Metadata, cutoff: SystemTime) -> bool {
    let before = |t: io::Result<SystemTime>| t.is_ok_and(|t| t < cutoff);
    let changed = SystemTime::UNIX_EPOCH
        + Duration::from_secs(u64::try_from(meta.ctime()).unwrap_or(u64::MAX));
    before(meta.accessed()) && before(meta.modified()) && changed < cutoff
}

fn remove(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

const FIRST: Duration = Duration::from_secs(2 * 60);
const EVERY: Duration = Duration::from_secs(60 * 60);

/// The thread that purges.
#[derive(Debug)]
pub struct Housekeeper {
    settings: Sender<Purge>,
}

impl Housekeeper {
    pub fn spawn(first: Purge, places: Places) -> io::Result<Self> {
        let (settings, changes) = mpsc::channel();
        thread::Builder::new()
            .name("triton-housekeeping".to_owned())
            .spawn(move || {
                let mut held = first;
                let mut due = Instant::now() + FIRST;
                loop {
                    if !held.trash && !held.temp {
                        match changes.recv() {
                            Ok(purge) => {
                                held = purge;
                                due = Instant::now();
                                continue;
                            }
                            Err(_) => return,
                        }
                    }
                    let wait = due.saturating_duration_since(Instant::now());
                    match changes.recv_timeout(wait) {
                        Ok(purge) => {
                            held = purge;
                            // GNOME purges soon after a change.
                            due = Instant::now();
                            continue;
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    let removed = self::purge(held, &places, SystemTime::now());
                    debug!(?removed, "housekeeping");
                    due = Instant::now() + EVERY;
                }
            })?;
        Ok(Self { settings })
    }

    pub fn set(&self, purge: Purge) {
        let _ = self.settings.send(purge);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(root: &Path) -> Places {
        let temp = root.join("tmp");
        fs::create_dir_all(&temp).expect("tmp");
        Places {
            trash: root.join("Trash"),
            temp: vec![temp],
            uid: fs::metadata(root).expect("root").uid(),
        }
    }

    fn trash(places: &Places, name: &str) {
        fs::create_dir_all(places.trash.join("files")).expect("files");
        fs::create_dir_all(places.trash.join("info")).expect("info");
        fs::write(places.trash.join("files").join(name), "x").expect("file");
        let info = places.trash.join("info").join(format!("{name}.trashinfo"));
        fs::write(info, "[Trash Info]\n").expect("info");
    }

    #[test]
    fn only_what_is_switched_on_and_old_enough_goes() {
        let root = tempfile::tempdir().expect("tempdir");
        let places = places(root.path());
        trash(&places, "letter.txt");
        let nested = places.temp[0].join("build");
        fs::create_dir_all(&nested).expect("nested");
        fs::write(nested.join("out.o"), "x").expect("temp");

        let now = SystemTime::now();
        let on = Purge {
            trash: true,
            temp: true,
            after_days: 0,
        };
        // Everything was made just now: younger than an hour.
        assert_eq!(purge(on, &places, now), Removed::default());

        let later = now + Duration::from_secs(2 * 60 * 60);
        let trash_only = Purge { temp: false, ..on };
        let removed = purge(trash_only, &places, later);
        assert_eq!(
            removed,
            Removed {
                trashed: 1,
                temporary: 0
            }
        );
        assert!(!places.trash.join("files/letter.txt").exists());
        assert!(nested.join("out.o").exists(), "temp was off");

        let removed = purge(on, &places, later);
        assert_eq!(removed.temporary, 2, "the file and its emptied directory");
        assert!(places.temp[0].exists(), "the top stays");

        // A day's age keeps what is two hours old.
        trash(&places, "photo.png");
        let daily = Purge {
            after_days: 1,
            ..on
        };
        assert_eq!(purge(daily, &places, later), Removed::default());
    }
}
