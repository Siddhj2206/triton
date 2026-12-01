//! Changing keyboard shortcuts, kept in `triton/binds.kdl`.

use crate::TimerTag;
use std::path::PathBuf;
use std::time::Instant;

use triton_engine::{AppCommand, Chord};

use super::settings::WINDOW;
use super::{SurfaceId, TritonShell};
use crate::niri_config;
use crate::settings::ShortcutMsg;
use crate::shortcuts::{Changes, Config};
use crate::state::BackendMode;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Where the niri config is, when it is the shell's to read and write.
    pub(super) fn niri_dir(&self) -> Option<PathBuf> {
        if self.state.backend != BackendMode::RealServices {
            return None;
        }
        let sync = self.theme_sync.as_ref()?;
        Some(sync.config_root.join("niri"))
    }

    pub(super) fn read_shortcuts(&mut self) {
        if let Some(dir) = self.niri_dir() {
            self.state.niri_binds = Config::read(&dir);
            self.state.bind_changes = niri_config::read_changes(&dir);
        }
    }

    fn keep_shortcuts(&mut self, changes: Changes, now: Instant) -> Commands {
        let mut cmds = Vec::new();
        if let Some(dir) = self.niri_dir() {
            let kept = changes.clone();
            let write = move || niri_config::write_binds(&dir, &kept);
            cmds = self.write_niri("Could not save the keyboard shortcut", write, now);
        }
        self.state.bind_changes = changes;
        cmds
    }

    fn recording(&self) -> bool {
        self.state
            .settings
            .as_ref()
            .is_some_and(|s| s.shortcuts.recording.is_some())
    }

    /// Let the compositor have its shortcuts back.
    pub(super) fn stop_recording(&mut self) -> Commands {
        if !self.recording() {
            return Vec::new();
        }
        if let Some(open) = &mut self.state.settings {
            open.shortcuts.recording = None;
        }
        vec![AppCommand::RecordShortcut(None)]
    }

    pub(super) fn update_shortcuts(&mut self, msg: ShortcutMsg, now: Instant) -> Commands {
        let was = self.recording();
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let changes = open
            .shortcuts
            .update(msg, &self.state.niri_binds, &self.state.bind_changes);
        self.shortcuts_changed(was, changes, now)
    }

    pub(super) fn shortcut_chord(&mut self, chord: &Chord, now: Instant) -> Commands {
        let was = self.recording();
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let changes = open
            .shortcuts
            .chord(chord, &self.state.niri_binds, &self.state.bind_changes);
        let mut cmds = self.shortcuts_changed(was, changes, now);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn shortcuts_changed(
        &mut self,
        was_recording: bool,
        changes: Option<Changes>,
        now: Instant,
    ) -> Commands {
        let mut cmds = match changes {
            Some(changes) => self.keep_shortcuts(changes, now),
            None => Vec::new(),
        };
        let recording = self.recording();
        if recording != was_recording {
            cmds.push(AppCommand::RecordShortcut(recording.then_some(WINDOW)));
        }
        cmds
    }
}
