//! Changing keyboard shortcuts, kept in `triton/binds.kdl`.

use std::path::PathBuf;

use triton_engine::{AppCommand, Chord};

use super::settings::WINDOW;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri::owned;
use crate::niri::shortcuts::Changes;
use crate::settings::ShortcutMsg;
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

    fn keep_shortcuts(&mut self, changes: Changes) -> Commands {
        self.state.bind_changes = changes.clone();
        let write = move |dir: PathBuf| owned::write_binds(&dir, &changes);
        let failed = "Could not save the keyboard shortcut";
        self.write_niri(Target::Niri, "binds.kdl", failed, write);
        Vec::new()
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

    pub(super) fn update_shortcuts(&mut self, msg: ShortcutMsg) -> Commands {
        let was = self.recording();
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let changes = open
            .shortcuts
            .update(msg, &self.state.niri_binds, &self.state.bind_changes);
        self.shortcuts_changed(was, changes)
    }

    pub(super) fn shortcut_chord(&mut self, chord: &Chord) -> Commands {
        let was = self.recording();
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let changes = open
            .shortcuts
            .chord(chord, &self.state.niri_binds, &self.state.bind_changes);
        let mut cmds = self.shortcuts_changed(was, changes);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn shortcuts_changed(&mut self, was_recording: bool, changes: Option<Changes>) -> Commands {
        let mut cmds = match changes {
            Some(changes) => self.keep_shortcuts(changes),
            None => Vec::new(),
        };
        let recording = self.recording();
        if recording != was_recording {
            cmds.push(AppCommand::RecordShortcut(recording.then_some(WINDOW)));
        }
        cmds
    }
}
