//! One thread for the files the shell writes, so that a slow disk (`fsync`)
//! or `niri validate` never holds up the event loop.
//!
//! Jobs run in the order they were given. A job for a file that already has
//! one waiting replaces it and goes to the back of the queue: only the latest
//! contents of a file matter, and a dragged slider does not queue a write per
//! step. Each job has a number, given in order; the writer reports each one
//! it ran, so the shell knows which writes have reached the disk.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use tracing::warn;

/// What a job does, given its own number; an error says why it failed.
pub(crate) type Work = Box<dyn FnOnce(u64) -> Result<(), String> + Send>;

/// Jobs that may wait, beyond one per file: more is a stuck disk.
const QUEUED: usize = 64;

/// A write to give the writer.
pub(crate) struct Job {
    /// The file it writes; a newer job for it replaces this one while it
    /// waits.
    pub key: PathBuf,
    pub work: Work,
    /// What the note says if it fails.
    pub failed: &'static str,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("key", &self.key)
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

/// A job was run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    /// The job's number. Jobs are reported in order, so every job numbered
    /// below it has been run or replaced.
    pub job: u64,
    /// What the note says, when it failed.
    pub failed: Option<&'static str>,
}

#[derive(Debug, Default)]
struct Queue {
    jobs: VecDeque<(u64, Job)>,
    last: u64,
    stop: bool,
}

#[derive(Debug, Default)]
struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
}

/// The writer thread. Dropping it runs what is still queued, then ends it.
#[derive(Debug)]
pub(crate) struct Writer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    /// Start the thread; `done` hears about each job it runs.
    pub(crate) fn spawn(done: impl Fn(Written) + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let queue = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("triton-writer".to_owned())
            .spawn(move || {
                while let Some((number, job)) = queue.next() {
                    let failed = (job.work)(number).err().map(|err| {
                        warn!(error = %err, path = %job.key.display(), "{}", job.failed);
                        job.failed
                    });
                    done(Written {
                        job: number,
                        failed,
                    });
                }
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Queue `job` and return its number, or give it back when too many are
    /// waiting.
    pub(crate) fn push(&self, job: Job) -> Result<u64, Job> {
        let Ok(mut queue) = self.shared.queue.lock() else {
            return Err(job);
        };
        queue.jobs.retain(|(_, waiting)| waiting.key != job.key);
        if queue.jobs.len() >= QUEUED {
            return Err(job);
        }
        queue.last += 1;
        let number = queue.last;
        queue.jobs.push_back((number, job));
        drop(queue);
        self.shared.ready.notify_one();
        Ok(number)
    }
}

impl Shared {
    /// The next job, waiting for one; `None` once stopped and empty.
    fn next(&self) -> Option<(u64, Job)> {
        let mut queue = self.queue.lock().ok()?;
        loop {
            if let Some(job) = queue.jobs.pop_front() {
                return Some(job);
            }
            if queue.stop {
                return None;
            }
            queue = self.ready.wait(queue).ok()?;
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.shared.queue.lock() {
            queue.stop = true;
        }
        self.shared.ready.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn job(key: &str, tx: &mpsc::Sender<&'static str>, said: &'static str) -> Job {
        let tx = tx.clone();
        Job {
            key: PathBuf::from(key),
            work: Box::new(move |_| {
                let _ = tx.send(said);
                if said.ends_with('!') {
                    Err("refused".to_owned())
                } else {
                    Ok(())
                }
            }),
            failed: "could not",
        }
    }

    #[test]
    fn the_latest_job_for_a_file_wins_and_all_are_reported_in_order() {
        let (ran_tx, ran) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        let (go_tx, go) = mpsc::channel::<()>();
        let writer = Writer::spawn(move |written| {
            let _ = done_tx.send(written);
        })
        .expect("spawn");
        // Hold the thread on a first job while the rest queue up.
        let first = writer
            .push(Job {
                key: PathBuf::from("hold"),
                work: Box::new(move |_| {
                    let _ = go.recv();
                    Ok(())
                }),
                failed: "",
            })
            .expect("queued");
        let a = writer.push(job("a", &ran_tx, "a1")).expect("queued");
        let b = writer.push(job("b", &ran_tx, "b!")).expect("queued");
        let a2 = writer.push(job("a", &ran_tx, "a2")).expect("queued");
        assert!(first < a && a < b && b < a2);
        go_tx.send(()).expect("go");
        drop(writer);
        let ran: Vec<_> = ran.try_iter().collect();
        assert_eq!(ran, ["b!", "a2"], "a1 was replaced before it ran");
        let done: Vec<_> = done.try_iter().collect();
        assert_eq!(
            done,
            [
                Written {
                    job: first,
                    failed: None
                },
                Written {
                    job: b,
                    failed: Some("could not")
                },
                Written {
                    job: a2,
                    failed: None
                },
            ]
        );
    }
}
