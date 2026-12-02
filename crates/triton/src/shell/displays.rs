//! Setting up the screens. A change is applied at once and reverts unless it
//! is kept, as in GNOME; what is kept goes to `triton/outputs.kdl`.

use std::time::{Duration, Instant};

use triton_engine::AppCommand;

use super::{SurfaceId, TritonShell};
use crate::display_profiles;
use crate::displays::Display;
use crate::niri_config;
use crate::niri_ipc::NiriAction;
use crate::panel::PanelKind;
use crate::panel::keep_display::TrialMsg;
use crate::state::{DisplayCheck, DisplayTrial};
use crate::timer::TimerTag;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// How long a change waits to be kept (GNOME).
pub const REVERT_AFTER: Duration = Duration::from_secs(20);
/// niri has taken a change in by now.
const SETTLE: Duration = Duration::from_millis(500);
/// niri has reloaded the config by now.
const RELOADED: Duration = Duration::from_millis(1500);

fn timer(tag: TimerTag, delay: Duration) -> AppCommand<SurfaceId, TimerTag> {
    AppCommand::ScheduleTimer { tag, delay }
}

/// Whether the screen is as it was asked to be.
fn is_as(wanted: &Display, live: &Display) -> bool {
    let (w, l) = (wanted.setup, live.setup);
    if w.on != l.on {
        return false;
    }
    !w.on
        || (w.mode == l.mode
            && w.scale.abs_diff(l.scale) <= 1
            && w.transform == l.transform
            && (w.x, w.y) == (l.x, l.y))
}

impl TritonShell {
    /// Ask niri what screens there are.
    pub(super) fn read_displays(&mut self) {
        self.niri_action(NiriAction::ReadDisplays);
    }

    /// Send each screen its setup. Those that stay on go first, so that there
    /// is never a moment with none.
    fn set_up(&mut self, displays: &[Display]) -> Commands {
        let mut ordered: Vec<&Display> = displays.iter().collect();
        ordered.sort_by_key(|d| !d.setup.on);
        for display in ordered {
            self.niri_action(NiriAction::ConfigureOutput {
                output: display.name.clone(),
                setup: display.setup,
            });
        }
        self.read_displays();
        vec![timer(TimerTag::DisplayRead, SETTLE)]
    }

    /// Try `wanted`, and ask whether to keep it.
    pub(super) fn apply_displays(&mut self, wanted: Vec<Display>, now: Instant) -> Commands {
        // A second change before answering still reverts to the first screen
        // that was known to work.
        let before = match self.state.display_trial.take() {
            Some(trial) => trial.before,
            None => self.state.displays.clone(),
        };
        self.state.display_check = None;
        let mut cmds = self.set_up(&wanted);
        self.state.display_trial = Some(DisplayTrial {
            before,
            wanted,
            since: now,
        });
        cmds.push(timer(TimerTag::DisplayRevert, REVERT_AFTER));
        cmds.extend(self.open_panel(PanelKind::KeepDisplay, None, now));
        cmds
    }

    pub(super) fn update_trial(&mut self, msg: TrialMsg, now: Instant) -> Commands {
        match msg {
            TrialMsg::Keep => self.keep_displays(now),
            TrialMsg::Revert => self.revert_displays(now),
            TrialMsg::Ignore => Vec::new(),
        }
    }

    fn end_trial(&mut self, now: Instant) -> Commands {
        let mut cmds = vec![AppCommand::CancelTimer(TimerTag::DisplayRevert)];
        let asking = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.kind() == PanelKind::KeepDisplay);
        if asking {
            cmds.extend(self.close_panel(now));
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn keep_displays(&mut self, now: Instant) -> Commands {
        let Some(trial) = self.state.display_trial.take() else {
            return Vec::new();
        };
        let mut cmds = self.end_trial(now);
        if let Some(dir) = self.niri_dir() {
            let kept = trial.wanted.clone();
            let write = move || niri_config::write_outputs(&dir, &kept);
            cmds.extend(self.write_niri("Could not save the display settings", write, now));
        }
        // The next time these screens connect, they come back like this.
        if !self.state.display_profiles.remember(&trial.wanted) {
            cmds.extend(self.system_note("Could not remember the display arrangement", now));
        }
        self.state.display_check = Some(DisplayCheck {
            wanted: trial.wanted,
            due: false,
        });
        cmds.push(timer(TimerTag::DisplayCheck, RELOADED));
        cmds
    }

    pub(super) fn revert_displays(&mut self, now: Instant) -> Commands {
        let Some(trial) = self.state.display_trial.take() else {
            return Vec::new();
        };
        let mut cmds = self.end_trial(now);
        cmds.extend(self.set_up(&trial.before));
        cmds
    }

    /// Compare what niri now does with what was kept.
    pub(super) fn check_displays(&mut self) {
        if let Some(check) = &mut self.state.display_check {
            check.due = true;
            self.read_displays();
        }
    }

    pub(super) fn displays_read(&mut self, displays: Vec<Display>, now: Instant) -> Commands {
        let mut cmds = Vec::new();
        if let Some(check) = self.state.display_check.take_if(|c| c.due) {
            let overridden = check.wanted.iter().any(|wanted| {
                displays
                    .iter()
                    .find(|d| d.name == wanted.name)
                    .is_some_and(|live| !is_as(wanted, live))
            });
            if overridden {
                cmds.extend(self.system_note(
                    "An output section elsewhere in the niri config overrides the display settings",
                    now,
                ));
            }
        }
        let set = display_profiles::set_of(&displays);
        let arrived = self.state.display_set.as_ref() != Some(&set);
        self.state.display_set = Some(set);
        self.state.displays = displays;
        if let Some(open) = &mut self.state.settings {
            open.displays.sync(&self.state.displays);
        }
        // New screens are turned the way the machine is held; a turn chosen
        // in Settings afterwards is left alone until the machine moves.
        if arrived {
            self.follow_orientation();
        }
        // A set of screens arranged before is put back as it was.
        if arrived
            && self.state.display_trial.is_none()
            && let Some(wanted) = self
                .state
                .display_profiles
                .for_screens(&self.state.displays)
            && wanted
                .iter()
                .zip(&self.state.displays)
                .any(|(w, live)| !is_as(w, live))
        {
            cmds.extend(self.set_up(&wanted));
            if let Some(dir) = self.niri_dir() {
                let write = move || niri_config::write_outputs(&dir, &wanted);
                cmds.extend(self.write_niri("Could not save the display settings", write, now));
            }
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    pub(super) fn forget_arrangement(&mut self, at: usize, now: Instant) -> Commands {
        if self.state.display_profiles.forget(at) {
            vec![AppCommand::RedrawAll]
        } else {
            self.system_note("Could not forget the display arrangement", now)
        }
    }

    /// The screens changed under us: look again, to show them and to put a
    /// known set back as it was arranged.
    pub(super) fn outputs_changed(&mut self, now: Instant) -> Commands {
        self.read_displays();
        // The question must not go away with the screen it was on.
        if self.state.display_trial.is_some() && self.state.panel.is_none() {
            return self.open_panel(PanelKind::KeepDisplay, None, now);
        }
        Vec::new()
    }
}
