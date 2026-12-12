//! The pages of Settings in sidebar order, and what can be searched for.

use triton_design::icon::Icon;

use crate::util::fuzzy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Network,
    Bluetooth,
    Displays,
    Sound,
    Power,
    Pointer,
    Keyboard,
    Shortcuts,
    Printers,
    Appearance,
    Windows,
    Bar,
    Calendar,
    Notifications,
    Apps,
    Accessibility,
    Privacy,
    Users,
    DateTime,
    Region,
    About,
}

impl Page {
    pub const ALL: [Self; 21] = [
        Self::Network,
        Self::Bluetooth,
        Self::Displays,
        Self::Sound,
        Self::Power,
        Self::Pointer,
        Self::Keyboard,
        Self::Shortcuts,
        Self::Printers,
        Self::Appearance,
        Self::Windows,
        Self::Bar,
        Self::Calendar,
        Self::Notifications,
        Self::Apps,
        Self::Accessibility,
        Self::Privacy,
        Self::Users,
        Self::DateTime,
        Self::Region,
        Self::About,
    ];

    /// The name `triton msg settings` takes.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Bluetooth => "bluetooth",
            Self::Displays => "displays",
            Self::Sound => "sound",
            Self::Power => "power",
            Self::Keyboard => "keyboard",
            Self::Pointer => "mouse",
            Self::Printers => "printers",
            Self::Shortcuts => "shortcuts",
            Self::Appearance => "appearance",
            Self::Bar => "bar",
            Self::Calendar => "calendar",
            Self::Notifications => "notifications",
            Self::Windows => "windows",
            Self::Apps => "apps",
            Self::Privacy => "privacy",
            Self::Users => "users",
            Self::DateTime => "date-time",
            Self::Region => "region",
            Self::Accessibility => "accessibility",
            Self::About => "about",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.name() == name)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Network => "Network",
            Self::Bluetooth => "Bluetooth",
            Self::Displays => "Displays",
            Self::Sound => "Sound",
            Self::Power => "Power",
            Self::Keyboard => "Keyboard",
            Self::Pointer => "Mouse & Touchpad",
            Self::Printers => "Printers",
            Self::Shortcuts => "Shortcuts",
            Self::Appearance => "Appearance",
            Self::Bar => "Bar & Shell",
            Self::Calendar => "Calendar & Weather",
            Self::Notifications => "Notifications",
            Self::Windows => "Windows",
            Self::Apps => "Apps",
            Self::Privacy => "Privacy & Security",
            Self::Users => "Users",
            Self::DateTime => "Date & Time",
            Self::Region => "Region & Language",
            Self::Accessibility => "Accessibility",
            Self::About => "About",
        }
    }

    /// The sidebar heading the page sits under.
    pub const fn group(self) -> &'static str {
        match self {
            Self::Network | Self::Bluetooth => "CONNECT",
            Self::Displays
            | Self::Sound
            | Self::Power
            | Self::Keyboard
            | Self::Pointer
            | Self::Printers
            | Self::Shortcuts => "DEVICES",
            Self::Appearance
            | Self::Windows
            | Self::Bar
            | Self::Calendar
            | Self::Notifications
            | Self::Apps => "DESKTOP",
            Self::Privacy
            | Self::Users
            | Self::DateTime
            | Self::Region
            | Self::Accessibility
            | Self::About => "SYSTEM",
        }
    }

    pub const fn icon(self) -> Icon {
        match self {
            Self::Network => Icon::Wifi,
            Self::Bluetooth => Icon::Bluetooth,
            Self::Displays => Icon::Monitor,
            Self::Sound => Icon::VolumeUp,
            Self::Power => Icon::Bolt,
            Self::Keyboard => Icon::Keyboard,
            Self::Pointer => Icon::Mouse,
            Self::Printers => Icon::Print,
            Self::Shortcuts => Icon::Keyboard,
            Self::Appearance => Icon::Palette,
            Self::Bar => Icon::Toolbar,
            Self::Calendar => Icon::Event,
            Self::Notifications => Icon::Notifications,
            Self::Windows => Icon::WebAsset,
            Self::Apps => Icon::Apps,
            Self::Privacy => Icon::Lock,
            Self::Users => Icon::Person,
            Self::DateTime => Icon::Schedule,
            Self::Region => Icon::Language,
            Self::Accessibility => Icon::AccessibilityNew,
            Self::About => Icon::Info,
        }
    }

    /// `by` pages down the sidebar, stopping at its ends.
    pub(crate) fn step(self, by: i32) -> Self {
        let at = Self::ALL
            .iter()
            .position(|&p| p == self)
            .expect("Page::ALL lists every page");
        let last = Self::ALL.len() - 1;
        let to = at.saturating_add_signed(by as isize).min(last);
        Self::ALL[to]
    }
}

/// A setting search can find: what it is called, other words for it, its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub title: &'static str,
    keywords: &'static str,
    pub page: Page,
}

const fn entry(title: &'static str, keywords: &'static str, page: Page) -> Entry {
    Entry {
        title,
        keywords,
        page,
    }
}

const ENTRIES: &[Entry] = &[
    entry("Wi-Fi", "network wireless internet password", Page::Network),
    entry(
        "Join other network",
        "wifi enterprise 802.1x peap ttls hidden",
        Page::Network,
    ),
    entry("VPN", "wireguard openvpn network", Page::Network),
    entry(
        "Import VPN",
        "wireguard openvpn file ovpn conf",
        Page::Network,
    ),
    entry("Wired", "ethernet cable lan network", Page::Network),
    entry(
        "IP address",
        "ipv4 ipv6 static manual dhcp gateway",
        Page::Network,
    ),
    entry("DNS", "name servers resolver network", Page::Network),
    entry("Metered connection", "data limit network", Page::Network),
    entry("Proxy", "http https socks pac network", Page::Network),
    entry("Bluetooth", "pair devices headphones", Page::Bluetooth),
    entry("Resolution", "screen monitor size display", Page::Displays),
    entry(
        "Remembered arrangements",
        "display profiles saved layouts monitors docking",
        Page::Displays,
    ),
    entry("Scale", "scaling size hidpi display", Page::Displays),
    entry("Refresh rate", "hz vrr variable display", Page::Displays),
    entry("Orientation", "rotate portrait display", Page::Displays),
    entry(
        "Arrange displays",
        "monitor position multiple",
        Page::Displays,
    ),
    entry("Brightness", "screen backlight display", Page::Displays),
    entry("Night light", "blue warm display", Page::Displays),
    entry("Volume", "audio loudness sound", Page::Sound),
    entry("Output device", "speakers headphones audio", Page::Sound),
    entry("Input device", "microphone mic audio", Page::Sound),
    entry(
        "Over-amplification",
        "volume above 100 boost louder",
        Page::Sound,
    ),
    entry("Balance", "left right speakers stereo", Page::Sound),
    entry(
        "Test speakers",
        "speaker test left right channels",
        Page::Sound,
    ),
    entry("Input level", "microphone mic meter test", Page::Sound),
    entry("Charge limit", "battery health preserve", Page::Power),
    entry(
        "Automatic power saver",
        "low battery profile mode",
        Page::Power,
    ),
    entry(
        "When the battery is nearly empty",
        "critical hibernate power off",
        Page::Power,
    ),
    entry(
        "Kept awake by",
        "inhibitors sleep idle prevent",
        Page::Power,
    ),
    entry(
        "Turn off screen",
        "idle dim off timeout lock blank",
        Page::Power,
    ),
    entry(
        "Screen off once locked",
        "lock screen monitor display timeout",
        Page::Power,
    ),
    entry("Lid and power button", "close laptop suspend", Page::Power),
    entry(
        "Power mode",
        "battery saver performance profile",
        Page::Power,
    ),
    entry("Keyboard layout", "language input source", Page::Keyboard),
    entry(
        "Switch layouts",
        "keyboard language shortcut",
        Page::Keyboard,
    ),
    entry("Compose key", "special characters accents", Page::Keyboard),
    entry("Caps Lock", "ctrl escape remap key", Page::Keyboard),
    entry("Key repeat", "keyboard delay rate speed", Page::Keyboard),
    entry(
        "Num Lock on startup",
        "keyboard numpad start",
        Page::Keyboard,
    ),
    entry(
        "Pointer speed",
        "mouse touchpad acceleration",
        Page::Pointer,
    ),
    entry(
        "Natural scrolling",
        "mouse touchpad direction",
        Page::Pointer,
    ),
    entry("Tap to click", "touchpad trackpad", Page::Pointer),
    entry("Touchpad", "trackpad on off enable disable", Page::Pointer),
    entry(
        "Acceleration",
        "mouse touchpad pointer speed flat adaptive",
        Page::Pointer,
    ),
    entry("Disable while typing", "touchpad palm", Page::Pointer),
    entry(
        "Primary button",
        "left handed right mouse buttons swap",
        Page::Pointer,
    ),
    entry("Scroll speed", "mouse touchpad wheel factor", Page::Pointer),
    entry(
        "Middle-click paste",
        "primary selection mouse button",
        Page::Pointer,
    ),
    entry("Test settings", "mouse double click try", Page::Pointer),
    entry(
        "Keyboard shortcuts",
        "keys bindings hotkeys",
        Page::Shortcuts,
    ),
    entry("Dark mode", "theme mode style light", Page::Appearance),
    entry("Accent", "theme colour palette color", Page::Appearance),
    entry("Wallpaper", "background picture", Page::Appearance),
    entry(
        "Dark style schedule",
        "night light mode sunset automatic",
        Page::Appearance,
    ),
    entry("Cursor theme", "pointer", Page::Appearance),
    entry("Icon theme", "icons", Page::Appearance),
    entry(
        "Reduce motion",
        "animation accessibility fades",
        Page::Accessibility,
    ),
    entry("High contrast", "accessibility seeing", Page::Accessibility),
    entry(
        "Large text",
        "accessibility font size scaling",
        Page::Accessibility,
    ),
    entry(
        "Always show scrollbars",
        "accessibility overlay",
        Page::Accessibility,
    ),
    entry(
        "Cursor blinking",
        "accessibility text caret",
        Page::Accessibility,
    ),
    entry(
        "Activate windows on hover",
        "focus follows mouse pointer",
        Page::Accessibility,
    ),
    entry(
        "Double-click delay",
        "accessibility mouse speed",
        Page::Accessibility,
    ),
    entry(
        "Screen reader",
        "orca accessibility blind",
        Page::Accessibility,
    ),
    entry("Bar", "autohide pinned hidden top panel", Page::Bar),
    entry("Reveal delay", "bar edge hover", Page::Bar),
    entry(
        "System readings",
        "processor cpu memory temperature network speed",
        Page::Bar,
    ),
    entry(
        "Bar items",
        "move widgets left centre center right order clock weather media player tray status",
        Page::Bar,
    ),
    entry(
        "Quick Settings tiles",
        "toggles order add remove processor memory graphics disk network readings",
        Page::Bar,
    ),
    entry(
        "Show key hints",
        "keyboard shortcuts launcher switcher strip",
        Page::Shortcuts,
    ),
    entry(
        "Apps and commands",
        "shortcuts terminal spawn",
        Page::Shortcuts,
    ),
    entry(
        "Workspaces",
        "shortcuts workspace focus move",
        Page::Shortcuts,
    ),
    entry("Monitors", "shortcuts monitor focus move", Page::Shortcuts),
    entry(
        "Screenshots",
        "shortcuts screenshot screencast",
        Page::Shortcuts,
    ),
    entry("Calendars", "events ics ical google agenda", Page::Calendar),
    entry(
        "Weather",
        "forecast city location temperature units",
        Page::Calendar,
    ),
    entry(
        "Do not disturb",
        "notifications quiet silence",
        Page::Notifications,
    ),
    entry("Gaps", "window layout spacing niri", Page::Windows),
    entry(
        "Focus ring and border",
        "window outline width",
        Page::Windows,
    ),
    entry("Corner radius", "window rounded corners", Page::Windows),
    entry(
        "New window width",
        "window size default center column",
        Page::Windows,
    ),
    entry("Window rules", "floating maximized app", Page::Windows),
    entry(
        "App notifications",
        "banners per app mute",
        Page::Notifications,
    ),
    entry(
        "Default apps",
        "browser mail music video photos",
        Page::Apps,
    ),
    entry(
        "Start at sign-in",
        "startup login launch autostart",
        Page::Apps,
    ),
    entry(
        "Screen lock",
        "automatic delay suspend security",
        Page::Privacy,
    ),
    entry(
        "Notifications on the lock screen",
        "privacy hide",
        Page::Notifications,
    ),
    entry(
        "Empty trash automatically",
        "privacy delete old files",
        Page::Privacy,
    ),
    entry(
        "Delete temporary files automatically",
        "privacy tmp clean old",
        Page::Privacy,
    ),
    entry(
        "Per-app volume",
        "application mixer mute stream",
        Page::Sound,
    ),
    entry("Alert sound", "bell beep event notification", Page::Sound),
    entry(
        "Event sounds",
        "login alert sounds bell effects",
        Page::Sound,
    ),
    entry(
        "Alert volume",
        "bell beep event sounds loudness",
        Page::Sound,
    ),
    entry(
        "Natural scrolling and speed",
        "touchpad two finger",
        Page::Pointer,
    ),
    entry(
        "Primary button",
        "primary button swap left-handed mouse",
        Page::Pointer,
    ),
    entry(
        "Click method",
        "touchpad secondary right click areas",
        Page::Pointer,
    ),
    entry("Dim screen", "idle brightness", Page::Power),
    entry(
        "Suspend when idle",
        "sleep idle battery plugged automatic",
        Page::Power,
    ),
    entry("Variable refresh rate", "vrr adaptive sync", Page::Displays),
    entry(
        "Night light temperature",
        "warm colour kelvin",
        Page::Displays,
    ),
    entry(
        "Night light schedule",
        "sunset sunrise hours",
        Page::Displays,
    ),
    entry("Cursor size", "pointer large", Page::Accessibility),
    entry("Name", "account user full real", Page::Users),
    entry("Printers", "printing cups queue jobs", Page::Printers),
    entry(
        "Color profile",
        "icc calibration colour colord vcgt",
        Page::Displays,
    ),
    entry(
        "Add a printer",
        "printer network find driverless ipp",
        Page::Printers,
    ),
    entry(
        "Automatic login",
        "autologin greetd startup password",
        Page::Users,
    ),
    entry("Profile picture", "avatar photo face account", Page::Users),
    entry("Password", "change sign in login", Page::Users),
    entry(
        "Fingerprints",
        "fingerprint enrol unlock biometric",
        Page::Users,
    ),
    entry("Time zone", "location automatic city", Page::DateTime),
    entry(
        "Set time automatically",
        "ntp network clock automatic date",
        Page::DateTime,
    ),
    entry("Time format", "12 24 hour am pm clock", Page::DateTime),
    entry("Language", "locale translation", Page::Region),
    entry(
        "Formats",
        "region numbers dates currency paper",
        Page::Region,
    ),
    entry(
        "Units",
        "metric imperial celsius fahrenheit measurement",
        Page::Region,
    ),
    entry("About Triton", "version configuration file", Page::About),
    entry("Device name", "hostname rename computer", Page::About),
    entry(
        "Firmware version",
        "bios kernel hardware model",
        Page::About,
    ),
];

/// The settings matching `query`, best first.
pub fn search(query: &str) -> Vec<Entry> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(i32, Entry)> = ENTRIES
        .iter()
        .filter_map(|&e| Some((fuzzy::score(query, e.title, e.keywords)?, e)))
        .collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use triton_engine::{HeadlessSession, ShellApp, SurfaceSize};

    use super::*;
    use crate::ipc::IpcCommand;
    use crate::settings::{DisplayMsg, SettingsMsg};
    use crate::state::{BackendMode, ShellEvent, SurfaceRole};
    use crate::{ShellMessage, TritonShell};

    /// Entries named for what they are about rather than by their row, and
    /// the text on the page they stand for. Rows shown only in a state the
    /// pretend machine is not in stand for the row they appear under.
    const ALIASES: &[(&str, &str)] = &[
        ("Import VPN", "Import from file"),
        ("VPN", "VPN and proxy"),
        // In the connection's details.
        ("IP address", "Details"),
        ("DNS", "Details"),
        ("Metered connection", "Details"),
        ("Arrange displays", "1  Built-in display"),
        // Shown once an arrangement has been remembered.
        ("Remembered arrangements", "1  Built-in display"),
        // Shown while night light is on.
        ("Night light temperature", "Night light"),
        ("Night light schedule", "Night light"),
        ("Output device", "Output"),
        ("Input device", "Input"),
        ("Test speakers", "Test"),
        ("Per-app volume", "Applications"),
        (
            "Screen off once locked",
            "Screen off once locked, on battery",
        ),
        ("Lid and power button", "Buttons"),
        ("Keyboard layout", "Layouts"),
        // Shown with two layouts or more.
        ("Switch layouts", "Layouts"),
        ("Key repeat", "Repeat delay"),
        ("Test settings", "Test"),
        ("Natural scrolling and speed", "Natural scrolling"),
        ("Keyboard shortcuts", "Shortcuts"),
        ("Dark style schedule", "Schedule"),
        ("Bar items", "Items"),
        // Each application that has notified gets its own group.
        ("App notifications", "Notifications"),
        (
            "Notifications on the lock screen",
            "Lock screen notifications",
        ),
        ("Focus ring and border", "Focus ring"),
        ("Profile picture", "Picture"),
        ("About Triton", "Triton"),
    ];

    fn texts(tree: &serde_json::Value, into: &mut Vec<String>) {
        match tree {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    match value {
                        serde_json::Value::String(text) if key == "text" => {
                            into.push(text.clone());
                        }
                        _ => texts(value, into),
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    texts(item, into);
                }
            }
            _ => {}
        }
    }

    /// The text and group headings of every page, as the pretend machine
    /// shows them.
    fn pages() -> Vec<(Page, Vec<String>, Vec<String>)> {
        use crate::settings::blocks::GROUPS;
        let mut shell = TritonShell::new(BackendMode::Fake);
        let state = shell.state_mut();
        state.a11y.has_orca = true;
        // What the host has installed: the same here as on any machine.
        state.catalog.locales.all = vec![(
            "en_US.UTF-8".to_owned(),
            "English (United States)".to_owned(),
        )];
        state.catalog.alerts = vec![("Bark".to_owned(), "/usr/share/sounds/bark.oga".into())];
        let mut session = HeadlessSession::new((1200.0, 900.0), 1.0);
        let (reply, _rx) = std::sync::mpsc::channel();
        let command = IpcCommand::Settings { page: None };
        let _ = shell.handle_event(ShellEvent::Ipc { command, reply }, session.now());
        let id = shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == SurfaceRole::Settings)
            .expect("settings open");
        let mut show = |shell: &mut TritonShell, msg: SettingsMsg| {
            let _ = shell.update(id, ShellMessage::Settings(msg), session.now());
            // A page reads what the host has installed as it opens: the same
            // here as on any machine (a CI container has no locales or sounds).
            let state = shell.state_mut();
            state.catalog.locales.all = vec![("en_US.UTF-8".to_owned(), "English".to_owned())];
            state.catalog.alerts = vec![("Bark".to_owned(), "/usr/share/sounds/bark.oga".into())];
            GROUPS.with(|g| g.borrow_mut().clear());
            session.render_surface(shell, id, SurfaceSize::Fixed(1200, 900));
            let tree = serde_json::from_str(&session.tree_json()).expect("tree");
            let mut found = Vec::new();
            texts(&tree, &mut found);
            let groups = GROUPS.with(|g| std::mem::take(&mut *g.borrow_mut()));
            (found, groups)
        };
        Page::ALL
            .into_iter()
            .map(|page| {
                let (mut found, mut groups) = show(&mut shell, SettingsMsg::Show(page));
                if page == Page::Displays {
                    // The external screen has the modes the built-in lacks.
                    let other = DisplayMsg::Select("DP-1".to_owned());
                    let (more, more_groups) = show(&mut shell, SettingsMsg::Display(other));
                    found.extend(more);
                    groups.extend(more_groups);
                }
                (page, found, groups)
            })
            .collect()
    }

    #[test]
    fn every_entry_names_a_row_on_its_page() {
        let pages = pages();
        let missing: Vec<_> = ENTRIES
            .iter()
            .filter_map(|entry| {
                let row = ALIASES
                    .iter()
                    .find(|(title, _)| *title == entry.title)
                    .map_or(entry.title, |(_, row)| row);
                let (_, found, _) = pages.iter().find(|(page, _, _)| *page == entry.page)?;
                (!found.iter().any(|text| text == row)).then_some((entry.title, row, entry.page))
            })
            .collect();
        assert!(missing.is_empty(), "entries with no row: {missing:?}");
        for (title, _) in ALIASES {
            assert!(
                ENTRIES.iter().any(|entry| entry.title == *title),
                "{title} is no longer an entry"
            );
        }
    }

    /// Group headings search need not reach: category labels whose rows have
    /// entries of their own, and device names from the pretend machine. A new
    /// group gets an entry instead, unless it is one of these kinds.
    const UNLISTED: &[&str] = &[
        "",
        "Connected",
        "Built-in display",
        "Dell Inc. U2720Q",
        "Speakers",
        "Alerts",
        "When idle",
        "General",
        "Mouse",
        "Special keys",
        "Typing",
        "Shell",
        "Windows",
        "Media and hardware keys",
        "System",
        "Cursor and icons",
        "Layout",
        "Seeing",
        "Pointing & clicking",
        "Trash & temporary files",
        "Sign-in",
    ];

    /// The other direction: a group added to a page is found by search, by
    /// its own title or a row alias on the same page.
    #[test]
    fn every_group_is_found_by_search() {
        let mut missing = Vec::new();
        for (page, _, headings) in pages() {
            for heading in headings {
                let entry = ENTRIES.iter().any(|e| {
                    e.page == page
                        && (e.title == heading
                            || ALIASES
                                .iter()
                                .any(|(t, row)| *t == e.title && *row == heading))
                });
                if !entry && !UNLISTED.contains(&heading.as_str()) {
                    missing.push((page, heading));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "groups search cannot find; add an entry to ENTRIES: {missing:?}"
        );
    }

    #[test]
    fn every_page_is_in_the_sidebar() {
        // A new page fails to compile here; give it the next number and
        // list it in `Page::ALL`.
        let number = |page: Page| match page {
            Page::Network => 0,
            Page::Bluetooth => 1,
            Page::Displays => 2,
            Page::Sound => 3,
            Page::Power => 4,
            Page::Pointer => 5,
            Page::Keyboard => 6,
            Page::Shortcuts => 7,
            Page::Printers => 8,
            Page::Appearance => 9,
            Page::Windows => 10,
            Page::Bar => 11,
            Page::Calendar => 12,
            Page::Notifications => 13,
            Page::Apps => 14,
            Page::Accessibility => 15,
            Page::Privacy => 16,
            Page::Users => 17,
            Page::DateTime => 18,
            Page::Region => 19,
            Page::About => 20,
        };
        let mut listed: Vec<usize> = Page::ALL.into_iter().map(number).collect();
        listed.sort_unstable();
        assert_eq!(listed, (0..=20).collect::<Vec<_>>());
    }
}
