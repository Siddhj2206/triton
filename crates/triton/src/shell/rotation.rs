//! Turning the built-in screen to match how the machine is held, as mutter's
//! orientation manager does, unless the rotation is locked (GNOME's
//! `status/autoRotate.js` tile).

use triton_services::Orientation;

use super::TritonShell;
use super::events::{Commands, redraw};
use crate::displays::Transform;
use crate::niri_ipc::NiriAction;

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
    /// Turn the built-in screen to the way the machine is held, unless
    /// locked. Only niri's running setup changes, never its config.
    pub(super) fn follow_orientation(&mut self) {
        let Some(orientation) = self.state.system.orientation else {
            return;
        };
        if self.state.rotation_lock {
            return;
        }
        let wanted = transform(orientation);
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
        self.state.rotation_lock = locked;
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
