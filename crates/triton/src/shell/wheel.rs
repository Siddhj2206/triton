//! The wheel over the Bar: workspaces on the strip, volume on the status pill.

use std::time::Instant;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::ipc::LevelKey;
use crate::niri::ipc::NiriAction;

/// One notch of a wheel, in the engine's scroll distance.
const NOTCH: f32 = 36.0;

type Commands = Vec<triton_engine::AppCommand<SurfaceId, TimerTag>>;

/// Turns scroll distance into whole notches, so a touchpad's trickle of small
/// steps moves one place at a time.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Wheel(f32);

/// Scroll left over from each of the Bar's wheel targets.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Wheels {
    pub(super) workspace: Wheel,
    pub(super) volume: Wheel,
    pub(super) brightness: Wheel,
}

impl Wheel {
    /// Notches completed by `delta`, down being positive.
    pub(super) fn notches(&mut self, delta: f32) -> i32 {
        // Turning back does not owe what was left over the other way.
        if self.0 * delta < 0.0 {
            self.0 = 0.0;
        }
        self.0 += delta;
        let notches = (self.0 / NOTCH).trunc();
        self.0 -= notches * NOTCH;
        // A scroll step is a handful of notches at most.
        notches as i32
    }
}

impl TritonShell {
    /// Move `notches` along the workspaces of the Bar's own output, stopping
    /// at either end.
    pub(super) fn walk_workspaces(&mut self, id: SurfaceId, notches: i32) -> Commands {
        let Some(output) = self.output_name(id.output) else {
            return Vec::new();
        };
        let mut strip: Vec<_> = self
            .state
            .workspaces
            .iter()
            .filter(|w| w.output == output)
            .collect();
        strip.sort_by_key(|w| w.idx);
        let Some(at) = strip.iter().position(|w| w.is_active) else {
            return Vec::new();
        };
        let to = at
            .saturating_add_signed(notches as isize)
            .min(strip.len() - 1);
        if to == at {
            return Vec::new();
        }
        let target = strip[to].id;
        self.focus_workspace(target)
    }

    pub(super) fn focus_workspace(&mut self, target: u64) -> Commands {
        self.niri_action(NiriAction::FocusWorkspace(target));
        let output = self
            .state
            .workspaces
            .iter()
            .find(|w| w.id == target)
            .map(|w| w.output.clone());
        for ws in &mut self.state.workspaces {
            // Every output keeps its own active workspace.
            if Some(&ws.output) == output.as_ref() {
                ws.is_active = ws.id == target;
            }
            ws.is_focused = ws.id == target;
        }
        vec![triton_engine::AppCommand::RedrawAll]
    }

    /// Step the volume like its keys do; the wheel turned up is louder.
    pub(super) fn wheel_volume(&mut self, notches: i32, now: Instant) -> Commands {
        let key = if notches < 0 {
            LevelKey::Up
        } else {
            LevelKey::Down
        };
        (0..notches.unsigned_abs())
            .flat_map(|_| self.ipc_volume(key, now).1)
            .collect()
    }

    /// Step the brightness like its keys do, stopping at the dimmest rather
    /// than turning the screens off.
    pub(super) fn wheel_brightness(&mut self, notches: i32, now: Instant) -> Commands {
        let key = if notches < 0 {
            LevelKey::Up
        } else {
            LevelKey::Down
        };
        let mut cmds = Vec::new();
        for _ in 0..notches.unsigned_abs() {
            if key == LevelKey::Down && self.state.system.brightness.is_none_or(|b| b <= 1) {
                break;
            }
            cmds.extend(self.ipc_brightness(key, now).1);
        }
        cmds
    }
}
