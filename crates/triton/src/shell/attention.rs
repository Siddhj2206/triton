//! A window asking for attention says so, as GNOME's
//! `windowAttentionHandler.js` does: "“Title” is ready", from its
//! application, which brings the window up when clicked and goes once the
//! window is focused, no longer urgent or closed.

use std::time::Instant;

use triton_services::apps::find_by_app_id;
use triton_services::{Command, Notification};

use super::TritonShell;
use super::events::Commands;
use crate::niri::ipc::NiriAction;
use crate::state::WindowInfo;

impl TritonShell {
    /// Take the windows niri reports, noting those newly asking for
    /// attention and letting go of the notes of those no longer asking.
    pub(super) fn follow_attention(&mut self, windows: &[WindowInfo], now: Instant) -> Commands {
        let mut cmds = Vec::new();
        let settled: Vec<(u64, u32)> = self
            .own
            .attention
            .iter()
            .filter(|(window, _)| {
                windows
                    .iter()
                    .find(|w| w.id == **window)
                    .is_none_or(|w| w.is_focused || !w.is_urgent)
            })
            .map(|(w, n)| (*w, *n))
            .collect();
        for (window, note) in settled {
            self.own.attention.remove(&window);
            cmds.extend(self.withdrawn(note, now));
        }
        let asking: Vec<&WindowInfo> = windows
            .iter()
            .filter(|w| w.is_urgent && !w.is_focused && !self.own.attention.contains_key(&w.id))
            .collect();
        for window in asking {
            let app_id = window.app_id.clone().unwrap_or_default();
            let name = find_by_app_id(&self.state.apps, &app_id)
                .map_or_else(|| app_id.clone(), |app| app.name.clone());
            let name = if name.is_empty() {
                "Window".to_owned()
            } else {
                name
            };
            let id = self.own.next_id();
            self.own.attention.insert(window.id, id);
            let note = Notification {
                id,
                app_name: name.clone(),
                summary: name,
                body: format!("“{}” is ready", window.title),
                desktop_entry: window.app_id.clone(),
                ..Notification::default()
            };
            cmds.extend(self.notified(note, now));
        }
        cmds
    }

    /// Whether `command` was about one of these notes, which are the shell's
    /// own and never the notification service's.
    pub(super) fn answered_attention(&self, command: &Command) -> bool {
        match command {
            Command::CloseNotification(id, _) | Command::InvokeAction(id, _) => {
                self.own.attention.values().any(|n| n == id)
            }
            _ => false,
        }
    }

    /// The window a note asks for, brought up.
    pub(super) fn attend(&mut self, note: u32) -> bool {
        let Some(window) = self
            .own
            .attention
            .iter()
            .find(|(_, n)| **n == note)
            .map(|(w, _)| *w)
        else {
            return false;
        };
        self.niri_action(NiriAction::FocusWindow(window));
        true
    }
}
