//! Turning the built-in screen to match how the machine is held, as mutter's
//! orientation manager does, unless the rotation is locked (GNOME's
//! `status/autoRotate.js` tile).

use triton_services::Orientation;

use super::TritonShell;
use super::events::{Commands, redraw};
use crate::displays::{Display, Transform};
use crate::niri::ipc::NiriAction;

/// mutter's `meta_monitor_transform_from_orientation`.
fn transform(orientation: Orientation) -> Transform {
    match orientation {
        Orientation::Normal => Transform::Normal,
        Orientation::BottomUp => Transform::Rotate180,
        Orientation::LeftUp => Transform::Rotate90,
        Orientation::RightUp => Transform::Rotate270,
    }
}

impl TritonShell {
    /// The turn the sensor gives the built-in screen, when it decides it:
    /// there is a sensor and the rotation is not locked.
    fn sensor_turn(&self) -> Option<Transform> {
        let orientation = self.state.system.orientation?;
        self.state.auto_rotating().then(|| transform(orientation))
    }

    /// `displays` with the built-in screen turned the way the machine is
    /// held, when the sensor decides that.
    pub(super) fn oriented(&self, mut displays: Vec<Display>) -> Vec<Display> {
        if let Some(turn) = self.sensor_turn() {
            for display in displays.iter_mut().filter(|d| d.is_built_in()) {
                display.setup.transform = turn;
            }
        }
        displays
    }

    /// `displays` as they are kept: while the sensor turns the built-in
    /// screen, its turn is not a choice and is kept upright, as mutter does.
    pub(super) fn unoriented(&self, mut displays: Vec<Display>) -> Vec<Display> {
        if self.sensor_turn().is_some() {
            for display in displays.iter_mut().filter(|d| d.is_built_in()) {
                display.setup.transform = Transform::Normal;
            }
        }
        displays
    }

    /// niri reloaded its config. A changed `output` section replaces the
    /// running setup, the sensor's turn with it, so look and turn it again.
    pub(super) fn config_reloaded(&mut self) {
        if self.sensor_turn().is_some() {
            self.reorient = true;
            self.read_displays();
        }
    }

    /// Turn the built-in screen to the way the machine is held, unless
    /// locked. Only niri's running setup changes, never its config.
    pub(super) fn follow_orientation(&mut self) {
        let Some(wanted) = self.sensor_turn() else {
            return;
        };
        let Some(display) = self
            .state
            .displays
            .iter()
            .find(|d| d.is_built_in() && d.setup.on && d.setup.transform != wanted)
        else {
            return;
        };
        let mut setup = display.setup;
        setup.transform = wanted;
        let output = display.name.clone();
        self.niri_action(NiriAction::ConfigureOutput { output, setup });
        self.read_displays();
    }

    pub(super) fn set_rotation_lock(&mut self, locked: bool) -> Commands {
        self.state.prefs.rotation_lock = locked;
        self.remember_prefs();
        self.follow_orientation();
        redraw()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use triton_services::{Event, Update};

    use super::*;
    use crate::state::BackendMode;

    fn built_in(shell: &TritonShell) -> Transform {
        shell
            .state
            .displays
            .iter()
            .find(|d| d.is_built_in())
            .expect("a built-in screen")
            .setup
            .transform
    }

    #[test]
    fn the_built_in_screen_follows_the_machine_unless_locked() {
        let now = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        let turn = |shell: &mut TritonShell, o| {
            shell.service_event(Event::Update(Update::Orientation(Some(o))), now);
        };
        turn(&mut shell, Orientation::LeftUp);
        assert_eq!(built_in(&shell), Transform::Rotate90);
        let _ = shell.set_rotation_lock(true);
        turn(&mut shell, Orientation::BottomUp);
        assert_eq!(built_in(&shell), Transform::Rotate90);
        let _ = shell.set_rotation_lock(false);
        assert_eq!(built_in(&shell), Transform::Rotate180);
    }
}
