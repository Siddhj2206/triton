//! The Settings window: pages in a sidebar, one page beside it. In a narrow
//! window the two take turns, and typing anywhere searches.
//!
//! A setting is shown only if something obeys it.

mod blocks;
mod catalog;
mod page;
mod view;

pub(crate) use self::view::{closes, nav_key, view};
use crate::keys::KeyPress;
use crate::niri::input::PowerKey;
use crate::niri::layout::Layout;
use crate::niri::window_rules::WindowRule;
use crate::pointer::{Change, Device};
use crate::prefs::{Accent, SuspendAfter};
use crate::schedule::Schedule;
pub use crate::shell::{AppChoice, Privacy};
use crate::state::BarMode;
use crate::surfaces::panel::quick_settings;
pub use catalog::{Page, search};
pub(crate) use page::appearance::hero_key;
pub(crate) use page::calendar::links as calendar_links;
pub use page::calendar::links::CalendarMsg;
pub use page::calendar::weather::WeatherMsg;
pub use page::displays::draft::{DisplayMsg, Draft, Fit, Picker};
pub use page::keyboard::draft::Draft as KeyboardDraft;
pub use page::keyboard::draft::KeyboardMsg;
pub use page::keyboard::draft::Part as KeyboardPart;
pub use page::network::draft::Draft as NetworkDraft;
pub use page::network::draft::Form as WifiForm;
pub use page::network::draft::{NetField, NetworkMsg, Security};
pub use page::shortcuts::draft::Draft as ShortcutDraft;
pub use page::shortcuts::draft::{Field, Form, ShortcutMsg, Taken, Target};
pub use page::system::draft::Draft as SystemDraft;
pub use page::system::draft::Field as SystemField;
pub use page::system::draft::Held as SystemHeld;
pub use page::system::draft::SystemMsg;
pub(crate) use page::users::FINGERS;
pub use page::windows::draft::{RuleField, WindowRuleMsg, WindowRulesDraft};
use std::path::PathBuf;
use std::time::Duration;
use triton_design::color::Variant;
use triton_engine::{Key, NodeKey, SurfaceSpec, WindowSpec};
use triton_kit::TextInputState;
use triton_services::defaults::Kind;
use triton_services::{Command, PowerProfile};

/// Desktop-file id of the window, for window rules.
pub const APP_ID: &str = "org.triton.Settings";
pub(crate) const SIZE: (u32, u32) = (920, 640);
const MIN_SIZE: (u32, u32) = (560, 440);

pub(crate) fn surface_spec() -> SurfaceSpec {
    SurfaceSpec::window(
        WindowSpec {
            title: "Settings".to_owned(),
            app_id: APP_ID.to_owned(),
            min_size: Some(MIN_SIZE),
        },
        SIZE,
    )
}

/// A list on the Appearance page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeList {
    Cursors,
    Icons,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsMsg {
    Show(Page),
    /// Back to the list of pages, in a narrow window.
    Browse,
    /// A key nothing else took, and whether the window is narrow.
    Key(KeyPress, bool),
    Variant(Variant),
    Accent(Accent),
    ChooseWallpaper,
    Schedule(Schedule),
    /// Open one of the inline lists, or close it if it is open.
    Toggle(OpenList),
    CursorTheme(String),
    CursorSize(u8),
    IconTheme(String),
    ReduceMotion(bool),
    /// One of GNOME's accessibility settings.
    A11y(crate::accessibility::Change),
    /// niri's `focus-follows-mouse`.
    HoverFocus(bool),
    BarMode(BarMode),
    RevealDelay(Duration),
    KeyHints(bool),
    /// Which of the machine's readings the bar shows.
    BarStats(crate::state::BarStats),
    /// Put an item in a section of the bar, at its end, or off the bar.
    BarPlace(
        crate::surfaces::bar_layout::BarItem,
        Option<crate::surfaces::bar_layout::Section>,
    ),
    /// Move an item one place towards the start of its section.
    BarRaise(crate::surfaces::bar_layout::BarItem),
    /// Show a Quick Settings tile, last, or hide it.
    QsTile(crate::surfaces::panel::quick_settings::TileId, bool),
    /// Move a Quick Settings tile one place towards the start.
    QsTileRaise(crate::surfaces::panel::quick_settings::TileId),
    SuspendAfter(SuspendAfter),
    DoNotDisturb(bool),
    PowerProfile(PowerProfile),
    ChargeLimit(u8),
    /// Minutes before dimming and before blanking.
    Idle(u32, u32),
    LidSuspends(bool),
    LowBatterySaver(bool),
    /// Which event sounds play.
    Sounds(crate::sounds::Sounds),
    /// Minutes before the screens go off once locked.
    LockedOff(SuspendAfter),
    PowerKey(PowerKey),
    Display(DisplayMsg),
    Shortcut(ShortcutMsg),
    Keyboard(KeyboardMsg),
    Pointer(Device, Change),
    /// The right button primary, on the mouse and the touchpad alike.
    PrimaryButton(bool),
    /// Paste what is selected with the middle button.
    MiddlePaste(bool),
    /// The test area felt something.
    PointerTest(crate::pointer::Hit),
    Network(NetworkMsg),
    /// When night light is warm; `Off` is around the clock.
    NightSchedule(Schedule),
    NightTemperature(u32),
    /// What an application's notifications may do.
    NoticeApp(crate::notice_apps::NoticeApp),
    Privacy(Privacy),
    /// The layout and global corner radius as they should now be.
    Layout(Box<Layout>),
    /// The window rules in `triton/window-rules.kdl`.
    WindowRules(Vec<WindowRule>),
    /// Actions on the Windows page's window-rules list and modal editor.
    WindowRule(WindowRuleMsg),
    Apps(AppChoice),
    /// A screen's colour profile, or none.
    ColorProfile(String, Option<std::path::PathBuf>),
    /// Users, Date & Time and Region.
    System(SystemMsg),
    /// A request a page makes of the system as it is.
    Service(Command),
    AutoZone(bool),
    TwelveHour(bool),
    /// The language, and the formats.
    Locale(String, String),
    /// Units, apart from the other formats.
    Measure(crate::locale::Measure),
    Alert(Option<PathBuf>),
    /// Let the volume go past 100 %.
    OverAmplify(bool),
    /// Stop putting back this remembered arrangement of screens.
    ForgetArrangement(usize),
    Calendar(CalendarMsg),
    Weather(WeatherMsg),
}

/// The inline list open under a row. Only one is open at a time, and
/// showing another page closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenList {
    /// Cursors or icons, on Appearance.
    Theme(ThemeList),
    Pick(Picking),
    Display(Picker),
    Keyboard(KeyboardPart),
    /// Time zone, language or formats.
    System(SystemField),
}

impl OpenList {
    /// Open `which` in `slot`, or close it if it is the one open.
    pub fn toggle(slot: &mut Option<Self>, which: Self) {
        *slot = (*slot != Some(which)).then_some(which);
    }
}

/// A picker on the Windows or Apps page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picking {
    /// A new window rule's application.
    Rule,
    /// The window rule being changed.
    EditRule(usize),
    Default(Kind),
    Autostart,
    /// A screen's colour profile.
    ColorProfile,
}

/// The open window.
#[derive(Debug, Clone)]
pub struct State {
    pub page: Page,
    pub query: TextInputState,
    /// Narrow: the list of pages is up rather than a page.
    pub browsing: bool,
    /// Wi-Fi, Bluetooth and sound behave as they do in Quick Settings.
    pub(crate) controls: quick_settings::State,
    /// Display choices not yet applied.
    pub displays: Draft,
    pub shortcuts: ShortcutDraft,
    pub keyboard: KeyboardDraft,
    /// The one inline list open, on whichever page.
    pub list: Option<OpenList>,
    pub network: NetworkDraft,
    pub system: SystemDraft,
    pub calendar: page::calendar::links::Draft,
    pub weather: page::calendar::weather::Draft,
    pub window_rules: WindowRulesDraft,
    /// The microphone's level, from 0 to 100, while the Sound page meters it.
    pub mic_level: Option<u8>,
    /// What the pointer test area last felt, and when; the last primary click.
    pub pointer_test: Option<(crate::pointer::Hit, std::time::Instant)>,
    pub last_click: Option<std::time::Instant>,
}

impl State {
    pub(crate) fn new() -> Self {
        Self {
            page: Page::Appearance,
            query: TextInputState::new(""),
            browsing: false,
            controls: quick_settings::State::default(),
            displays: Draft::default(),
            shortcuts: ShortcutDraft::default(),
            keyboard: KeyboardDraft::default(),
            list: None,
            network: NetworkDraft::default(),
            system: SystemDraft::default(),
            calendar: page::calendar::links::Draft::default(),
            weather: page::calendar::weather::Draft::default(),
            window_rules: WindowRulesDraft::default(),
            mic_level: None,
            pointer_test: None,
            last_click: None,
        }
    }

    pub fn searching(&self) -> bool {
        !self.query.value.trim().is_empty()
    }

    /// What a key means to the window; the page to go to, if it names one.
    pub(crate) fn key(&mut self, press: &KeyPress, narrow: bool) -> Option<Page> {
        match press.key {
            Key::Escape if self.searching() => self.query = TextInputState::new(""),
            Key::Escape if narrow => self.browsing = true,
            Key::Up | Key::Down if !self.searching() => {
                let by = if press.key == Key::Up { -1 } else { 1 };
                return Some(self.page.step(by));
            }
            Key::Enter => return search(&self.query.value).first().map(|hit| hit.page),
            Key::Char('f' | 'F') if press.ctrl => self.browsing = narrow,
            _ if press.ctrl => {}
            _ => {
                let empty = self.query.value.is_empty();
                let _ = self.query.apply_key(&press.to_event());
                // Typing shows results where a page would be.
                if empty && !self.query.value.is_empty() {
                    self.browsing = false;
                }
            }
        }
        None
    }
}

pub(crate) fn search_key() -> NodeKey {
    NodeKey::named("settings-search")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key, utf8: Option<&str>) -> KeyPress {
        KeyPress {
            key,
            utf8: utf8.map(str::to_owned),
            ctrl: false,
            shift: false,
        }
    }

    #[test]
    fn typing_searches_and_enter_goes_to_the_first_hit() {
        let mut state = State::new();
        for letter in "dark".chars() {
            let typed = letter.to_string();
            state.key(&press(Key::Char(letter), Some(&typed)), false);
        }
        assert!(state.searching());
        assert_eq!(
            state.key(&press(Key::Enter, None), false),
            Some(Page::Appearance)
        );
        assert_eq!(state.key(&press(Key::Escape, None), false), None);
        assert!(!state.searching());
    }

    #[test]
    fn arrows_walk_the_pages_and_stop_at_the_ends() {
        let mut state = State::new();
        assert_eq!(
            state.key(&press(Key::Down, None), false),
            Some(Page::Windows)
        );
        state.page = Page::Network;
        assert_eq!(state.key(&press(Key::Up, None), false), Some(Page::Network));
    }

    #[test]
    fn escape_brings_the_list_back_when_narrow() {
        let mut state = State::new();
        state.key(&press(Key::Escape, None), true);
        assert!(state.browsing);
    }
}
