//! The System Monitor window: opening it, closing it, and doing what is
//! asked on its pages.

use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::{Command, Secret};

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::state::{OutputKey, SurfaceRole};
use crate::system_monitor::{self, MonitorMsg, Out, Page};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// A window, placed by the compositor rather than on an output.
pub(super) const WINDOW: SurfaceId = SurfaceId {
    role: SurfaceRole::Monitor,
    output: OutputKey(0),
};

impl TritonShell {
    /// Show the window, on `page` if one is named.
    pub(crate) fn open_monitor(&mut self, page: Option<Page>, now: Instant) -> Commands {
        let mut cmds = self.close_panel(now);
        let open = self
            .state
            .system_monitor
            .get_or_insert_with(system_monitor::State::default);
        if let Some(page) = page {
            open.page = page;
        }
        cmds.extend(self.follow_monitor(now));
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn close_monitor(&mut self, now: Instant) -> Commands {
        let Some(open) = self.state.system_monitor.take() else {
            return Vec::new();
        };
        let mut cmds = Vec::new();
        if open.selected.is_some() {
            cmds.extend(self.send(Command::InspectProcess(None), now));
        }
        cmds.extend(self.follow_monitor(now));
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// For headless snapshots: the busiest program picked, so its details
    /// show.
    pub(crate) fn sample_monitor(&mut self, now: Instant) -> Commands {
        let first = self
            .state
            .system_monitor
            .as_ref()
            .and_then(|open| system_monitor::busiest(open, &self.state));
        match first {
            Some(pid) => self.update_monitor(MonitorMsg::Select(pid), now),
            None => Vec::new(),
        }
    }

    pub(super) fn update_monitor(&mut self, msg: MonitorMsg, now: Instant) -> Commands {
        let Some(mut open) = self.state.system_monitor.take() else {
            return Vec::new();
        };
        let was = open.selected;
        let outs = open.update(msg, &self.state);
        let picked = open.selected;
        self.state.system_monitor = Some(open);
        let mut cmds = Vec::new();
        // The picked one is read at length: its files, its unit, its folder.
        if picked != was {
            cmds.extend(self.send(Command::InspectProcess(picked), now));
        }
        for out in outs {
            match out {
                Out::Service(command) => cmds.extend(self.send(command, now)),
                Out::Copy(text) => {
                    cmds.extend(self.send(Command::CopyText(Secret::new(text)), now));
                }
                Out::Close => cmds.extend(self.close_monitor(now)),
            }
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }
}
