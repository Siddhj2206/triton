//! How often each application was launched, so frequent ones rank first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use tracing::warn;

use crate::fs_util;

#[derive(Debug, Clone, Default)]
pub(crate) struct LaunchHistory {
    counts: Arc<Mutex<BTreeMap<String, u32>>>,
    /// Held across a save, so saves cannot overtake one another.
    saving: Arc<Mutex<()>>,
    /// Where to keep it; `None` keeps it for this run only.
    path: Option<PathBuf>,
}

impl LaunchHistory {
    /// Read `path`; a missing or damaged file starts empty.
    pub(crate) fn load(path: PathBuf) -> Self {
        let counts = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            counts: Arc::new(Mutex::new(counts)),
            saving: Arc::default(),
            path: Some(path),
        }
    }

    pub(crate) fn count(&self, id: &str) -> u32 {
        lock(&self.counts).get(id).copied().unwrap_or(0)
    }

    /// Count a launch. The returned save runs by itself; joining is optional.
    pub(crate) fn record(&mut self, id: &str) -> Option<JoinHandle<()>> {
        {
            let mut counts = lock(&self.counts);
            let count = counts.entry(id.to_owned()).or_default();
            *count = count.saturating_add(1);
        }
        let path = self.path.clone()?;
        let (counts, saving) = (self.counts.clone(), self.saving.clone());
        // `fsync` can stall; never on the UI thread.
        let spawned = thread::Builder::new()
            .name("triton-history".to_owned())
            .spawn(move || {
                let _turn = lock(&saving);
                // Taken now, not when queued: the last save has every launch.
                let text = serde_json::to_string(&*lock(&counts));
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
    // Counts are valid after any panic: each update is a single store.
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
        assert_eq!(history.count("a"), 0);
        let saves = [history.record("a"), history.record("a")];
        for save in saves {
            save.expect("saving").join().expect("saved");
        }
        assert_eq!(LaunchHistory::load(path).count("a"), 2);
    }

    #[test]
    fn damaged_files_start_empty() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("launcher.json");
        std::fs::write(&path, "not json").expect("write");
        assert_eq!(LaunchHistory::load(path).count("a"), 0);
    }
}
