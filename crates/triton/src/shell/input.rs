//! Changing how the keyboard, mouse and touchpad behave, kept in `triton/input.kdl`.

use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::Command;

use super::{SurfaceId, TritonShell};
use crate::keyboard::{Change, Keyboard, System};
use crate::niri_config;
use crate::niri_input::{Input, PowerKey};
use crate::pointer::{self, Device};
use crate::settings::KeyboardMsg;
use crate::{BackendMode, ShellEvent, TimerTag};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    pub(super) fn read_input(&mut self) {
        if let Some(dir) = self.niri_dir() {
            self.state.input = Input::read(&dir);
            self.state.system_layout = System::read();
        }
        if self.state.backend == BackendMode::RealServices
            && let Some(sender) = self.event_sender.clone()
        {
            let read = std::thread::Builder::new()
                .name("triton-gsettings-read".into())
                .spawn(move || {
                    if let Some(on) = crate::themes::get_gsettings("gtk-enable-primary-paste") {
                        let _ = sender.send(ShellEvent::MiddlePaste(on == "true"));
                    }
                    let _ = sender.send(ShellEvent::A11yRead(crate::accessibility::A11y::read()));
                });
            if let Err(err) = read {
                tracing::warn!(%err, "failed to read the middle-click paste setting");
            }
        }
    }

    /// GNOME's Primary Button: one choice for the mouse and the touchpad.
    pub(super) fn set_primary_button(&mut self, left_handed: bool, now: Instant) -> Commands {
        let mut input = self.state.input.clone();
        for device in [Device::Mouse, Device::Touchpad] {
            pointer::change(&mut input, device, pointer::Change::LeftHanded(left_handed));
        }
        self.keep_input(input, now)
    }

    /// Where GNOME keeps it, which GTK reads.
    pub(super) fn set_middle_paste(&mut self, on: bool) -> Commands {
        self.state.middle_paste = on;
        if self.state.backend == BackendMode::RealServices {
            crate::themes::set_gsettings("gtk-enable-primary-paste", on.to_string());
        }
        vec![AppCommand::RedrawAll]
    }

    /// Say what the test area felt; two quick primary clicks are a double.
    pub(super) fn pointer_test(&mut self, hit: pointer::Hit, now: Instant) -> Commands {
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let hit = match hit {
            pointer::Hit::Primary => {
                let double = open
                    .last_click
                    .is_some_and(|at| now.saturating_duration_since(at) < pointer::DOUBLE_CLICK);
                open.last_click = (!double).then_some(now);
                if double { pointer::Hit::Double } else { hit }
            }
            other => other,
        };
        open.pointer_test = Some((hit, now));
        vec![AppCommand::RedrawAll]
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
            lid: !self.state.lid_suspends
                || (self.state.keep_awake.on() && self.state.keep_awake_lid),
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

    pub(super) fn set_hover_focus(&mut self, on: bool, now: Instant) -> Commands {
        let mut input = self.state.input.clone();
        input.set_hover_focus(on);
        self.keep_input(input, now)
    }

    pub(super) fn set_a11y(&mut self, change: crate::accessibility::Change) -> Commands {
        self.state.a11y = self.state.a11y.with(change);
        if self.state.backend == BackendMode::RealServices {
            crate::accessibility::apply(change);
        }
        vec![AppCommand::RedrawAll]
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
