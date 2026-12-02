//! The Accessibility page's settings, kept where GNOME keeps them so that
//! applications follow: high contrast, large text, scrollbars, the text
//! cursor, the double-click delay, and the screen reader (GNOME
//! `panels/universal-access/`). Activating windows on hover is niri's
//! `focus-follows-mouse`, kept with the input settings.

/// What GNOME's settings hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct A11y {
    pub high_contrast: bool,
    /// Text a quarter bigger, as GNOME's Large Text.
    pub large_text: bool,
    /// Scrollbars always shown rather than over the content.
    pub scrollbars: bool,
    pub cursor_blink: bool,
    /// Milliseconds.
    pub double_click: u32,
    pub screen_reader: bool,
    /// Orca is installed.
    pub has_orca: bool,
}

impl Default for A11y {
    fn default() -> Self {
        Self {
            high_contrast: false,
            large_text: false,
            scrollbars: false,
            cursor_blink: true,
            double_click: 400,
            screen_reader: false,
            has_orca: false,
        }
    }
}

/// The double-click delays offered, in milliseconds.
pub const DOUBLE_CLICKS: [u32; 4] = [250, 400, 600, 900];

const LARGE_TEXT: f64 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    HighContrast(bool),
    LargeText(bool),
    Scrollbars(bool),
    CursorBlink(bool),
    DoubleClick(u32),
    ScreenReader(bool),
}

impl A11y {
    #[must_use]
    pub const fn with(mut self, change: Change) -> Self {
        match change {
            Change::HighContrast(on) => self.high_contrast = on,
            Change::LargeText(on) => self.large_text = on,
            Change::Scrollbars(on) => self.scrollbars = on,
            Change::CursorBlink(on) => self.cursor_blink = on,
            Change::DoubleClick(ms) => self.double_click = ms,
            Change::ScreenReader(on) => self.screen_reader = on,
        }
        self
    }

    /// Read GNOME's settings. Blocking: call it off the UI thread.
    pub fn read() -> Self {
        let get = crate::themes::get_gsettings_key;
        let held = Self::default();
        let flag = |schema, key, default| get(schema, key).map_or(default, |v| v == "true");
        Self {
            high_contrast: flag(INTERFACE_A11Y, "high-contrast", held.high_contrast),
            large_text: get(INTERFACE, "text-scaling-factor")
                .and_then(|v| v.parse::<f64>().ok())
                .is_some_and(|f| f > 1.0),
            scrollbars: !flag(INTERFACE, "overlay-scrolling", !held.scrollbars),
            cursor_blink: flag(INTERFACE, "cursor-blink", held.cursor_blink),
            double_click: get(MOUSE, "double-click")
                .and_then(|v| v.trim_start_matches("int32 ").parse().ok())
                .unwrap_or(held.double_click),
            screen_reader: flag(APPLICATIONS, "screen-reader-enabled", held.screen_reader),
            has_orca: std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|dir| dir.join("orca").is_file())
            }),
        }
    }
}

const INTERFACE: &str = "org.gnome.desktop.interface";
const INTERFACE_A11Y: &str = "org.gnome.desktop.a11y.interface";
const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
const APPLICATIONS: &str = "org.gnome.desktop.a11y.applications";

/// The schema, key and value `change` writes.
pub fn setting(change: Change) -> (&'static str, &'static str, String) {
    match change {
        Change::HighContrast(on) => (INTERFACE_A11Y, "high-contrast", on.to_string()),
        Change::LargeText(on) => (
            INTERFACE,
            "text-scaling-factor",
            if on { LARGE_TEXT } else { 1.0 }.to_string(),
        ),
        Change::Scrollbars(on) => (INTERFACE, "overlay-scrolling", (!on).to_string()),
        Change::CursorBlink(on) => (INTERFACE, "cursor-blink", on.to_string()),
        Change::DoubleClick(ms) => (MOUSE, "double-click", ms.to_string()),
        Change::ScreenReader(on) => (APPLICATIONS, "screen-reader-enabled", on.to_string()),
    }
}

/// Write `change` where GNOME keeps it, and start or stop the screen reader.
/// Off the UI thread.
pub fn apply(change: Change) {
    let (schema, key, value) = setting(change);
    crate::themes::set_gsettings_key(schema, key, value);
    if let Change::ScreenReader(on) = change {
        screen_reader(on);
    }
}

/// Orca follows its key and quits by itself; starting it is the shell's job,
/// as GNOME Shell's.
pub fn screen_reader(on: bool) {
    if on {
        crate::run::detached("triton-orca", "orca", ["--replace"]);
    }
}

/// Animations in applications, which follow GNOME's switch.
pub fn animations(on: bool) {
    crate::themes::set_gsettings_key(INTERFACE, "enable-animations", on.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_land_in_gnomes_keys() {
        assert_eq!(
            setting(Change::LargeText(true)),
            (INTERFACE, "text-scaling-factor", "1.25".to_owned())
        );
        assert_eq!(
            setting(Change::Scrollbars(true)).2,
            "false",
            "always shown is overlay scrolling off"
        );
        let a11y = A11y::default().with(Change::DoubleClick(600));
        assert_eq!(a11y.double_click, 600);
    }
}
