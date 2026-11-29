//! Alt+Tab: stepping, committing on the release of Alt, and what can be done
//! to the selected window meanwhile.

use std::time::Instant;

use triton_engine::AppCommand;

use super::{SurfaceId, TritonShell};
use crate::locker::LockState;
use crate::niri_ipc::NiriAction;
use crate::switcher::{
    KeyAction, SWITCHER_DELAY, SWITCHER_SETTLE, Switcher, SwitcherMsg, SwitcherStep, key_action,
};
use crate::timer::TimerTag;

type Commands = Vec<AppCommand<SurfaceId>>;

impl TritonShell {
    /// For headless snapshots: a few more windows, with the panel up.
    pub(crate) fn sample_switcher(&mut self, now: Instant) -> Commands {
        let Some(first) = self.state.windows.first().cloned() else {
            return Vec::new();
        };
        for (step, (title, app)) in [
            ("Documents", "org.gnome.Nautilus"),
            ("~/triton", "com.mitchellh.ghostty"),
            ("shell.rs", "dev.zed.Zed"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut window = first.clone();
            window.id += 100 + step as u64;
            title.clone_into(&mut window.title);
            window.app_id = Some(app.to_owned());
            window.is_focused = false;
            window.is_floating = step == 2;
            window.focused_at = 1;
            self.state.windows.push(window);
        }
        let cmds = self.switcher_step(SwitcherStep::Next, now);
        if let Some(switcher) = &mut self.state.switcher {
            switcher.shown = true;
        }
        cmds
    }

    /// One Alt+Tab: open on the window before this one, or move on.
    pub(super) fn switcher_step(&mut self, step: SwitcherStep, now: Instant) -> Commands {
        let by = if step == SwitcherStep::Previous {
            -1
        } else {
            1
        };
        if let Some(switcher) = self.state.switcher.as_mut().filter(|s| s.open) {
            switcher.walk(by);
            return vec![AppCommand::RedrawAll];
        }
        if self.lock.state() != LockState::Unlocked {
            return Vec::new();
        }
        let mut recent: Vec<_> = self.state.windows.iter().collect();
        recent.sort_by(|a, b| {
            b.is_focused
                .cmp(&a.is_focused)
                .then(b.focused_at.cmp(&a.focused_at))
        });
        if step == SwitcherStep::SameApp
            && let Some(app) = recent.first().map(|w| w.app_id.clone())
        {
            recent.retain(|w| w.app_id == app);
        }
        let windows: Vec<u64> = recent.iter().map(|w| w.id).collect();
        let Some(output) = self.resolve_output(None) else {
            return Vec::new();
        };
        if windows.is_empty() {
            return Vec::new();
        }
        let index = match step {
            SwitcherStep::Previous => windows.len() - 1,
            _ => 1.min(windows.len() - 1),
        };
        let mut cmds = self.close_preview(now);
        cmds.extend(self.close_panel(now));
        self.state.switcher = Some(Switcher {
            output,
            windows,
            index,
            open: true,
            shown: false,
            alt_held: false,
        });
        self.refresh_pictures();
        cmds.push(AppCommand::CancelTimer(TimerTag::SwitcherSettle.to_u32()));
        cmds.push(AppCommand::ScheduleTimer {
            tag: TimerTag::SwitcherShow.to_u32(),
            delay: SWITCHER_DELAY,
        });
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// The keyboard said whether Alt is down.
    pub(super) fn switcher_modifiers(&mut self, alt: bool, now: Instant) -> Commands {
        let Some(switcher) = self.state.switcher.as_mut().filter(|s| s.open) else {
            return Vec::new();
        };
        let settle = TimerTag::SwitcherSettle.to_u32();
        if alt {
            switcher.alt_held = true;
            vec![AppCommand::CancelTimer(settle)]
        } else if switcher.alt_held {
            self.commit_switcher(now)
        } else {
            // Either released before the panel took the keyboard, or the news
            // that it is held has yet to arrive.
            vec![AppCommand::ScheduleTimer {
                tag: settle,
                delay: SWITCHER_SETTLE,
            }]
        }
    }

    pub(super) fn show_switcher(&mut self) -> Commands {
        match self.state.switcher.as_mut().filter(|s| s.open) {
            Some(switcher) => {
                switcher.shown = true;
                vec![AppCommand::RedrawAll]
            }
            None => Vec::new(),
        }
    }

    /// Go to the selected window.
    pub(super) fn commit_switcher(&mut self, now: Instant) -> Commands {
        let chosen = self
            .state
            .switcher
            .as_ref()
            .filter(|s| s.open)
            .and_then(Switcher::selected);
        if let Some(window) = chosen {
            self.niri_action(NiriAction::FocusWindow(window));
        }
        self.close_switcher(now)
    }

    pub(super) fn close_switcher(&mut self, _now: Instant) -> Commands {
        let Some(switcher) = self.state.switcher.as_mut().filter(|s| s.open) else {
            return Vec::new();
        };
        switcher.open = false;
        // One that was never drawn has no exit to play.
        if !switcher.shown {
            self.state.switcher = None;
        }
        vec![
            AppCommand::CancelTimer(TimerTag::SwitcherShow.to_u32()),
            AppCommand::CancelTimer(TimerTag::SwitcherSettle.to_u32()),
            AppCommand::RedrawAll,
        ]
    }

    /// Drop windows that have closed from the row.
    pub(super) fn prune_switcher(&mut self, now: Instant) -> Commands {
        let live = &self.state.windows;
        let Some(switcher) = self.state.switcher.as_mut().filter(|s| s.open) else {
            return Vec::new();
        };
        switcher
            .windows
            .retain(|id| live.iter().any(|w| w.id == *id));
        if switcher.windows.is_empty() {
            return self.close_switcher(now);
        }
        switcher.index = switcher.index.min(switcher.windows.len() - 1);
        Vec::new()
    }

    pub(super) fn update_switcher(&mut self, msg: SwitcherMsg, now: Instant) -> Commands {
        match msg {
            SwitcherMsg::Pick(window) => {
                let Some(switcher) = self.state.switcher.as_mut() else {
                    return Vec::new();
                };
                if let Some(index) = switcher.windows.iter().position(|&w| w == window) {
                    switcher.index = index;
                }
                self.commit_switcher(now)
            }
            SwitcherMsg::Cancel => self.close_switcher(now),
            SwitcherMsg::Key(press) => match key_action(&press) {
                Some(KeyAction::Walk(by)) => {
                    if let Some(switcher) = &mut self.state.switcher {
                        switcher.walk(by);
                    }
                    vec![AppCommand::RedrawAll]
                }
                Some(KeyAction::Commit) => self.commit_switcher(now),
                Some(KeyAction::Cancel) => self.close_switcher(now),
                Some(KeyAction::Close) => self.close_selected(now),
                Some(KeyAction::Float) => {
                    if let Some(window) = self.state.switcher.as_ref().and_then(Switcher::selected)
                    {
                        self.niri_action(NiriAction::ToggleWindowFloating(window));
                    }
                    Vec::new()
                }
                None => Vec::new(),
            },
        }
    }

    /// Close the selected window and drop it from the row at once.
    fn close_selected(&mut self, now: Instant) -> Commands {
        let Some(switcher) = &mut self.state.switcher else {
            return Vec::new();
        };
        let Some(window) = switcher.selected() else {
            return Vec::new();
        };
        switcher.windows.remove(switcher.index);
        let left = switcher.windows.len();
        switcher.index = switcher.index.min(left.saturating_sub(1));
        self.niri_action(NiriAction::CloseWindow(window));
        if left == 0 {
            return self.close_switcher(now);
        }
        vec![AppCommand::RedrawAll]
    }
}
