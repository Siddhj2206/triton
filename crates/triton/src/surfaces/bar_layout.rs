//! What the bar holds and where: each item in the left corner, the centre or
//! the right corner, in order, or left off. Kept in `config.kdl` as one line,
//! `bar { layout "launcher workspaces title | media clock weather | …" }`.

use crate::surfaces::panel::PanelKind;

/// Something the bar can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarItem {
    Launcher,
    Workspaces,
    /// The focused window's icon and title.
    Title,
    /// The player, while there is one.
    Media,
    Clock,
    Weather,
    /// Screen sharing, microphone, camera and location chips.
    Privacy,
    /// The machine's readings chosen in Settings, each its own pill.
    Readings,
    /// Background apps.
    Tray,
    /// The keyboard layout, with two or more.
    Layout,
    /// Network, sound and battery; opens Quick Settings.
    Status,
    Notifications,
}

impl BarItem {
    pub const ALL: [Self; 12] = [
        Self::Launcher,
        Self::Workspaces,
        Self::Title,
        Self::Media,
        Self::Clock,
        Self::Weather,
        Self::Privacy,
        Self::Readings,
        Self::Tray,
        Self::Layout,
        Self::Status,
        Self::Notifications,
    ];

    /// How `config.kdl` spells it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::Workspaces => "workspaces",
            Self::Title => "title",
            Self::Media => "media",
            Self::Clock => "clock",
            Self::Weather => "weather",
            Self::Privacy => "privacy",
            Self::Readings => "readings",
            Self::Tray => "tray",
            Self::Layout => "layout",
            Self::Status => "status",
            Self::Notifications => "notifications",
        }
    }

    /// What Settings calls it.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Launcher => "Launcher",
            Self::Workspaces => "Workspaces",
            Self::Title => "Focused window",
            Self::Media => "Player",
            Self::Clock => "Clock",
            Self::Weather => "Weather",
            Self::Privacy => "Privacy indicators",
            Self::Readings => "System readings",
            Self::Tray => "Background apps",
            Self::Layout => "Keyboard layout",
            Self::Status => "Status",
            Self::Notifications => "Notifications",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.name() == name)
    }

    /// The popout this item opens, if any.
    pub const fn opens(self) -> Option<PanelKind> {
        match self {
            Self::Media | Self::Clock | Self::Weather => Some(PanelKind::Centre),
            Self::Readings => Some(PanelKind::Stats),
            Self::Tray => Some(PanelKind::Tray),
            Self::Status => Some(PanelKind::QuickSettings),
            Self::Notifications => Some(PanelKind::Notifications),
            Self::Launcher | Self::Workspaces | Self::Title | Self::Privacy | Self::Layout => None,
        }
    }
}

/// A part of the bar. The corners are one island each; in the centre each
/// item floats as its own, and the clock, when it is there, keeps the exact
/// middle of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Left,
    Centre,
    Right,
}

impl Section {
    pub const ALL: [Self; 3] = [Self::Left, Self::Centre, Self::Right];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Centre => "Center",
            Self::Right => "Right",
        }
    }
}

/// Where each item sits: its section and its place in it, or nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarLayout {
    /// Indexed as [`BarItem::ALL`].
    places: [Option<(Section, u8)>; BarItem::ALL.len()],
}

impl Default for BarLayout {
    fn default() -> Self {
        Self::parse(
            "launcher workspaces title | media clock weather | \
             privacy readings tray layout status notifications",
        )
        .unwrap_or(Self {
            places: [None; BarItem::ALL.len()],
        })
    }
}

fn index(item: BarItem) -> usize {
    BarItem::ALL
        .iter()
        .position(|i| *i == item)
        .unwrap_or_default()
}

impl BarLayout {
    /// The items of `section`, in order.
    pub fn section(&self, section: Section) -> Vec<BarItem> {
        let mut items: Vec<(u8, BarItem)> = BarItem::ALL
            .into_iter()
            .filter_map(|item| match self.places[index(item)] {
                Some((s, at)) if s == section => Some((at, item)),
                _ => None,
            })
            .collect();
        items.sort_unstable_by_key(|(at, _)| *at);
        items.into_iter().map(|(_, item)| item).collect()
    }

    pub fn section_of(&self, item: BarItem) -> Option<Section> {
        self.places[index(item)].map(|(section, _)| section)
    }

    /// Put `item` at the end of `section`, or take it off the bar.
    pub fn place(&mut self, item: BarItem, section: Option<Section>) {
        if self.section_of(item) == section {
            return;
        }
        self.places[index(item)] = section.map(|s| {
            let last = self.section(s).len();
            (s, u8::try_from(last).unwrap_or(u8::MAX))
        });
        self.renumber();
    }

    /// Swap `item` with the one before it in its section.
    pub fn raise(&mut self, item: BarItem) {
        let Some(section) = self.section_of(item) else {
            return;
        };
        let mut items = self.section(section);
        let Some(at) = items.iter().position(|i| *i == item).filter(|at| *at > 0) else {
            return;
        };
        items.swap(at, at - 1);
        self.set_order(section, &items);
    }

    fn set_order(&mut self, section: Section, items: &[BarItem]) {
        for (at, item) in items.iter().enumerate() {
            self.places[index(*item)] = Some((section, u8::try_from(at).unwrap_or(u8::MAX)));
        }
    }

    fn renumber(&mut self) {
        for section in Section::ALL {
            let items = self.section(section);
            self.set_order(section, &items);
        }
    }

    /// Three sections split by `|`, items by spaces. An unknown name is
    /// skipped; anything else malformed is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split('|').collect();
        let [left, centre, right] = parts.as_slice() else {
            return None;
        };
        let mut layout = Self {
            places: [None; BarItem::ALL.len()],
        };
        for (section, words) in [
            (Section::Left, left),
            (Section::Centre, centre),
            (Section::Right, right),
        ] {
            let mut at = 0_u8;
            for item in words.split_whitespace().filter_map(BarItem::from_name) {
                if layout.places[index(item)].is_none() {
                    layout.places[index(item)] = Some((section, at));
                    at = at.saturating_add(1);
                }
            }
        }
        Some(layout)
    }

    /// As [`Self::parse`] reads it.
    pub fn text(&self) -> String {
        Section::ALL
            .map(|section| {
                self.section(section)
                    .into_iter()
                    .map(BarItem::name)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .join(" | ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_comes_back() {
        let layout = BarLayout::default();
        assert_eq!(BarLayout::parse(&layout.text()), Some(layout));
        assert_eq!(
            layout.section(Section::Centre),
            [BarItem::Media, BarItem::Clock, BarItem::Weather]
        );
    }

    #[test]
    fn items_move_and_reorder() {
        let mut layout = BarLayout::default();
        layout.place(BarItem::Weather, Some(Section::Right));
        assert_eq!(
            layout.section(Section::Centre),
            [BarItem::Media, BarItem::Clock]
        );
        assert_eq!(
            layout.section(Section::Right).last(),
            Some(&BarItem::Weather)
        );
        layout.raise(BarItem::Weather);
        let right = layout.section(Section::Right);
        assert_eq!(right[right.len() - 2], BarItem::Weather);
        layout.place(BarItem::Title, None);
        assert_eq!(layout.section_of(BarItem::Title), None);
        assert_eq!(
            layout.section(Section::Left),
            [BarItem::Launcher, BarItem::Workspaces]
        );
    }

    #[test]
    fn nonsense_is_refused_and_unknown_names_skipped() {
        assert_eq!(BarLayout::parse("clock"), None);
        let layout = BarLayout::parse("clock sundial | | status clock").expect("parses");
        assert_eq!(layout.section(Section::Left), [BarItem::Clock]);
        assert_eq!(layout.section(Section::Right), [BarItem::Status]);
    }
}
