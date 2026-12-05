//! The keyboard shortcuts at a glance (`Super+/`), in place of niri's own
//! list: every bind niri will act on, from the user's files and Triton's,
//! grouped as Settings groups them. Laid out as dux-shell's cheatsheet is:
//! the search and the groups down the left, the shortcuts in two columns on
//! the right.

use crate::metric::cheatsheet as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, Key, NodeKey, Rgba, ViewContext, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapPart, KeyHint, KeycapStyle, ScrollAreaOptions, ScrollExtent,
    SearchField, SearchMode, TextInputState, Theme, button, keycap, panel, scroll_area,
    search_field,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::niri::binds::shipped_binds;
use crate::niri::shortcuts::{Category, key_labels};
use crate::settings::Page;
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::util::fuzzy;

#[derive(Debug, Clone, Default)]
pub struct State {
    pub query: TextInputState,
    /// The one group shown; `None` shows them all.
    pub category: Option<Category>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheatMsg {
    Key(KeyPress),
    Show(Option<Category>),
    /// Change them, in Settings.
    Edit,
}

pub fn search_key() -> NodeKey {
    NodeKey::named("cheatsheet-search")
}

/// What one line says: what it does, and each set of keys that does it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub name: String,
    pub combos: Vec<Vec<String>>,
}

/// Every shortcut, a line for each thing done, by group in Settings' order.
pub(crate) fn lines(state: &ShellState) -> Vec<(Category, Vec<Line>)> {
    let (entries, _) = state
        .niri_binds
        .listing(&shipped_binds(), &state.bind_changes);
    let mut groups: Vec<(Category, Vec<Line>)> =
        Category::ALL.iter().map(|&c| (c, Vec::new())).collect();
    for entry in entries {
        // Kept out of niri's list on purpose, so out of this one too.
        if entry.bind.title == Some(None) {
            continue;
        }
        let category = entry.bind.category();
        let Some((_, lines)) = groups.iter_mut().find(|(c, _)| *c == category) else {
            continue;
        };
        let name = entry.bind.name();
        let keys = key_labels(&entry.bind.key);
        match lines.iter_mut().find(|line| line.name == name) {
            Some(line) => line.combos.push(keys),
            None => lines.push(Line {
                name,
                combos: vec![keys],
            }),
        }
    }
    groups.retain(|(_, lines)| !lines.is_empty());
    for (_, lines) in &mut groups {
        for line in lines.iter_mut() {
            // The wheel's way to do what keys also do is left to Settings.
            let keyed = |combo: &Vec<String>| !combo.iter().any(|k| k.starts_with("Scroll "));
            if line.combos.iter().any(keyed) {
                line.combos.retain(keyed);
            }
        }
        *lines = runs(std::mem::take(lines));
    }
    groups
}

/// A line one key of a numbered run: its name and keys without the number.
fn numbered(line: &Line) -> Option<(&str, &[String], u32)> {
    let [keys] = line.combos.as_slice() else {
        return None;
    };
    let (last, rest) = keys.split_last()?;
    let n: u32 = last.parse().ok()?;
    let name = line.name.strip_suffix(last.as_str())?;
    Some((name, rest, n))
}

/// Runs of three or more lines alike but for a number, such as "Focus
/// workspace 1" to 9, as one line.
fn runs(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let mut end = at + 1;
        if let Some((name, keys, first)) = numbered(&lines[at]) {
            while let Some(next) = lines.get(end).and_then(numbered)
                && next.0 == name
                && next.1 == keys
                && next.2 == first + u32::try_from(end - at).unwrap_or(u32::MAX)
            {
                end += 1;
            }
            if end - at >= 3 {
                let last = first + u32::try_from(end - at - 1).unwrap_or(0);
                let span = format!("{first}–{last}");
                let mut combo = keys.to_vec();
                combo.push(span.clone());
                out.push(Line {
                    name: format!("{name}{span}"),
                    combos: vec![combo],
                });
                at = end;
                continue;
            }
            end = at + 1;
        }
        out.push(lines[at].clone());
        at = end;
    }
    out
}

fn matches(line: &Line, query: &str) -> bool {
    let keys: Vec<String> = line.combos.iter().map(|c| c.join(" ")).collect();
    query.is_empty() || fuzzy::score(query, &line.name, &keys.join(" ")).is_some()
}

/// The groups with what matches the query in each, and the one shown.
fn found(view: &State, state: &ShellState) -> Vec<(Category, Vec<Line>)> {
    let query = view.query.value.trim();
    let mut groups = lines(state);
    for (_, lines) in &mut groups {
        lines.retain(|line| matches(line, query));
    }
    groups
}

impl State {
    pub(crate) fn update(&mut self, msg: CheatMsg, state: &ShellState) -> Vec<Effect> {
        match msg {
            CheatMsg::Key(press) => self.key(&press, state),
            CheatMsg::Show(category) => self.category = category,
            CheatMsg::Edit => return vec![Effect::OpenSettings(Some(Page::Shortcuts))],
        }
        Vec::new()
    }

    fn key(&mut self, press: &KeyPress, state: &ShellState) {
        if press.key == Key::Tab {
            // All, then each group with something in it, and round again.
            let shown: Vec<Option<Category>> = std::iter::once(None)
                .chain(found(self, state).into_iter().map(|(c, _)| Some(c)))
                .collect();
            let at = shown.iter().position(|&c| c == self.category).unwrap_or(0);
            let by = if press.shift { shown.len() - 1 } else { 1 };
            self.category = shown[(at + by) % shown.len()];
            return;
        }
        self.query.apply_key(&press.to_event());
    }

    /// `Esc` clears the search before it closes.
    pub(crate) fn back(&mut self) -> Option<Vec<Effect>> {
        if self.query.value.is_empty() {
            return None;
        }
        self.query = TextInputState::default();
        Some(Vec::new())
    }
}

const fn category_icon(category: Category) -> Icon {
    match category {
        Category::Shell => Icon::Toolbar,
        Category::Commands => Icon::Terminal,
        Category::Windows => Icon::SelectWindow,
        Category::Workspaces => Icon::GridView,
        Category::Monitors => Icon::Monitor,
        Category::Screenshots => Icon::ScreenshotRegion,
        Category::Hardware => Icon::VolumeUp,
        Category::System => Icon::PowerSettingsNew,
    }
}

fn send(msg: CheatMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::Cheatsheet(msg.clone()))
}

/// A group to show, down the left, with how many lines it has.
fn tab(
    key: &str,
    glyph: Icon,
    label: &str,
    count: usize,
    selected: bool,
    theme: &Theme,
    msg: CheatMsg,
) -> Element<ShellMessage> {
    let s = &theme.scheme;
    let (ink, sub) = if selected {
        (s.on_secondary_container, s.on_secondary_container)
    } else {
        (s.on_surface, s.on_surface_variant)
    };
    let mut tab = row()
        .id(NodeKey::named(key))
        .h(m::TAB)
        .w_full()
        .flex_shrink(0.0)
        .px(m::TAB_PAD)
        .gap(m::GAP)
        .items_center()
        .rounded(m::TAB / 2.0)
        .smoothing(0.0)
        .hover_bg(theme.veil_hi())
        .child(icon(
            glyph,
            IconStyle::Outlined,
            SIZE.icon_s,
            Rgba::from_color(sub),
        ))
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(label.to_owned(), TypeStyle::LABEL_L, ink).truncate()),
        )
        .child(text(count.to_string(), TypeStyle::CAPTION, sub))
        .on_click(send(msg));
    if selected {
        tab = tab.bg(Rgba::from_color(s.secondary_container));
    }
    tab
}

fn sidebar(
    view: &State,
    groups: &[(Category, Vec<Line>)],
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let search = search_field(
        theme,
        ctx.interaction,
        ctx.text,
        &view.query,
        SearchField {
            key: search_key(),
            placeholder: "Search shortcuts".to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        },
    );
    let total = groups.iter().map(|(_, lines)| lines.len()).sum();
    let mut tabs = vec![tab(
        "cheatsheet-all",
        Icon::Keyboard,
        "All",
        total,
        view.category.is_none(),
        theme,
        CheatMsg::Show(None),
    )];
    for (category, lines) in groups.iter().filter(|(_, lines)| !lines.is_empty()) {
        tabs.push(tab(
            &format!("cheatsheet-{}", category.title()),
            category_icon(*category),
            category.title(),
            lines.len(),
            view.category == Some(*category),
            theme,
            CheatMsg::Show(Some(*category)),
        ));
    }
    let edit = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("cheatsheet-edit"),
            label: "Change shortcuts".to_owned(),
            lead_icon: Some(Icon::Settings),
            tone: ButtonTone::Veil,
            size: ButtonSize::S,
            on_click: Some(send(CheatMsg::Edit)),
            ..Button::default()
        },
    );
    col()
        .w(m::SIDEBAR)
        .h_full()
        .flex_shrink(0.0)
        .gap(m::GAP)
        .child(search)
        .child(col().w_full().flex_1().min_h(0.0).gap(2.0).children(tabs))
        .child(row().w_full().justify_center().child(edit))
}

/// What a line does on the left, its keys on the right, each way to press
/// it after the last.
fn line(entry: &Line, theme: &Theme) -> Element<ShellMessage> {
    let cap = |label: &String| keycap(label.clone(), KeycapStyle::Flat, theme);
    let between = |word: &str| {
        text(
            word.to_owned(),
            TypeStyle::CAPTION,
            theme.scheme.on_surface_variant,
        )
    };
    let mut combos: Vec<Element<ShellMessage>> = Vec::new();
    match shared_modifiers(&entry.combos) {
        // The same modifiers with one key or another: the modifiers once.
        Some((held, keys)) => {
            combos.extend(held.iter().map(cap));
            for (at, key) in keys.into_iter().enumerate() {
                if at > 0 {
                    combos.push(between("/"));
                }
                combos.push(cap(key));
            }
        }
        None => {
            for (at, combo) in entry.combos.iter().enumerate() {
                if at > 0 {
                    combos.push(between("or"));
                }
                combos.push(row().gap(m::CAP_GAP).children(combo.iter().map(cap)));
            }
        }
    }
    row()
        .w_full()
        .min_h(m::ROW)
        .px(m::ROW_PAD)
        .gap(m::GAP)
        .items_center()
        .child(
            row().flex_1().min_w(0.0).child(
                text(
                    entry.name.clone(),
                    TypeStyle::BODY_M,
                    theme.scheme.on_surface,
                )
                .truncate(),
            ),
        )
        .child(
            row()
                .gap(m::CAP_GAP)
                .items_center()
                .flex_shrink(0.0)
                .children(combos),
        )
}

/// The modifiers every one of `combos` holds, and the key each adds, when
/// there is more than one and they differ only in that key.
fn shared_modifiers(combos: &[Vec<String>]) -> Option<(&[String], Vec<&String>)> {
    let (first, rest) = combos.split_first()?;
    let (_, held) = first.split_last()?;
    if rest.is_empty()
        || rest
            .iter()
            .any(|c| c.len() != first.len() || !c.starts_with(held))
    {
        return None;
    }
    Some((held, combos.iter().filter_map(|c| c.last()).collect()))
}

/// A group's heading and its lines, in two columns read down each.
fn section(category: Category, lines: &[Line], theme: &Theme) -> Element<ShellMessage> {
    let primary = Rgba::from_color(theme.scheme.primary);
    let heading = row()
        .gap(m::GAP)
        .px(m::ROW_PAD)
        .items_center()
        .child(icon(
            category_icon(category),
            IconStyle::Outlined,
            SIZE.icon_s,
            primary,
        ))
        .child(text(
            category.title().to_owned(),
            TypeStyle::LABEL_L,
            primary,
        ));
    let half = lines.len().div_ceil(2);
    let column = |part: &[Line]| {
        col()
            .flex_1()
            .min_w(0.0)
            .children(part.iter().map(|l| line(l, theme)))
    };
    col()
        .id(NodeKey::named(&format!(
            "cheatsheet-section-{}",
            category.title()
        )))
        .w_full()
        .flex_shrink(0.0)
        .gap(m::GAP / 2.0)
        .child(heading)
        .child(
            row()
                .w_full()
                .gap(m::COLUMNS_GAP)
                .items_start()
                .child(column(&lines[..half]))
                .child(column(&lines[half..])),
        )
}

fn empty(theme: &Theme) -> Element<ShellMessage> {
    let sub = Rgba::from_color(theme.scheme.on_surface_variant);
    col()
        .flex_1()
        .w_full()
        .items_center()
        .justify_center()
        .gap(m::GAP)
        .child(icon(Icon::Search, IconStyle::Outlined, SIZE.icon_l, sub))
        .child(text(
            "No shortcuts match".to_owned(),
            TypeStyle::TITLE_M,
            theme.scheme.on_surface,
        ))
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let groups = found(view, state);
    let shown: Vec<Element<ShellMessage>> = groups
        .iter()
        .filter(|(c, lines)| !lines.is_empty() && view.category.is_none_or(|v| v == *c))
        .map(|(c, lines)| section(*c, lines, theme))
        .collect();
    let right = if shown.is_empty() {
        empty(theme)
    } else {
        scroll_area(
            NodeKey::named("cheatsheet-list"),
            ScrollExtent::Fill,
            ScrollAreaOptions {
                gap: m::SECTION_GAP,
                bleed: m::PAD,
                ..ScrollAreaOptions::default()
            },
            theme,
            ctx.interaction,
            ctx.anim,
            shown,
        )
    };
    let body = row()
        .w_full()
        .h_full()
        .p(Edges::all(m::PAD))
        .gap(m::PAD)
        .child(sidebar(view, &groups, state, ctx))
        .child(col().flex_1().min_w(0.0).h_full().child(right));
    let element = panel(Material::Thick, RADII.xl, theme)
        .id(NodeKey::named("cheatsheet"))
        .w(m::WIDTH)
        .h(m::HEIGHT)
        .clip()
        .child(body);
    Card {
        element,
        hints: vec![
            KeyHint::new(&[CapPart::Word("Tab")], "Next group"),
            KeyHint::new(&[CapPart::Word("Esc")], "Close"),
        ],
        placement: Placement::Center,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Cheatsheet(CheatMsg::Key(press.clone())))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(name: &str, keys: &[&str]) -> Line {
        Line {
            name: name.to_owned(),
            combos: vec![keys.iter().map(|&k| k.to_owned()).collect()],
        }
    }

    #[test]
    fn numbered_runs_become_one_line() {
        let mut lines: Vec<Line> = (1..=9)
            .map(|n| one(&format!("Focus workspace {n}"), &["Super", &n.to_string()]))
            .collect();
        lines.push(one("Close window", &["Super", "Q"]));
        lines.push(one("Focus monitor 1", &["Super", "Ctrl", "1"]));
        lines.push(one("Focus monitor 2", &["Super", "Ctrl", "2"]));
        let out = runs(lines);
        assert_eq!(out[0], one("Focus workspace 1–9", &["Super", "1–9"]));
        assert_eq!(out[1].name, "Close window");
        // Two are not a run.
        assert_eq!(out.len(), 4);
    }

    fn shipped() -> ShellState {
        let mut state = ShellState::fake_dev();
        state.niri_binds = crate::niri::shortcuts::Config::base();
        state
    }

    fn press(key: Key, shift: bool) -> CheatMsg {
        CheatMsg::Key(KeyPress {
            key,
            utf8: None,
            ctrl: false,
            shift,
        })
    }

    #[test]
    fn the_shipped_shortcuts_read_as_people_say_them() {
        let groups = lines(&shipped());
        let all: Vec<&Line> = groups.iter().flat_map(|(_, l)| l).collect();
        let named = |name: &str| all.iter().find(|l| l.name == name).copied();
        assert!(named("Keyboard Shortcuts").is_some());
        assert!(named("Focus workspace 1–9").is_some());
        // Nothing the user never sees, and no raw keysyms.
        assert!(
            all.iter()
                .flat_map(|l| l.combos.iter().flatten())
                .all(|k| !k.starts_with("XF86") && !k.starts_with("Wheel"))
        );
        assert!(all.iter().all(|l| !l.combos.is_empty()));
    }

    #[test]
    fn tab_walks_the_groups_and_round_again() {
        let state = shipped();
        let groups: Vec<Category> = lines(&state).into_iter().map(|(c, _)| c).collect();
        let mut view = State::default();
        view.update(press(Key::Tab, false), &state);
        assert_eq!(view.category, Some(groups[0]));
        view.update(press(Key::Tab, true), &state);
        assert_eq!(view.category, None);
        view.update(press(Key::Tab, true), &state);
        assert_eq!(view.category, groups.last().copied());
    }

    #[test]
    fn the_search_narrows_and_escape_clears_it_first() {
        let state = shipped();
        let mut view = State::default();
        for c in "lock".chars() {
            view.update(
                CheatMsg::Key(KeyPress {
                    key: Key::Char(c),
                    utf8: Some(c.to_string()),
                    ctrl: false,
                    shift: false,
                }),
                &state,
            );
        }
        let hits: Vec<String> = found(&view, &state)
            .into_iter()
            .flat_map(|(_, l)| l)
            .map(|l| l.name)
            .collect();
        assert!(hits.iter().any(|n| n == "Lock"), "{hits:?}");
        assert!(!hits.iter().any(|n| n == "Launcher"), "{hits:?}");
        assert!(view.back().is_some());
        assert!(view.query.value.is_empty());
        assert!(view.back().is_none());
    }

    #[test]
    fn change_shortcuts_opens_their_settings_page() {
        let effects = State::default().update(CheatMsg::Edit, &shipped());
        assert!(matches!(
            effects.as_slice(),
            [Effect::OpenSettings(Some(Page::Shortcuts))]
        ));
    }
}
