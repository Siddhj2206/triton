//! Writes to niri's config, off the event loop: each one asks `niri validate`
//! first, which can take a while. One thread takes them in order, so the last
//! change made is the last one written.

use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::time::Instant;

use tracing::warn;
use triton_engine::EventSender;

use super::TritonShell;
use crate::TimerTag;
use crate::niri::owned::NiriConfigError;
use crate::state::ShellEvent;

type Write = Box<dyn FnOnce() -> Result<(), NiriConfigError> + Send>;

/// Writes that may wait: more is a stuck loop, and each is a whole file anyway.
const QUEUED: usize = 32;

struct Job {
    write: Write,
    /// What the note says if it fails.
    failed: &'static str,
}

/// The thread that writes niri's config.
#[derive(Debug, Clone)]
pub(super) struct NiriWriter {
    jobs: SyncSender<Job>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job").field("failed", &self.failed).finish()
    }
}

impl NiriWriter {
    pub(super) fn spawn(events: EventSender<ShellEvent>) -> std::io::Result<Self> {
        let (jobs, queue) = mpsc::sync_channel::<Job>(QUEUED);
        std::thread::Builder::new()
            .name("triton-niri-config".to_owned())
            .spawn(move || {
                for job in queue {
                    if let Err(err) = (job.write)() {
                        warn!(error = %err, "{}", job.failed);
                        let _ = events.send(ShellEvent::NotSaved(job.failed));
                        // Settings shows what the files really hold again.
                        let _ = events.send(ShellEvent::NiriConfigLoaded);
                    }
                }
            })?;
        Ok(Self { jobs })
    }
}

impl TritonShell {
    /// Write to niri's config, on the writer thread when there is one. Settings
    /// shows the change at once; a write that fails says so and puts back what
    /// the files hold.
    pub(super) fn write_niri(
        &mut self,
        failed: &'static str,
        write: impl FnOnce() -> Result<(), NiriConfigError> + Send + 'static,
        now: Instant,
    ) -> Vec<triton_engine::AppCommand<super::SurfaceId, TimerTag>> {
        let Some(writer) = &self.niri_writer else {
            // Tests and the fake session: no thread, so write here.
            return match write() {
                Ok(()) => Vec::new(),
                Err(err) => {
                    warn!(error = %err, "{failed}");
                    let mut cmds = self.system_note(failed, now);
                    cmds.extend(self.reread_niri());
                    cmds
                }
            };
        };
        let job = Job {
            write: Box::new(write),
            failed,
        };
        match writer.jobs.try_send(job) {
            Ok(()) => Vec::new(),
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                warn!("the niri config writer is not keeping up");
                self.system_note(failed, now)
            }
        }
    }
}
