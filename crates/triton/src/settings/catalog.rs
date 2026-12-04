//! The pages of Settings in sidebar order, and what can be searched for.

use triton_design::icon::Icon;

use crate::fuzzy;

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
        "Hidden network",
        "wifi enterprise 802.1x peap ttls",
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
    entry("Screen blank", "idle dim off timeout lock", Page::Power),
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
    entry("Num Lock", "keyboard numpad start", Page::Keyboard),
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
    entry("Dark and light", "theme mode style", Page::Appearance),
    entry("Accent color", "theme colour palette", Page::Appearance),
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
    entry("Column width", "window size default center", Page::Windows),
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
    entry("Autostart", "startup login launch", Page::Apps),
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
        "Alert volume",
        "bell beep event sounds loudness",
        Page::Sound,
    ),
    entry(
        "Natural scrolling and speed",
        "touchpad two finger",
        Page::Pointer,
    ),
    entry("Left-handed mouse", "primary button swap", Page::Pointer),
    entry("Scroll method", "two finger edge touchpad", Page::Pointer),
    entry(
        "Click method",
        "touchpad secondary right click areas",
        Page::Pointer,
    ),
    entry("Dim screen", "idle brightness", Page::Power),
    entry(
        "Automatic suspend",
        "sleep idle battery plugged",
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
        "Automatic date and time",
        "ntp network clock",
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
