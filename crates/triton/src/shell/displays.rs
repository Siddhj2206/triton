//! Setting up the screens. A change is applied at once and reverts unless it
//! is kept, as in GNOME.
//!
//! What is kept is remembered per set of screens in `display-profiles.kdl`,
//! the one source of truth, as mutter's `monitors.xml` is. `triton/outputs.kdl`
//! is written from it so niri starts with the screens right before the shell
//! is up; a hand edit there, or an `output` block elsewhere that overrides it,
//! is put back the next time that set of screens connects (and a note says
//! so when niri does not follow).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use triton_engine::AppCommand;

use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::display_profiles;
use crate::displays::Display;
use crate::niri::ipc::NiriAction;
use crate::niri::owned;
use crate::state::{DisplayCheck, DisplayTrial};
use crate::surfaces::panel::PanelKind;
use crate::surfaces::panel::keep_display::TrialMsg;
use crate::timer::TimerTag;
use crate::util::fs_util;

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
    /// Screens no longer connected are left out.
    fn set_up(&mut self, displays: &[Display]) -> Commands {
        let connected = &self.state.displays;
        let mut ordered: Vec<&Display> = displays
            .iter()
            .filter(|d| connected.iter().any(|c| c.name == d.name))
            .collect();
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
        // Screens that came or went meanwhile get their arrangement now.
        self.read_displays();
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
        // The next time these screens connect, they come back like this.
        let kept = self.unoriented(trial.wanted.clone());
        self.state.display_profiles.remember(&kept);
        self.save_profiles("Could not remember the display arrangement");
        self.write_outputs(kept);
        cmds.extend(self.check_later(trial.wanted));
        cmds
    }

    /// Write `displays` to `triton/outputs.kdl`, for niri to start with.
    fn write_outputs(&mut self, displays: Vec<Display>) {
        let write = move |dir: PathBuf| owned::write_outputs(&dir, &displays);
        let failed = "Could not save the display settings";
        self.write_niri(Target::Other, "outputs.kdl", failed, write);
    }

    /// Write the arrangements down.
    fn save_profiles(&mut self, failed: &'static str) {
        let profiles = &self.state.display_profiles;
        let Some(file) = profiles.file().map(Path::to_path_buf) else {
            return;
        };
        let text = profiles.render();
        let to = file.clone();
        let work = move || {
            fs_util::atomic_write(&to, &text, "screens")
                .map_err(|(op, _, err)| format!("{op}: {err}"))
        };
        self.write(Target::Other, file, failed, work);
    }

    /// Once niri has reloaded, see whether it does as `wanted` says.
    fn check_later(&mut self, wanted: Vec<Display>) -> Commands {
        self.state.display_check = Some(DisplayCheck { wanted, due: false });
        vec![timer(TimerTag::DisplayCheck, RELOADED)]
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
            // The sensor's turn is not part of what was kept.
            let live = self.unoriented(displays.clone());
            let overridden = self.unoriented(check.wanted).iter().any(|wanted| {
                live.iter()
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
        // While a change waits to be kept, a set that came or went is left
        // for the end of the wait (which reads the screens again), so the
        // trial is not undone under the question.
        let set = display_profiles::set_of(&displays);
        let arrived =
            self.state.display_trial.is_none() && self.state.display_set.as_ref() != Some(&set);
        if self.state.display_trial.is_none() {
            self.state.display_set = Some(set);
        }
        self.state.displays = displays;
        if let Some(open) = &mut self.state.settings {
            open.displays.sync(&self.state.displays);
        }
        let reorient = std::mem::take(&mut self.reorient);
        if arrived {
            cmds.extend(self.screens_arrived());
        } else if reorient && self.state.display_trial.is_none() {
            self.follow_orientation();
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// A new set of screens: put it back as it was arranged, if it was, and
    /// turn the built-in screen the way the machine is held. A turn chosen in
    /// Settings afterwards is left alone until the machine moves.
    fn screens_arrived(&mut self) -> Commands {
        let Some(kept) = self
            .state
            .display_profiles
            .for_screens(&self.state.displays)
        else {
            self.follow_orientation();
            return Vec::new();
        };
        // The sensor's turn goes on top of the arrangement, not under it.
        let wanted = self.oriented(kept.clone());
        let differs = wanted
            .iter()
            .zip(&self.state.displays)
            .any(|(w, live)| !is_as(w, live));
        if !differs {
            return Vec::new();
        }
        let mut cmds = self.set_up(&wanted);
        self.write_outputs(kept);
        cmds.extend(self.check_later(wanted));
        cmds
    }

    pub(super) fn forget_arrangement(&mut self, at: usize) -> Commands {
        self.state.display_profiles.forget(at);
        self.save_profiles("Could not forget the display arrangement");
        vec![AppCommand::RedrawAll]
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
