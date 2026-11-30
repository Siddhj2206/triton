//! The paste keystroke, typed through `zwp_virtual_keyboard_v1`.

use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::AsFd;

use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;

/// A keyboard with three keys: all that pasting needs.
const KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "triton" { minimum = 8; maximum = 255; <LCTL> = 37; <LFSH> = 50; <AB04> = 55; };
xkb_types "triton" { include "complete" };
xkb_compatibility "triton" { include "complete" };
xkb_symbols "triton" {
    key <LCTL> { [ Control_L ] };
    key <LFSH> { [ Shift_L ] };
    key <AB04> { [ v, V ] };
    modifier_map Control { <LCTL> };
    modifier_map Shift { <LFSH> };
};
};
"#;
/// `wl_keyboard.keymap_format.xkb_v1`.
const XKB_V1: u32 = 1;
/// Evdev codes.
const LEFT_CTRL: u32 = 29;
const LEFT_SHIFT: u32 = 42;
const V: u32 = 47;
/// Core modifier bits.
const SHIFT: u32 = 1;
const CONTROL: u32 = 4;
const PRESSED: u32 = 1;
const RELEASED: u32 = 0;

pub(crate) struct Keys {
    keyboard: ZwpVirtualKeyboardV1,
    /// Milliseconds, only ever increasing.
    time: u32,
}

impl Keys {
    pub(crate) fn new(keyboard: ZwpVirtualKeyboardV1) -> io::Result<Self> {
        let mut file = tempfile::tempfile()?;
        file.write_all(KEYMAP.as_bytes())?;
        file.write_all(&[0])?;
        file.seek(SeekFrom::Start(0))?;
        keyboard.keymap(XKB_V1, file.as_fd(), KEYMAP.len() as u32 + 1);
        Ok(Self { keyboard, time: 0 })
    }

    fn key(&mut self, code: u32, state: u32) {
        self.time += 1;
        self.keyboard.key(self.time, code, state);
    }

    pub(crate) fn paste(&mut self, terminal: bool) {
        let held: &[(u32, u32)] = if terminal {
            &[(LEFT_CTRL, CONTROL), (LEFT_SHIFT, SHIFT)]
        } else {
            &[(LEFT_CTRL, CONTROL)]
        };
        let mut mask = 0;
        for &(code, bit) in held {
            self.key(code, PRESSED);
            mask |= bit;
            self.keyboard.modifiers(mask, 0, 0, 0);
        }
        self.key(V, PRESSED);
        self.key(V, RELEASED);
        for &(code, bit) in held.iter().rev() {
            self.key(code, RELEASED);
            mask &= !bit;
            self.keyboard.modifiers(mask, 0, 0, 0);
        }
    }
}
