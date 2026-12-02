//! The keyboard: which layouts, how keys repeat, and the few xkb options
//! offered, read from and written to niri's `input` section.

use std::path::Path;
use std::sync::OnceLock;

use crate::niri::input::{Input, Part};

/// xkb holds four layouts at most.
pub const MAX_LAYOUTS: usize = 4;
/// niri's own defaults.
const REPEAT_DELAY: u32 = 600;
const REPEAT_RATE: u32 = 25;
pub const DELAY_RANGE: (u32, u32, u32) = (100, 2000, 50);
pub const RATE_RANGE: (u32, u32, u32) = (5, 100, 5);

const RULES: &str = "/usr/share/X11/xkb/rules/evdev.lst";
/// Where systemd-localed keeps the system's layout, which niri uses when its
/// config names none.
const SYSTEM: &str = "/etc/X11/xorg.conf.d/00-keyboard.conf";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub code: String,
    /// Empty for the plain layout.
    pub variant: String,
}

impl Layout {
    pub fn new(code: &str, variant: &str) -> Self {
        Self {
            code: code.to_owned(),
            variant: variant.to_owned(),
        }
    }
}

/// The layouts xkb knows, with their names.
#[derive(Debug, Default)]
pub struct Rules(Vec<(Layout, String)>);

impl Rules {
    pub fn parse(text: &str) -> Self {
        let mut rules = Vec::new();
        let mut section = "";
        for line in text.lines() {
            if let Some(name) = line.strip_prefix('!') {
                section = name.trim();
                continue;
            }
            let Some((id, rest)) = line.trim().split_once(char::is_whitespace) else {
                continue;
            };
            let rest = rest.trim();
            match section {
                "layout" if id != "custom" => {
                    rules.push((Layout::new(id, ""), rest.to_owned()));
                }
                // `intl  us: English (US, intl., with dead keys)`
                "variant" => {
                    if let Some((code, name)) = rest.split_once(':') {
                        rules.push((Layout::new(code, id), name.trim().to_owned()));
                    }
                }
                _ => {}
            }
        }
        rules.sort_by(|a, b| a.1.cmp(&b.1));
        Self(rules)
    }

    /// The system's list, read once.
    pub fn system() -> &'static Self {
        static RULES_READ: OnceLock<Rules> = OnceLock::new();
        RULES_READ.get_or_init(|| {
            std::fs::read_to_string(RULES).map_or_else(|_| Self::default(), |t| Self::parse(&t))
        })
    }

    pub fn name(&self, layout: &Layout) -> String {
        self.0
            .iter()
            .find(|(l, _)| l == layout)
            .map_or_else(|| layout.code.clone(), |(_, name)| name.clone())
    }

    /// Layouts whose name or code holds every word of `query`.
    pub fn find<'a>(&'a self, query: &str) -> impl Iterator<Item = (&'a Layout, &'a str)> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.0.iter().filter_map(move |(layout, name)| {
            let hay = format!("{} {}", name.to_lowercase(), layout.code);
            words
                .iter()
                .all(|w| hay.contains(w.as_str()))
                .then_some((layout, name.as_str()))
        })
    }

    /// A few letters for the bar: the code of the layout niri calls `name`.
    pub fn short(&self, name: &str) -> String {
        let code = self.0.iter().find(|(_, n)| n == name).map_or_else(
            || name.chars().take(2).collect(),
            |(layout, _)| layout.code.clone(),
        );
        code.to_uppercase()
    }
}

/// How layouts are switched from the keyboard, as xkb options.
pub const SWITCHING: [(&str, &str); 5] = [
    ("", "None"),
    ("grp:alt_shift_toggle", "Alt+Shift"),
    ("grp:shifts_toggle", "Both Shift keys"),
    ("grp:alt_space_toggle", "Alt+Space"),
    ("grp:caps_toggle", "Caps Lock"),
];

pub const COMPOSE: [(&str, &str); 11] = [
    ("", "Off"),
    ("compose:ralt", "Right Alt"),
    ("compose:lwin", "Left Super"),
    ("compose:rwin", "Right Super"),
    ("compose:menu", "Menu key"),
    ("compose:lctrl", "Left Ctrl"),
    ("compose:rctrl", "Right Ctrl"),
    ("compose:caps", "Caps Lock"),
    ("compose:sclk", "Scroll Lock"),
    ("compose:prsc", "Print Screen"),
    ("compose:ins", "Insert"),
];

pub const CAPS: [(&str, &str); 6] = [
    ("", "Caps Lock"),
    ("ctrl:nocaps", "Ctrl"),
    ("caps:escape", "Escape"),
    ("caps:swapescape", "Swap with Escape"),
    ("caps:backspace", "Backspace"),
    ("caps:none", "Nothing"),
];

/// The three choices made through xkb options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Switching,
    Compose,
    CapsLock,
}

impl Choice {
    pub fn offered(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Switching => &SWITCHING,
            Self::Compose => &COMPOSE,
            Self::CapsLock => &CAPS,
        }
    }

    /// Whether `option` is an answer to this choice.
    fn owns(self, option: &str) -> bool {
        match self {
            Self::Switching => option.starts_with("grp:"),
            Self::Compose => option.starts_with("compose:"),
            Self::CapsLock => option.starts_with("caps:") || option == "ctrl:nocaps",
        }
    }
}

const fn uses_caps_key(option: &str) -> bool {
    matches!(
        option.as_bytes(),
        b"compose:caps" | b"grp:caps_toggle" | b"ctrl:nocaps"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyboard {
    pub layouts: Vec<Layout>,
    pub options: Vec<String>,
    pub repeat_delay: u32,
    pub repeat_rate: u32,
    pub numlock: bool,
    /// A keymap file decides the layouts and options instead.
    pub keymap_file: Option<String>,
}

impl Default for Keyboard {
    fn default() -> Self {
        Self {
            layouts: vec![Layout::new("us", "")],
            options: Vec::new(),
            repeat_delay: REPEAT_DELAY,
            repeat_rate: REPEAT_RATE,
            numlock: false,
            keymap_file: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Add(Layout),
    Remove(usize),
    /// Move the layout at this place one up.
    Raise(usize),
    /// An option of [`Choice::offered`], by its xkb name.
    Option(Choice, &'static str),
    RepeatDelay(u32),
    RepeatRate(u32),
    NumLock(bool),
}

fn list(text: Option<String>) -> Vec<String> {
    text.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_owned())
        .collect()
}

fn pair(codes: Option<String>, variants: Option<String>) -> Vec<Layout> {
    let variants = list(variants);
    list(codes)
        .iter()
        .enumerate()
        .filter(|(_, code)| !code.is_empty())
        .map(|(i, code)| Layout::new(code, variants.get(i).map_or("", String::as_str)))
        .collect()
}

/// The layout and options systemd-localed holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct System {
    layouts: Vec<Layout>,
    options: Option<String>,
}

impl System {
    pub fn parse(text: &str) -> Self {
        let option = |name: &str| {
            text.lines().find_map(|line| {
                let mut parts = line.trim().strip_prefix("Option")?.split('"');
                (parts.nth(1)? == name)
                    .then(|| parts.nth(1).map(str::to_owned))
                    .flatten()
            })
        };
        Self {
            layouts: pair(option("XkbLayout"), option("XkbVariant")),
            options: option("XkbOptions"),
        }
    }

    pub fn read() -> Self {
        std::fs::read_to_string(Path::new(SYSTEM))
            .map_or_else(|_| Self::default(), |t| Self::parse(&t))
    }
}

impl Keyboard {
    pub fn of(input: &Input, system: &System) -> Self {
        let keys = input.section(Part::Keyboard);
        let xkb = input.xkb();
        let number =
            |name: &str, or: u32| keys.value(name).and_then(|v| v.parse().ok()).unwrap_or(or);
        // niri asks the system only when its config says nothing of xkb.
        let silent = ["rules", "model", "layout", "variant", "options"]
            .iter()
            .all(|name| xkb.value(name).is_none_or(|v| v.is_empty()));
        let (mut layouts, options) = if silent {
            (system.layouts.clone(), system.options.clone())
        } else {
            (
                pair(xkb.value("layout"), xkb.value("variant")),
                xkb.value("options"),
            )
        };
        if layouts.is_empty() {
            layouts = vec![Layout::new("us", "")];
        }
        Self {
            layouts,
            options: list(options)
                .into_iter()
                .filter(|o| !o.is_empty())
                .collect(),
            repeat_delay: number("repeat-delay", REPEAT_DELAY),
            repeat_rate: number("repeat-rate", REPEAT_RATE),
            numlock: keys.flag("numlock"),
            keymap_file: xkb.value("file"),
        }
    }

    /// The option answering `choice`; one set by hand may not be offered.
    pub fn chosen(&self, choice: Choice) -> &str {
        // Ctrl on Caps Lock is a `ctrl:` option, the rest are `caps:`.
        self.options
            .iter()
            .find(|o| choice.owns(o))
            .map_or("", String::as_str)
    }

    fn choose(&mut self, choice: Choice, option: &str) {
        self.options.retain(|o| !choice.owns(o));
        // One key can only do one of these.
        if uses_caps_key(option) || (choice == Choice::CapsLock && !option.is_empty()) {
            self.options
                .retain(|o| !uses_caps_key(o) && !Choice::CapsLock.owns(o));
        }
        if !option.is_empty() {
            self.options.push(option.to_owned());
        }
    }

    /// Make `change`, here and in what niri is told.
    pub fn change(&mut self, change: Change, input: &mut Input) {
        let before = self.clone();
        match change {
            Change::Add(layout) => {
                if self.layouts.len() < MAX_LAYOUTS && !self.layouts.contains(&layout) {
                    self.layouts.push(layout);
                }
            }
            Change::Remove(at) => {
                if self.layouts.len() > 1 && at < self.layouts.len() {
                    self.layouts.remove(at);
                }
            }
            Change::Raise(at) => {
                if at > 0 && at < self.layouts.len() {
                    self.layouts.swap(at - 1, at);
                }
            }
            Change::Option(choice, option) => self.choose(choice, option),
            Change::RepeatDelay(ms) => self.repeat_delay = ms,
            Change::RepeatRate(rate) => self.repeat_rate = rate,
            Change::NumLock(on) => self.numlock = on,
        }
        if self.layouts != before.layouts || self.options != before.options {
            let join = |f: fn(&Layout) -> &str, layouts: &[Layout]| {
                layouts.iter().map(f).collect::<Vec<_>>().join(",")
            };
            let codes = join(|l| &l.code, &self.layouts);
            let variants = join(|l| &l.variant, &self.layouts);
            let options = self.options.join(",");
            input.edit_xkb(|xkb| {
                xkb.set_text("layout", &codes);
                if self.layouts.iter().any(|l| !l.variant.is_empty()) {
                    xkb.set_text("variant", &variants);
                } else {
                    xkb.set("variant", None);
                }
                // An empty list still has to override one set before.
                xkb.set_text("options", &options);
            });
        }
        if self.repeat_delay != before.repeat_delay {
            input.edit_keyboard("repeat-delay", self.repeat_delay.to_string());
        }
        if self.repeat_rate != before.repeat_rate {
            input.edit_keyboard("repeat-rate", self.repeat_rate.to_string());
        }
        if self.numlock != before.numlock {
            input.edit_keyboard("numlock", self.numlock.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_layout_is_kept_when_an_option_is_first_set() {
        let system = System::parse(
            "Section \"InputClass\"\n    Option \"XkbLayout\" \"de,us\"\n    \
             Option \"XkbVariant\" \",intl\"\nEndSection\n",
        );
        let mut input = Input::default();
        let mut keyboard = Keyboard::of(&input, &system);
        assert_eq!(keyboard.layouts[1], Layout::new("us", "intl"));
        keyboard.change(Change::Option(Choice::Compose, "compose:ralt"), &mut input);
        assert_eq!(input.xkb().value("layout").as_deref(), Some("de,us"));
        assert_eq!(input.xkb().value("variant").as_deref(), Some(",intl"));
        assert_eq!(Keyboard::of(&input, &System::default()), keyboard);
    }

    #[test]
    fn the_caps_lock_key_does_one_thing() {
        let mut input = Input::default();
        let mut keyboard = Keyboard::default();
        let mut pick = |choice, option| {
            keyboard.change(Change::Option(choice, option), &mut input);
            keyboard.options.join(",")
        };
        pick(Choice::Switching, "grp:caps_toggle");
        assert_eq!(pick(Choice::CapsLock, "ctrl:nocaps"), "ctrl:nocaps");
        assert_eq!(pick(Choice::Compose, "compose:caps"), "compose:caps");
        assert_eq!(
            pick(Choice::Switching, "grp:alt_shift_toggle"),
            "compose:caps,grp:alt_shift_toggle"
        );
        assert_eq!(
            pick(Choice::CapsLock, "caps:escape"),
            "grp:alt_shift_toggle,caps:escape"
        );
    }

    #[test]
    fn the_last_layout_stays() {
        let mut input = Input::default();
        let mut keyboard = Keyboard::default();
        keyboard.change(Change::Remove(0), &mut input);
        keyboard.change(Change::Add(Layout::new("de", "")), &mut input);
        keyboard.change(Change::Raise(1), &mut input);
        assert_eq!(input.xkb().value("layout").as_deref(), Some("de,us"));
    }

    #[test]
    fn layouts_are_named_and_found() {
        let rules = Rules::parse(
            "! layout\n  us  English (US)\n  de  German\n! variant\n  intl  us: English (intl.)\n",
        );
        assert_eq!(rules.name(&Layout::new("us", "intl")), "English (intl.)");
        let found: Vec<_> = rules.find("engl us").map(|(_, n)| n).collect();
        assert_eq!(found, ["English (US)", "English (intl.)"]);
        assert_eq!(rules.short("German"), "DE");
    }
}
