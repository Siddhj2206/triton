//! A key press carried in a message, so text editing happens in `update`.

use triton_engine::{InputEvent, Key, Modifiers};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Key,
    pub utf8: Option<String>,
    pub ctrl: bool,
    pub shift: bool,
}

impl KeyPress {
    /// `None` for anything but a key press.
    pub fn from_event(event: &InputEvent) -> Option<Self> {
        match event {
            InputEvent::KeyDown {
                key,
                utf8,
                modifiers,
            } => Some(Self {
                key: *key,
                utf8: utf8.clone(),
                ctrl: modifiers.ctrl,
                shift: modifiers.shift,
            }),
            _ => None,
        }
    }

    /// Back to the engine's event, for `TextInputState::apply_key`.
    pub fn to_event(&self) -> InputEvent {
        InputEvent::KeyDown {
            key: self.key,
            utf8: self.utf8.clone(),
            modifiers: Modifiers {
                ctrl: self.ctrl,
                shift: self.shift,
                ..Modifiers::default()
            },
        }
    }
}
