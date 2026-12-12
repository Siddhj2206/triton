//! Changing how the keyboard, mouse and touchpad behave, kept in `triton/input.kdl`.

use std::path::PathBuf;
use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::Command;

use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::keyboard::{Change, Keyboard};
use crate::niri::input::{Input, PowerKey};
use crate::niri::owned;
use crate::pointer::{self, Device};
use crate::settings::KeyboardMsg;
use crate::{BackendMode, ShellEvent, TimerTag};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// What niri's files and GNOME's settings say about input.
    pub(super) fn read_input(&mut self) {
        self.read_niri();
        if self.state.backend == BackendMode::RealServices
            && let Some(sender) = self.runtime.event_sender.clone()
        {
            let read = std::thread::Builder::new()
                .name("triton-gsettings-read".into())
                .spawn(move || {
                    if let Some(on) =
                        crate::theme::installed::get_gsettings("gtk-enable-primary-paste")
                    {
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
        self.desktop_setting(
            crate::accessibility::INTERFACE,
            "gtk-enable-primary-paste",
            on.to_string(),
        );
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

    /// niri takes the new file up by itself.
    fn keep_input(&mut self, input: Input, _now: Instant) -> Commands {
        if input == self.state.input {
            return Vec::new();
        }
        self.state.input = input.clone();
        let write = move |dir: PathBuf| owned::write_input(&dir, &input);
        self.write_niri(
            Target::Niri,
            "input.kdl",
            "Could not save the input setting",
            write,
        );
        Vec::new()
    }

    /// Keep logind from the keys Settings gives to someone else.
    pub(super) fn hold_keys(&mut self) {
        self.tell(Command::HoldKeys {
            power: self.state.input.power_key != PowerKey::Suspend,
            lid: !self.state.prefs.lid_suspends
                || (self.state.prefs.keep_awake.on() && self.state.prefs.keep_awake_lid),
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
        let (schema, key, value) = crate::accessibility::setting(change);
        self.desktop_setting(schema, key, value);
        // Orca follows its key and quits by itself; starting it is the
        // shell's job, as GNOME Shell's.
        if let crate::accessibility::Change::ScreenReader(true) = change
            && self.state.backend == BackendMode::RealServices
        {
            crate::accessibility::screen_reader();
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
        match open.keyboard.update(msg, &mut open.list) {
            Some(change) => self.change_keyboard(change, now),
            None => Vec::new(),
        }
    }
}
