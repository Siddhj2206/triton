//! The shell's files are written on the writer thread ([`crate::writer`]),
//! and what Settings shows of niri's files is read on it too, in order with
//! the writes.
//!
//! Settings shows a change at once and the write follows. niri reloads after
//! each write, and a read of its files started before a later write has
//! landed would put back what that write replaces (a dragged slider jumping
//! back, or a second change lost). So niri's files are only read once every
//! write to them is done, and a read that a newer write overtook is dropped
//! and made again. The choices file is reloaded on the same terms.

use std::path::PathBuf;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri::NiriFiles;
use crate::niri::owned::{NiriConfigError, OWNED_DIR};
use crate::state::ShellEvent;
use crate::writer::{Job, Writer, Written};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// What a write is to, for what has to wait for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    /// A niri file Settings reads back.
    Niri,
    /// The choices file, `config.json`.
    Prefs,
    Other,
}

/// Where the shell's writes are.
#[derive(Debug, Default)]
pub(super) struct Writes {
    /// `None` in tests and the fake session: jobs run in place.
    writer: Option<Writer>,
    /// The last job numbered in place.
    last: u64,
    /// The last job done.
    done: u64,
    /// The last write to a niri file Settings reads back.
    niri: u64,
    /// The last write to the choices file.
    prefs: u64,
    /// niri's files are to be read once its writes are done.
    read_niri: bool,
    /// The choices file changed while a write to it was on its way.
    pub(super) reload_prefs: bool,
}

impl Writes {
    pub(super) fn spawn(events: triton_engine::EventSender<ShellEvent>) -> Self {
        let writer = Writer::spawn(move |written| {
            let _ = events.send(ShellEvent::Written(written));
        });
        match writer {
            Ok(writer) => Self {
                writer: Some(writer),
                ..Self::default()
            },
            Err(err) => {
                warn!(%err, "no thread for writing files; writing in place");
                Self::default()
            }
        }
    }

    /// Whether a write to the choices file is still on its way.
    pub(super) const fn prefs_pending(&self) -> bool {
        self.done < self.prefs
    }
}

impl TritonShell {
    /// Write a file of the shell's on the writer thread, or in place without
    /// one. A failure becomes a note. Put the new value in the state first: a
    /// failure puts back what niri's files hold.
    pub(super) fn write(
        &mut self,
        kind: Target,
        key: PathBuf,
        failed: &'static str,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        let job = Job {
            key,
            work: Box::new(move |_| work()),
            failed,
        };
        let Some(writer) = &self.runtime.writes.writer else {
            self.runtime.writes.last += 1;
            let number = self.runtime.writes.last;
            self.mark(kind, number);
            let failed = (job.work)(number).err().map(|err| {
                warn!(error = %err, path = %job.key.display(), "{failed}");
                failed
            });
            // Nothing waits on a write made in place, so the choices are
            // not reloaded here.
            self.ran(Written {
                job: number,
                failed,
            });
            return;
        };
        match writer.push(job) {
            Ok(number) => self.mark(kind, number),
            Err(_) => {
                warn!("the writer is not keeping up; {failed}");
                self.unsaid.push(failed);
                // Settings shows what the files hold.
                if kind == Target::Niri {
                    self.read_niri();
                }
            }
        }
    }

    const fn mark(&mut self, kind: Target, number: u64) {
        match kind {
            Target::Niri => self.runtime.writes.niri = number,
            Target::Prefs => self.runtime.writes.prefs = number,
            Target::Other => {}
        }
    }

    /// Write one of Triton's niri files, `triton/<file>`, which niri takes up
    /// by itself.
    pub(super) fn write_niri(
        &mut self,
        kind: Target,
        file: &str,
        failed: &'static str,
        write: impl FnOnce(PathBuf) -> Result<(), NiriConfigError> + Send + 'static,
    ) {
        let Some(dir) = self.niri_dir() else {
            return;
        };
        let key = dir.join(OWNED_DIR).join(file);
        let work = move || write(dir).map_err(|err| err.to_string());
        self.write(kind, key, failed, work);
    }

    /// The writer ran a job. What it could not write is said; the choices
    /// file may be reloaded now, which can change what is on screen.
    pub(super) fn written(&mut self, written: Written, now: Instant) -> Commands {
        self.ran(written);
        if self.runtime.writes.reload_prefs && !self.runtime.writes.prefs_pending() {
            self.runtime.writes.reload_prefs = false;
            return self.reload_prefs(now);
        }
        Vec::new()
    }

    fn ran(&mut self, written: Written) {
        self.runtime.writes.done = self.runtime.writes.done.max(written.job);
        if let Some(failed) = written.failed {
            self.unsaid.push(failed);
            // Settings shows what the files really hold again.
            self.runtime.writes.read_niri = true;
        }
        self.maybe_read_niri();
    }

    /// Read niri's files again, for Settings, once Triton's writes to them
    /// are done.
    pub(super) fn read_niri(&mut self) {
        self.runtime.writes.read_niri = true;
        self.maybe_read_niri();
    }

    fn maybe_read_niri(&mut self) {
        if !self.runtime.writes.read_niri || self.runtime.writes.done < self.runtime.writes.niri {
            return;
        }
        self.runtime.writes.read_niri = false;
        let Some(dir) = self.niri_dir() else {
            return;
        };
        let (Some(writer), Some(events)) =
            (&self.runtime.writes.writer, &self.runtime.event_sender)
        else {
            self.niri_read(self.runtime.writes.niri, NiriFiles::read(&dir));
            return;
        };
        let events = events.clone();
        let read = Job {
            key: dir.join(OWNED_DIR),
            work: Box::new(move |job| {
                let files = Box::new(NiriFiles::read(&dir));
                let _ = events.send(ShellEvent::NiriRead { job, files });
                Ok(())
            }),
            failed: "Could not read niri's settings",
        };
        if writer.push(read).is_err() {
            warn!("the writer is not keeping up; niri's settings are not read");
        }
    }

    /// niri did not take its config: find out why, on the writer thread, and
    /// say so, as dux-shell does. A hand edit can break it as well as a
    /// write of Triton's that niri took alone but not with the rest.
    pub(super) fn ask_niri_why(&mut self) {
        let Some(dir) = self.niri_dir() else {
            return;
        };
        let (Some(writer), Some(events)) =
            (&self.runtime.writes.writer, &self.runtime.event_sender)
        else {
            self.unsaid.push("niri kept its old settings");
            return;
        };
        let events = events.clone();
        let config = dir.join("config.kdl");
        let ask = Job {
            key: config.clone(),
            work: Box::new(move |_| {
                if let Some(reason) = crate::niri::owned::niri_refuses(&config) {
                    let _ = events.send(ShellEvent::NiriRefused(reason));
                }
                Ok(())
            }),
            failed: "niri kept its old settings",
        };
        if writer.push(ask).is_err() {
            self.unsaid.push("niri kept its old settings");
        }
    }

    /// niri's files as read by job `job`.
    pub(super) fn niri_read(&mut self, job: u64, files: NiriFiles) {
        if self.runtime.writes.niri > job {
            // A newer write overtook it: read once that is done.
            self.read_niri();
            return;
        }
        let NiriFiles {
            input,
            system_layout,
            binds,
            triton_binds,
            layout,
            window_rules,
            cursor,
        } = files;
        self.state.input = input;
        self.state.system_layout = system_layout;
        self.state.niri_binds = binds;
        self.state.triton_binds = triton_binds;
        self.state.window_layout = layout;
        self.state.window_rules = window_rules;
        self.state.cursor = cursor;
        self.hold_keys();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::niri::owned;
    use crate::pointer::{self, Device};
    use crate::state::BackendMode;
    use crate::theme::pipeline::ThemeSyncConfig;

    fn shell(root: &std::path::Path) -> TritonShell {
        let mut shell = TritonShell::new(BackendMode::RealServices);
        shell.set_theme_sync(ThemeSyncConfig {
            config_root: root.to_path_buf(),
            apply_gsettings: false,
        });
        shell
    }

    #[test]
    fn a_read_a_newer_write_overtook_is_dropped_and_made_again() {
        let root = tempfile::tempdir().expect("tempdir");
        let niri = root.path().join("niri");
        std::fs::create_dir_all(niri.join(OWNED_DIR)).expect("dir");
        std::fs::write(
            niri.join("config.kdl"),
            "include optional=true \"triton/settings.kdl\"\n",
        )
        .expect("config");
        let mut shell = shell(root.path());
        let before = NiriFiles::read(&niri);

        // A change is on its way to the disk when a read made before it
        // comes back.
        let mut input = shell.state.input.clone();
        pointer::change(&mut input, Device::Mouse, pointer::Change::Speed(7));
        shell.state.input = input.clone();
        shell.runtime.writes.niri = shell.runtime.writes.done + 2;
        let ahead = shell.runtime.writes.niri;
        shell.niri_read(ahead - 1, before);
        assert_eq!(shell.state.input, input, "the change is not undone");

        // The write lands, and the user's own file changed meanwhile: what
        // they set is read once it is done.
        owned::write_input(&niri, &input).expect("write");
        std::fs::write(
            niri.join("config.kdl"),
            "input {\n    touchpad {\n        tap\n    }\n}\n\
             include optional=true \"triton/settings.kdl\"\n",
        )
        .expect("config");
        let _ = shell.written(
            Written {
                job: ahead,
                failed: None,
            },
            Instant::now(),
        );
        let read = &shell.state.input;
        assert!(read.section(crate::niri::input::Part::Touchpad).flag("tap"));
        assert_eq!(
            read.section(crate::niri::input::Part::Mouse),
            input.section(crate::niri::input::Part::Mouse)
        );
    }

    #[test]
    fn the_choices_file_is_reloaded_once_the_shells_own_write_is_done() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("config.json");
        let mut shell = shell(root.path());
        shell.set_prefs_file(file.clone());
        assert!(shell.state.prefs.key_hints);
        shell.runtime.writes.prefs = shell.runtime.writes.done + 1;
        let job = shell.runtime.writes.prefs;

        // The watcher fires for a write still on its way: what the file
        // holds now is not the choice the user just made.
        std::fs::write(&file, "{\n  \"bar\": {\n    \"key_hints\": false\n  }\n}\n")
            .expect("write");
        let _ = shell.prefs_edited(Instant::now());
        assert!(shell.state.prefs.key_hints, "not taken up yet");

        let _ = shell.written(Written { job, failed: None }, Instant::now());
        assert!(
            !shell.state.prefs.key_hints,
            "taken up once the write is done"
        );
    }
}
