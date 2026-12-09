//! Changing keyboard shortcuts, kept directly in `triton/binds.kdl`.

use std::path::PathBuf;

use triton_engine::{AppCommand, Chord};

use super::settings::WINDOW;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri::owned;
use crate::niri::shortcuts::Bind;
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

    fn keep_shortcuts(&mut self, binds: Vec<Bind>) -> Commands {
        self.state.triton_binds = binds.clone();
        let write = move |dir: PathBuf| owned::write_binds(&dir, &binds);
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
        let next = open
            .shortcuts
            .update(msg, &self.state.niri_binds, &self.state.triton_binds);
        self.shortcuts_changed(was, next)
    }

    pub(super) fn shortcut_chord(&mut self, chord: &Chord) -> Commands {
        let was = self.recording();
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let next = open
            .shortcuts
            .chord(chord, &self.state.niri_binds, &self.state.triton_binds);
        let mut cmds = self.shortcuts_changed(was, next);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn shortcuts_changed(&mut self, was_recording: bool, next: Option<Vec<Bind>>) -> Commands {
        let mut cmds = match next {
            Some(binds) => self.keep_shortcuts(binds),
            None => Vec::new(),
        };
        let recording = self.recording();
        if recording != was_recording {
            cmds.push(AppCommand::RecordShortcut(recording.then_some(WINDOW)));
        }
        cmds
    }
}
