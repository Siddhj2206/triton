//! The mouse and the touchpad, read from and written to niri's `input`
//! section. Both sections are written whole, keeping what Triton does not offer.

use crate::niri_input::{Input, Part};

/// What pressing the touchpad does, by niri's `click-method`.
pub const CLICK_METHODS: [(&str, &str); 3] = [
    ("", "Default"),
    ("clickfinger", "Finger count"),
    ("button-areas", "Button areas"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Mouse,
    Touchpad,
}

impl Device {
    const fn part(self) -> Part {
        match self {
            Self::Mouse => Part::Mouse,
            Self::Touchpad => Part::Touchpad,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    /// libinput's speed in tenths, -10 to 10.
    pub speed: i8,
    pub acceleration: bool,
    pub natural_scroll: bool,
    pub tap: bool,
    pub disable_while_typing: bool,
    /// One of [`CLICK_METHODS`], or empty.
    pub click_method: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Speed(i8),
    Acceleration(bool),
    NaturalScroll(bool),
    Tap(bool),
    DisableWhileTyping(bool),
    ClickMethod(&'static str),
}

impl Pointer {
    pub fn of(input: &Input, device: Device) -> Self {
        let section = input.section(device.part());
        let speed = section
            .value("accel-speed")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.0);
        let method = section.value("click-method").unwrap_or_default();
        Self {
            speed: (speed.clamp(-1.0, 1.0) * 10.0).round() as i8,
            acceleration: section.value("accel-profile").as_deref() != Some("flat"),
            natural_scroll: section.flag("natural-scroll"),
            tap: section.flag("tap"),
            disable_while_typing: section.flag("dwt"),
            click_method: CLICK_METHODS
                .iter()
                .find(|(id, _)| *id == method)
                .map_or("", |(id, _)| id),
        }
    }
}

pub fn change(input: &mut Input, device: Device, change: Change) {
    input.edit(device.part(), |section| match change {
        Change::Speed(tenths) => {
            let speed = f32::from(tenths.clamp(-10, 10)) / 10.0;
            section.set("accel-speed", Some(format!("{speed:.1}")));
        }
        // Without a profile libinput accelerates.
        Change::Acceleration(true) => section.set("accel-profile", None),
        Change::Acceleration(false) => section.set_text("accel-profile", "flat"),
        Change::NaturalScroll(on) => section.set_flag("natural-scroll", on),
        Change::Tap(on) => section.set_flag("tap", on),
        Change::DisableWhileTyping(on) => section.set_flag("dwt", on),
        Change::ClickMethod("") => section.set("click-method", None),
        Change::ClickMethod(method) => section.set_text("click-method", method),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_read_back_and_each_device_keeps_its_own() {
        let mut input = Input::default();
        for c in [
            Change::Speed(-3),
            Change::Acceleration(false),
            Change::Tap(true),
            Change::ClickMethod("clickfinger"),
        ] {
            change(&mut input, Device::Touchpad, c);
        }
        let touchpad = Pointer::of(&input, Device::Touchpad);
        assert_eq!((touchpad.speed, touchpad.acceleration), (-3, false));
        assert_eq!((touchpad.tap, touchpad.click_method), (true, "clickfinger"));
        let mouse = Pointer::of(&input, Device::Mouse);
        assert_eq!((mouse.speed, mouse.tap), (0, false));
        assert!(input.render("").contains("accel-speed -0.3;"));
    }
}
