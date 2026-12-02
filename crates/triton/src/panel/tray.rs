//! Background apps: their icons in a grid, or one app's menu in its place.
//!
//! The engine reports every pointer button as the same click, so a tile's menu
//! opens from the button on its corner, or with `Shift+Enter`.

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::tray as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, Key, NodeKey, Rgba, ViewContext, box_, col, icon, image, row, text,
};
use triton_kit::{
    ButtonSize, ButtonTone, IconButton, ScrollAreaOptions, icon_button, panel, scroll_area,
};
use triton_services::{Command, TrayEntry, TrayItem};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::pictures;
use crate::shell::ShellMessage;
use crate::state::ShellState;

#[derive(Debug, Clone, Default)]
pub struct State {
    /// The tile or menu line the keyboard is on, once it has been used.
    pub selected: Option<usize>,
    /// The app whose menu is showing.
    pub menu: Option<String>,
    /// Submenus stepped into, outermost first.
    pub path: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayMsg {
    Key(KeyPress),
    /// A tile was clicked.
    Activate(String),
    /// A tile was middle clicked.
    Secondary(String),
    OpenMenu(String),
    /// A menu line was chosen.
    Choose(i32),
    Back,
}

fn service(command: Command) -> Effect {
    Effect::Service(command)
}

/// The lines of the menu level being shown; `None` while it is still on its way.
fn lines<'a>(view: &State, state: &'a ShellState) -> Option<&'a [TrayEntry]> {
    let menu = state.system.tray_menu.as_ref()?;
    if view.menu.as_deref() != Some(menu.item.as_str()) {
        return None;
    }
    let mut level = menu.entries.as_slice();
    for id in &view.path {
        level = level.iter().find(|e| e.id == *id)?.children.as_slice();
    }
    Some(level)
}

fn choosable(entry: &TrayEntry) -> bool {
    entry.enabled && !entry.separator
}

/// The place after `at` in `count`, skipping what `takes` refuses.
fn step(at: usize, count: usize, down: bool, takes: impl Fn(usize) -> bool) -> usize {
    let by = if down { 1 } else { count.saturating_sub(1) };
    let mut next = at;
    for _ in 0..count {
        next = (next + by) % count;
        if takes(next) {
            return next;
        }
    }
    at
}

fn item<'a>(state: &'a ShellState, id: &str) -> Option<&'a TrayItem> {
    state.system.tray.iter().find(|i| i.id == id)
}

impl State {
    pub(crate) fn update(&mut self, message: TrayMsg, state: &ShellState) -> Vec<Effect> {
        match message {
            TrayMsg::Key(press) => self.key(&press, state),
            TrayMsg::Activate(id) => {
                let Some(app) = item(state, &id) else {
                    return Vec::new();
                };
                if app.menu_only && app.has_menu {
                    return self.open(id);
                }
                vec![service(Command::TrayActivate(id)), Effect::Close]
            }
            TrayMsg::Secondary(id) => {
                if item(state, &id).is_none() {
                    return Vec::new();
                }
                vec![service(Command::TraySecondary(id)), Effect::Close]
            }
            TrayMsg::OpenMenu(id) => {
                if item(state, &id).is_some_and(|app| app.has_menu) {
                    self.open(id)
                } else {
                    Vec::new()
                }
            }
            TrayMsg::Choose(entry) => self.choose(entry, state),
            TrayMsg::Back => self.back(),
        }
    }

    fn open(&mut self, id: String) -> Vec<Effect> {
        self.menu = Some(id.clone());
        self.path.clear();
        self.selected = None;
        vec![service(Command::TrayOpenMenu(id))]
    }

    fn choose(&mut self, id: i32, state: &ShellState) -> Vec<Effect> {
        let Some(app) = self.menu.clone() else {
            return Vec::new();
        };
        let Some(entry) =
            lines(self, state).and_then(|l| l.iter().find(|e| e.id == id && choosable(e)))
        else {
            return Vec::new();
        };
        if entry.submenu {
            self.path.push(id);
            self.selected = None;
            return vec![service(Command::TrayOpenSubmenu(app, id))];
        }
        vec![service(Command::TrayClick(app, id)), Effect::Close]
    }

    /// Up one level, or out of the popover from the grid.
    fn back(&mut self) -> Vec<Effect> {
        self.selected = None;
        if self.path.pop().is_some() {
            Vec::new()
        } else if self.menu.take().is_some() {
            vec![service(Command::TrayCloseMenu)]
        } else {
            vec![Effect::Close]
        }
    }

    /// `Esc`: out of a submenu, then the menu.
    pub(crate) fn back_one(&mut self) -> Option<Vec<Effect>> {
        self.menu.as_ref()?;
        Some(self.back())
    }

    /// The popover is closing.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        match self.menu {
            Some(_) => vec![service(Command::TrayCloseMenu)],
            None => Vec::new(),
        }
    }

    /// The apps changed; drop a menu whose app has gone.
    pub(crate) fn apps_changed(&mut self, state: &ShellState) -> Vec<Effect> {
        if state.system.tray.is_empty() {
            return vec![Effect::Close];
        }
        let last = state.system.tray.len() - 1;
        self.selected = self.selected.map(|at| at.min(last));
        match &self.menu {
            Some(id) if item(state, id).is_none() => {
                self.menu = None;
                self.path.clear();
                vec![service(Command::TrayCloseMenu)]
            }
            _ => Vec::new(),
        }
    }

    fn key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Effect> {
        if self.menu.is_some() {
            return self.menu_key(press, state);
        }
        self.grid_key(press, state)
    }

    fn menu_key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Effect> {
        let Some(level) = lines(self, state) else {
            return Vec::new();
        };
        let count = level.len();
        let takes = |i: usize| level.get(i).is_some_and(choosable);
        let at = self.selected.filter(|&i| takes(i));
        // The first press of an arrow lands on the first or last line.
        let first = level.iter().position(choosable);
        let last = level.iter().rposition(choosable);
        match press.key {
            Key::Down => self.selected = at.map(|i| step(i, count, true, takes)).or(first),
            Key::Up => self.selected = at.map(|i| step(i, count, false, takes)).or(last),
            Key::Left | Key::BackSpace => return self.back(),
            Key::Enter | Key::Space | Key::Right => {
                let chosen = at.or(first).and_then(|i| level.get(i));
                if let Some(entry) = chosen.filter(|e| e.submenu || press.key != Key::Right) {
                    return self.choose(entry.id, state);
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn grid_key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Effect> {
        let apps = &state.system.tray;
        let count = apps.len();
        if count == 0 {
            return Vec::new();
        }
        let columns = m::COLUMNS as usize;
        let Some(at) = self.selected.map(|i| i.min(count - 1)) else {
            // Nothing is marked yet; the first press marks the first app.
            match press.key {
                Key::Left | Key::Right | Key::Up | Key::Down | Key::Enter | Key::Space => {
                    self.selected = Some(0);
                }
                _ => {}
            }
            return Vec::new();
        };
        match press.key {
            Key::Right => self.selected = Some(step(at, count, true, |_| true)),
            Key::Left => self.selected = Some(step(at, count, false, |_| true)),
            Key::Down if at + columns < count => self.selected = Some(at + columns),
            Key::Up if at >= columns => self.selected = Some(at - columns),
            Key::Enter if press.shift => {
                return self.update(TrayMsg::OpenMenu(apps[at].id.clone()), state);
            }
            Key::Enter | Key::Space => {
                return self.update(TrayMsg::Activate(apps[at].id.clone()), state);
            }
            _ => {}
        }
        Vec::new()
    }
}

fn send(message: TrayMsg) -> ShellMessage {
    ShellMessage::Tray(message)
}

fn tile(app: &TrayItem, selected: bool, width: f32, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let key = NodeKey::named(&format!("tray-tile-{}", app.id));
    let (fill, ink) = if app.attention {
        (
            Rgba::from_color(s.secondary_container),
            Rgba::from_color(s.on_secondary_container),
        )
    } else {
        (theme.veil(), Rgba::from_color(s.on_surface))
    };
    let picture = pictures::tray_key(app).and_then(|k| state.pictures.get(&k));
    let face = match picture {
        Some(id) => image(id, ImageStyle::default()).size(m::ICON, m::ICON),
        None => icon(Icon::Apps, IconStyle::Outlined, m::ICON, ink),
    };
    let [id, menu_of, other] = [(); 3].map(|()| app.id.clone());
    let mut face_box = box_()
        .id(key)
        .size(m::TILE, m::TILE)
        .items_center()
        .justify_center()
        .rounded(m::RADIUS)
        .bg(fill)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(move || send(TrayMsg::Activate(id.clone())))
        .on_secondary_click(move || send(TrayMsg::OpenMenu(menu_of.clone())))
        .on_middle_click(move || send(TrayMsg::Secondary(other.clone())))
        .child(face);
    if selected {
        face_box = face_box.border(2.0, Rgba::from_color(s.primary));
    }
    col()
        .w(width)
        .items_center()
        .gap(m::LABEL_GAP)
        .child(face_box)
        .child(
            row().w(width).justify_center().child(
                text(
                    app.title.clone(),
                    TypeStyle::BODY_S,
                    Rgba::from_color(s.on_surface),
                )
                .truncate(),
            ),
        )
}

/// How wide one app's cell is.
fn cell_width() -> f32 {
    ((m::WIDTH - 2.0 * m::PAD - (m::COLUMNS - 1.0) * m::GAP) / m::COLUMNS).floor()
}

/// The card is only as wide as its apps; a menu needs room for its lines.
fn card_width(view: &State, state: &ShellState) -> f32 {
    if view.menu.is_some() {
        return m::WIDTH;
    }
    let across = state.system.tray.len().clamp(1, m::COLUMNS as usize) as f32;
    2.0 * m::PAD + across * cell_width() + (across - 1.0) * m::GAP
}

fn grid(view: &State, state: &ShellState) -> Element<ShellMessage> {
    let columns = m::COLUMNS as usize;
    let width = cell_width();
    let mut rows = col().gap(m::GAP + m::LABEL_GAP);
    for (line, apps) in state.system.tray.chunks(columns).enumerate() {
        let mut cells = row().gap(m::GAP).items_start();
        for (at, app) in apps.iter().enumerate() {
            let selected = view.selected == Some(line * columns + at);
            cells = cells.child(tile(app, selected, width, state));
        }
        rows = rows.child(cells);
    }
    rows
}

fn menu_line(entry: &TrayEntry, selected: bool, state: &ShellState) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    if entry.separator {
        return box_().w_full().px(m::ROW_PAD).py(m::LABEL_GAP).child(
            box_()
                .w_full()
                .h(1.0)
                .bg(Rgba::from_color(s.outline_variant)),
        );
    }
    let ink = if entry.enabled {
        Rgba::from_color(s.on_surface)
    } else {
        Rgba::from_color(s.on_surface).with_alpha(STATE_LAYER.disabled_content)
    };
    let fill = if selected {
        state.theme.veil()
    } else {
        Rgba::TRANSPARENT
    };
    let mark = if entry.submenu {
        Some(Icon::ChevronRight)
    } else if entry.checked == Some(true) {
        Some(Icon::Check)
    } else {
        None
    };
    let mut line = row()
        .id(NodeKey::named(&format!("tray-line-{}", entry.id)))
        .w_full()
        .h(m::ROW)
        .px(m::ROW_PAD)
        .gap(m::GAP)
        .items_center()
        .rounded(m::ROW_RADIUS)
        .bg(fill)
        .child(
            row()
                .flex_grow(1.0)
                .min_w(0.0)
                .child(text(entry.label.clone(), TypeStyle::BODY_S, ink).truncate()),
        )
        .child_opt(mark.map(|glyph| {
            icon(
                glyph,
                IconStyle::Outlined,
                SIZE.icon_s,
                Rgba::from_color(s.on_surface_variant),
            )
        }));
    if entry.enabled {
        let id = entry.id;
        line = line
            .hover_bg(state.theme.veil())
            .press_bg(state.theme.veil_hi())
            .on_click(move || send(TrayMsg::Choose(id)));
    }
    line
}

fn menu(view: &State, state: &ShellState) -> Element<ShellMessage> {
    let level = lines(view, state).unwrap_or_default();
    col().w_full().children(
        level.iter().enumerate().map(|(i, entry)| {
            menu_line(entry, view.selected == Some(i) && choosable(entry), state)
        }),
    )
}

/// Whose menu this is, and the way back to the apps.
fn heading(app: &str, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let title = item(state, app).map_or_else(String::new, |app| app.title.clone());
    let back = icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named("tray-back"),
            icon: Icon::ArrowBack,
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(Box::new(|| send(TrayMsg::Back))),
        },
    );
    row()
        .w_full()
        .gap(m::LABEL_GAP)
        .items_center()
        .child(back)
        .child(
            row().flex_grow(1.0).min_w(0.0).child(
                text(
                    title,
                    TypeStyle::LABEL_L,
                    Rgba::from_color(theme.scheme.on_surface_variant),
                )
                .truncate(),
            ),
        )
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let head = view.menu.as_deref().map(|app| heading(app, state, ctx));
    let body = if view.menu.is_some() {
        menu(view, state)
    } else {
        grid(view, state)
    };
    let width = card_width(view, state);
    let element = panel(Material::Glass, RADII.panel, &state.theme)
        .id(NodeKey::named("tray-panel"))
        .w(width)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child_opt(head)
        .child(scroll_area(
            NodeKey::named("tray-body"),
            m::LIST_MAX,
            ScrollAreaOptions {
                bleed: m::PAD,
                shrink: true,
                ..ScrollAreaOptions::default()
            },
            &state.theme,
            ctx.interaction,
            ctx.anim,
            // A scrolled child keeps its height.
            [body.flex_shrink(0.0)],
        ));
    // Under its button, if that is how it was opened.
    let placement = match &state.tray_button {
        Some((output, center)) if Some(output.as_str()) == state.target_output_name() => {
            Placement::Under {
                center: *center,
                width,
            }
        }
        _ => Placement::TopRight,
    };
    Card {
        element,
        hints: Vec::new(),
        placement,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| Some(send(TrayMsg::Key(press.clone())))),
    }
}
