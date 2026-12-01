//! Changing how the keyboard, mouse and touchpad behave, kept in `triton/input.kdl`.

use crate::TimerTag;
use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::Command;

use super::{SurfaceId, TritonShell};
use crate::keyboard::{Change, Keyboard, System};
use crate::niri_config;
use crate::niri_input::{Input, PowerKey};
use crate::pointer::{self, Device};
use crate::settings::KeyboardMsg;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    pub(super) fn read_input(&mut self) {
        if let Some(dir) = self.niri_dir() {
            self.state.input = Input::read(&dir);
            self.state.system_layout = System::read();
        }
    }

    /// niri's files may have been edited by hand: what Settings shows of them
    /// is read again.
    pub(super) fn reread_niri(&mut self) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        self.read_input();
        self.read_shortcuts();
        self.read_layout();
        self.hold_keys();
        vec![AppCommand::RedrawAll]
    }

    /// niri takes the new file up by itself.
    fn keep_input(&mut self, input: Input, now: Instant) -> Commands {
        if input == self.state.input {
            return Vec::new();
        }
        let mut cmds = Vec::new();
        if let Some(dir) = self.niri_dir() {
            let kept = input.clone();
            let write = move || niri_config::write_input(&dir, &kept);
            cmds = self.write_niri("Could not save the input setting", write, now);
        }
        self.state.input = input;
        cmds
    }

    /// Keep logind from the keys Settings gives to someone else.
    pub(super) fn hold_keys(&mut self) {
        self.tell(Command::HoldKeys {
            power: self.state.input.power_key != PowerKey::Suspend,
            lid: !self.state.lid_suspends,
        });
    }

    pub(super) fn set_power_key(&mut self, choice: PowerKey, now: Instant) -> Commands {
        let mut input = self.state.input.clone();
        input.power_key = choice;
        let cmds = self.keep_input(input, now);
        self.hold_keys();
        cmds
    }

    fn change_keyboard(&mut self, change: Change, now: Instant) -> Commands {
        let mut input = self.state.input.clone();
        Keyboard::of(&input, &self.state.system_layout).change(change, &mut input);
        self.keep_input(input, now)
    }

    pub(super) fn change_pointer(
        &mut self,
        device: Device,
        change: pointer::Change,
        now: Instant,
    ) -> Commands {
        let mut input = self.state.input.clone();
        pointer::change(&mut input, device, change);
        self.keep_input(input, now)
    }

    pub(super) fn update_keyboard(&mut self, msg: KeyboardMsg, now: Instant) -> Commands {
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        match open.keyboard.update(msg) {
            Some(change) => self.change_keyboard(change, now),
            None => Vec::new(),
        }
    }
}
