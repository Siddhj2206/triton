//! The mouse and the touchpad, read from and written to niri's `input`
//! section. Both sections are written whole, keeping what Triton does not offer.

use crate::niri::input::{Input, Part};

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
    /// niri's `off` is not set.
    pub enabled: bool,
    /// libinput's speed in tenths, -10 to 10.
    pub speed: i8,
    pub acceleration: bool,
    pub natural_scroll: bool,
    pub tap: bool,
    pub disable_while_typing: bool,
    /// One of [`CLICK_METHODS`], or empty.
    pub click_method: &'static str,
    /// The right button is the primary one.
    pub left_handed: bool,
    /// How far a wheel notch or a swipe scrolls, in tenths of niri's own:
    /// [`SCROLL_MIN`] to [`SCROLL_MAX`].
    pub scroll: u8,
}

/// The slowest and fastest scrolling offered, in tenths.
pub const SCROLL_MIN: u8 = 2;
pub const SCROLL_MAX: u8 = 30;
/// niri's own speed.
pub const SCROLL_DEFAULT: u8 = 10;

/// What the test area last felt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Primary,
    Double,
    Secondary,
    Middle,
    Scroll,
}

impl Hit {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Primary => "Primary click",
            Self::Double => "Double click",
            Self::Secondary => "Secondary click",
            Self::Middle => "Middle click",
            Self::Scroll => "Scrolled",
        }
    }
}

/// Two primary clicks closer than this are a double click: GNOME's default.
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Enabled(bool),
    Speed(i8),
    Acceleration(bool),
    NaturalScroll(bool),
    Tap(bool),
    DisableWhileTyping(bool),
    ClickMethod(&'static str),
    LeftHanded(bool),
    ScrollSpeed(u8),
}

impl Pointer {
    pub fn of(input: &Input, device: Device) -> Self {
        let section = input.section(device.part());
        let speed = section
            .value("accel-speed")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.0);
        let method = section.value("click-method").unwrap_or_default();
        // One factor for both directions; split ones read as niri's own.
        let scroll = section
            .value("scroll-factor")
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(SCROLL_DEFAULT, |f| {
                (f * 10.0)
                    .round()
                    .clamp(f32::from(SCROLL_MIN), f32::from(SCROLL_MAX)) as u8
            });
        Self {
            enabled: !section.flag("off"),
            speed: (speed.clamp(-1.0, 1.0) * 10.0).round() as i8,
            acceleration: section.value("accel-profile").as_deref() != Some("flat"),
            natural_scroll: section.flag("natural-scroll"),
            tap: section.flag("tap"),
            disable_while_typing: section.flag("dwt"),
            click_method: CLICK_METHODS
                .iter()
                .find(|(id, _)| *id == method)
                .map_or("", |(id, _)| id),
            left_handed: section.flag("left-handed"),
            scroll,
        }
    }
}

pub fn change(input: &mut Input, device: Device, change: Change) {
    input.edit(device.part(), |section| match change {
        Change::Enabled(on) => section.set_flag("off", !on),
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
        Change::LeftHanded(on) => section.set_flag("left-handed", on),
        Change::ScrollSpeed(SCROLL_DEFAULT) => section.set("scroll-factor", None),
        Change::ScrollSpeed(tenths) => {
            let factor = f32::from(tenths.clamp(SCROLL_MIN, SCROLL_MAX)) / 10.0;
            section.set("scroll-factor", Some(format!("{factor:.1}")));
        }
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

    #[test]
    fn the_primary_button_and_scroll_speed_read_back() {
        let mut input = Input::default();
        let mouse = Pointer::of(&input, Device::Mouse);
        assert_eq!((mouse.left_handed, mouse.scroll), (false, SCROLL_DEFAULT));
        change(&mut input, Device::Mouse, Change::LeftHanded(true));
        change(&mut input, Device::Mouse, Change::ScrollSpeed(15));
        let mouse = Pointer::of(&input, Device::Mouse);
        assert_eq!((mouse.left_handed, mouse.scroll), (true, 15));
        assert!(input.render("").contains("scroll-factor 1.5;"));
        change(
            &mut input,
            Device::Mouse,
            Change::ScrollSpeed(SCROLL_DEFAULT),
        );
        assert!(!input.render("").contains("scroll-factor"), "niri's own");
        assert!(!Pointer::of(&input, Device::Touchpad).left_handed);
    }

    #[test]
    fn the_touchpad_turns_off_with_niris_off() {
        let mut input = Input::default();
        assert!(Pointer::of(&input, Device::Touchpad).enabled);
        change(&mut input, Device::Touchpad, Change::Enabled(false));
        assert!(!Pointer::of(&input, Device::Touchpad).enabled);
        assert!(input.render("").contains("off"));
        assert!(Pointer::of(&input, Device::Mouse).enabled);
        change(&mut input, Device::Touchpad, Change::Enabled(true));
        assert!(Pointer::of(&input, Device::Touchpad).enabled);
    }
}
