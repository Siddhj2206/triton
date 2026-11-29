//! Opening and closing the workspace preview as the pointer comes and goes.

use std::time::Instant;

use triton_engine::AppCommand;

use super::{SurfaceId, TritonShell};
use crate::niri_ipc::NiriAction;
use crate::panel::Panel;
use crate::preview::{PREVIEW_DWELL, PREVIEW_LINGER, Preview, PreviewMsg, windows_on};
use crate::state::BarMode;
use crate::timer::TimerTag;

type Commands = Vec<AppCommand<SurfaceId>>;

/// What of the preview is under the pointer. Enter and leave can arrive in
/// either order, so each is kept rather than counted.
#[derive(Debug, Clone, Default)]
pub(super) struct Hover {
    /// A workspace number, and the output its Bar is on.
    pill: Option<(String, u64)>,
    card: bool,
}

impl TritonShell {
    /// For headless snapshots: a second window on the second workspace, with
    /// the pointer resting on its number.
    pub(crate) fn sample_preview(&mut self, now: Instant) -> Commands {
        let Some(workspace) = self.state.workspaces.get(1).cloned() else {
            return Vec::new();
        };
        if let Some(mut window) = windows_on(&self.state, workspace.id)
            .first()
            .map(|w| (*w).clone())
        {
            window.id += 1;
            "Chat — Triton".clone_into(&mut window.title);
            self.state.windows.push(window);
        }
        self.preview_hover.pill = Some((workspace.output, workspace.id));
        self.open_preview(now)
    }

    pub(super) fn update_preview(
        &mut self,
        id: SurfaceId,
        msg: PreviewMsg,
        now: Instant,
    ) -> Commands {
        match msg {
            PreviewMsg::Pill(workspace, inside) => {
                if inside {
                    let Some(output) = self.output_name(id.output).map(str::to_owned) else {
                        return Vec::new();
                    };
                    self.preview_hover.pill = Some((output, workspace));
                } else if matches!(&self.preview_hover.pill, Some((_, on)) if *on == workspace) {
                    self.preview_hover.pill = None;
                }
                self.follow_preview(now)
            }
            PreviewMsg::Card(inside) => {
                self.preview_hover.card = inside;
                self.follow_preview(now)
            }
            PreviewMsg::Focus(window) => {
                self.niri_action(NiriAction::FocusWindow(window));
                self.close_preview(now)
            }
        }
    }

    /// Act on what the pointer is over now.
    fn follow_preview(&mut self, now: Instant) -> Commands {
        let open = self.state.preview.as_ref().is_some_and(|p| p.open);
        let mut cmds = vec![
            AppCommand::CancelTimer(TimerTag::PreviewShow.to_u32()),
            AppCommand::CancelTimer(TimerTag::PreviewHide.to_u32()),
        ];
        if self.preview_hover.pill.is_some() {
            if open {
                // Already up: move to the new number at once.
                cmds.extend(self.open_preview(now));
            } else {
                cmds.push(AppCommand::ScheduleTimer {
                    tag: TimerTag::PreviewShow.to_u32(),
                    delay: PREVIEW_DWELL,
                });
            }
        } else if open && !self.preview_hover.card {
            cmds.push(AppCommand::ScheduleTimer {
                tag: TimerTag::PreviewHide.to_u32(),
                delay: PREVIEW_LINGER,
            });
        }
        cmds
    }

    /// Show the preview of the number under the pointer, if it has windows and
    /// no panel is in the way.
    pub(super) fn open_preview(&mut self, now: Instant) -> Commands {
        let Some((output, workspace)) = self.preview_hover.pill.clone() else {
            return Vec::new();
        };
        let panel = self.state.panel.as_ref().is_some_and(Panel::is_open);
        if panel || windows_on(&self.state, workspace).is_empty() {
            return self.close_preview(now);
        }
        // One preview at a time: let go of the Bar it was under.
        let mut cmds = match &self.state.preview {
            Some(open) if open.output != output => self.hold_for_preview(false, now),
            _ => Vec::new(),
        };
        self.state.preview = Some(Preview {
            output,
            workspace,
            open: true,
        });
        cmds.extend(self.hold_for_preview(true, now));
        self.refresh_pictures();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn close_preview(&mut self, now: Instant) -> Commands {
        self.preview_hover.card = false;
        let mut cmds = vec![
            AppCommand::CancelTimer(TimerTag::PreviewShow.to_u32()),
            AppCommand::CancelTimer(TimerTag::PreviewHide.to_u32()),
        ];
        if !self.state.preview.as_ref().is_some_and(|p| p.open) {
            return cmds;
        }
        cmds.extend(self.hold_for_preview(false, now));
        if let Some(preview) = &mut self.state.preview {
            preview.open = false;
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// Close a preview whose workspace has nothing left to show.
    pub(super) fn prune_preview(&mut self, now: Instant) -> Commands {
        let empty = self.state.preview.as_ref().is_some_and(|p| {
            p.open
                && (windows_on(&self.state, p.workspace).is_empty()
                    || self.state.workspaces.iter().all(|w| w.id != p.workspace))
        });
        if empty {
            self.close_preview(now)
        } else {
            Vec::new()
        }
    }

    /// Keep the Bar up while the preview hangs from it. A panel on the same
    /// Bar keeps its own hold.
    fn hold_for_preview(&mut self, held: bool, now: Instant) -> Commands {
        if self.state.bar_mode != BarMode::Autohide {
            return Vec::new();
        }
        let Some(preview) = &self.state.preview else {
            return Vec::new();
        };
        let panel = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.output == preview.output);
        match self.name_to_key.get(&preview.output) {
            Some(&key) if held || !panel => self.bar.set_held(key, held, now),
            _ => Vec::new(),
        }
    }
}
