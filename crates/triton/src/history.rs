//! How often and how recently each application was launched, so habits rank
//! first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::fs_util;

/// Launches beyond this add nothing to the ranking.
const MAX_COUNTED: u32 = 10;
const DAY: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Use {
    count: u32,
    /// Seconds since the Unix epoch.
    last: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// What one counted launch is worth, by the age of the latest.
fn weight(age: u64) -> i32 {
    match age / DAY {
        0..4 => 150,
        4..14 => 100,
        14..60 => 60,
        _ => 20,
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LaunchHistory {
    uses: Arc<Mutex<BTreeMap<String, Use>>>,
    /// Held across a save, so saves cannot overtake one another.
    saving: Arc<Mutex<()>>,
    /// Where to keep it; `None` keeps it for this run only.
    path: Option<PathBuf>,
}

impl LaunchHistory {
    /// Read `path`; a missing or damaged file starts empty.
    pub(crate) fn load(path: PathBuf) -> Self {
        let uses = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            uses: Arc::new(Mutex::new(uses)),
            saving: Arc::default(),
            path: Some(path),
        }
    }

    /// The ranking bonus `id` has earned.
    pub(crate) fn habit(&self, id: &str) -> i32 {
        lock(&self.uses).get(id).map_or(0, |used| {
            let count = i32::try_from(used.count.min(MAX_COUNTED)).unwrap_or(0);
            count * weight(now().saturating_sub(used.last))
        })
    }

    /// Count a launch. The returned save runs by itself; joining is optional.
    pub(crate) fn record(&mut self, id: &str) -> Option<JoinHandle<()>> {
        {
            let mut uses = lock(&self.uses);
            let used = uses.entry(id.to_owned()).or_default();
            used.count = used.count.saturating_add(1);
            used.last = now();
        }
        let path = self.path.clone()?;
        let (uses, saving) = (self.uses.clone(), self.saving.clone());
        // `fsync` can stall; never on the UI thread.
        let spawned = thread::Builder::new()
            .name("triton-history".to_owned())
            .spawn(move || {
                let _turn = lock(&saving);
                // Taken now, not when queued: the last save has every launch.
                let text = serde_json::to_string(&*lock(&uses));
                match text {
                    Ok(text) => save(&path, &text),
                    Err(err) => warn!(%err, "cannot encode launch history"),
                }
            });
        spawned
            .inspect_err(|err| warn!(%err, "cannot save launch history"))
            .ok()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // The map is valid after any panic: each update is a single store.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn save(path: &Path, text: &str) {
    if let Some(dir) = path.parent()
        && let Err(err) = std::fs::create_dir_all(dir)
    {
        warn!(%err, "cannot create the state directory");
        return;
    }
    if let Err((op, path, err)) = fs_util::atomic_write(path, text, "launcher.json") {
        warn!(%err, op, path = %path.display(), "cannot save launch history");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_survive_a_reload() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("state/launcher.json");
        let mut history = LaunchHistory::load(path.clone());
        assert_eq!(history.habit("a"), 0);
        let saves = [history.record("a"), history.record("a")];
        for save in saves {
            save.expect("saving").join().expect("saved");
        }
        assert_eq!(LaunchHistory::load(path).habit("a"), 2 * weight(0));
    }

    #[test]
    fn damaged_files_start_empty() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("launcher.json");
        std::fs::write(&path, "not json").expect("write");
        assert_eq!(LaunchHistory::load(path).habit("a"), 0);
    }

    #[test]
    fn older_habits_count_for_less() {
        let ages = [0, 5, 20, 90].map(|days| weight(days * DAY));
        assert_eq!(ages, [150, 100, 60, 20]);
    }
}
