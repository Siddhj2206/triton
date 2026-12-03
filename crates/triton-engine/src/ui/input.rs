//! What pointer and keyboard input reaches a view as.

use crate::style::Rect;

/// Interactive event payload produced by pointer and keyboard interaction.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerLeave,
    PointerDown {
        x: f32,
        y: f32,
        button: u32,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: u32,
    },
    /// Vertical wheel or touchpad scroll (positive = content moves up).
    Scroll {
        x: f32,
        y: f32,
        delta_y: f32,
    },
    /// Horizontal wheel or touchpad scroll (positive = content moves left).
    ScrollX {
        x: f32,
        y: f32,
        delta_x: f32,
    },
    /// A key was pressed or repeats. `modifiers` is what is held with it,
    /// Super and Caps Lock included.
    KeyDown {
        key: Key,
        utf8: Option<String>,
        modifiers: Modifiers,
    },
    /// A key was let go. Delivered like [`Self::KeyDown`]: to the focused
    /// handler, then [`Element::on_surface_key`], then any `on_key`.
    /// Modifier keys arrive as [`Key::Alt`], [`Key::Ctrl`], [`Key::Shift`]
    /// and [`Key::Super`]; `modifiers` is the state *after* the release.
    KeyUp {
        key: Key,
        modifiers: Modifiers,
    },
}

/// Keyboard modifiers held at a moment (see [`InteractionState::modifiers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The Super / Logo / Windows key.
    pub logo: bool,
    pub caps_lock: bool,
}

/// A key pressed with its modifiers, named as keyboard shortcuts are written
/// (see [`crate::AppCommand::RecordShortcut`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    /// The xkb name of the key's unshifted symbol: `a`, `1`, `comma`,
    /// `Return`, `F5`, `XF86AudioMute`.
    pub key: String,
    pub modifiers: Modifiers,
}

/// Which pointer button a click came from (see [`Element::on_secondary_click`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    /// `BTN_LEFT` (272).
    Primary,
    /// `BTN_RIGHT` (273).
    Secondary,
    /// `BTN_MIDDLE` (274).
    Middle,
    /// Any other evdev button code.
    Other(u32),
}

impl PointerButton {
    /// Linux evdev code of `BTN_LEFT`.
    pub const BTN_LEFT: u32 = 272;
    /// Linux evdev code of `BTN_RIGHT`.
    pub const BTN_RIGHT: u32 = 273;
    /// Linux evdev code of `BTN_MIDDLE`.
    pub const BTN_MIDDLE: u32 = 274;

    /// Classify an evdev button code.
    pub fn from_code(code: u32) -> Self {
        match code {
            Self::BTN_LEFT => Self::Primary,
            Self::BTN_RIGHT => Self::Secondary,
            Self::BTN_MIDDLE => Self::Middle,
            other => Self::Other(other),
        }
    }

    /// The evdev code of this button.
    pub fn code(self) -> u32 {
        match self {
            Self::Primary => Self::BTN_LEFT,
            Self::Secondary => Self::BTN_RIGHT,
            Self::Middle => Self::BTN_MIDDLE,
            Self::Other(c) => c,
        }
    }
}

/// Phase of a drag reported to [`Element::on_drag_gesture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragPhase {
    /// The press that began the drag (`pos == origin`).
    Start,
    /// The pointer moved while held.
    Move,
    /// The button was released (`pos` is where it was let go).
    End,
    /// The pointer left the surface while held (the compositor took it, so
    /// the release will go elsewhere): the drag is over without a release
    /// and no click follows. `pos` is the last place it was seen.
    Cancel,
}

/// One step of a drag gesture (see [`Element::on_drag_gesture`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragEvent {
    pub phase: DragPhase,
    /// Where the press began, in logical surface px.
    pub origin: (f32, f32),
    /// Current pointer position, in logical surface px.
    pub pos: (f32, f32),
    /// The dragged element's placed rect.
    pub rect: Rect,
}

impl DragEvent {
    /// `pos - origin`.
    pub fn delta(&self) -> (f32, f32) {
        (self.pos.0 - self.origin.0, self.pos.1 - self.origin.1)
    }
}

/// A wheel or touchpad step delivered to [`Element::on_scroll`], in logical px.
/// Positive `dy` scrolls content up (wheel down); positive `dx` scrolls left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollDelta {
    pub dx: f32,
    pub dy: f32,
}

/// Normalized keyboard keys exposed to safe UI code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Escape,
    Enter,
    Tab,
    BackSpace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    /// Either Shift key.
    Shift,
    /// Either Control key.
    Ctrl,
    /// Either Alt key (`AltGr`, `ISO_Level3_Shift`, is not mapped here).
    Alt,
    /// Either Super / Logo key.
    Super,
    Char(char),
    Other,
}
