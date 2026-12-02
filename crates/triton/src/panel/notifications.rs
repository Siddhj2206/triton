//! The notification center: everything not yet dealt with, grouped by app.

use std::collections::HashSet;

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric;
use triton_design::metric::notification_center as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{Edges, Element, Key, NodeKey, Rgba, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, IconButton, ScrollAreaOptions, button, chip,
    icon_button, panel, scroll_area,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::notifications::card::{self, NotifyMsg, Place, send};
use crate::notifications::{Entry, Inbox};
use crate::shell::ShellMessage;
use crate::state::ShellState;

#[derive(Debug, Clone, Default)]
pub struct State {
    folded: HashSet<String>,
    opened: HashSet<String>,
    /// The notification the keyboard is on.
    pub selected: Option<u32>,
    /// The times Do Not Disturb can be on for are shown.
    pub dnd_menu: bool,
    /// The application whose choices are shown.
    pub menu: Option<String>,
}

/// The cards of a group that are listed.
fn shown<'a>(view: &State, app: &str, items: &[&'a Entry]) -> Vec<&'a Entry> {
    let limit = if view.folded.contains(app) {
        1
    } else if view.opened.contains(app) {
        items.len()
    } else {
        m::PREVIEW as usize
    };
    items.iter().take(limit).copied().collect()
}

/// Every listed card, top to bottom, with its group.
fn listed(view: &State, inbox: &Inbox) -> Vec<(u32, String)> {
    inbox
        .groups()
        .iter()
        .flat_map(|(app, items)| {
            shown(view, app, items)
                .into_iter()
                .map(|e| (e.note.id, (*app).to_owned()))
        })
        .collect()
}

fn toggle(set: &mut HashSet<String>, app: String) {
    if !set.remove(&app) {
        set.insert(app);
    }
}

impl State {
    pub(crate) fn fold(&mut self, app: String) {
        toggle(&mut self.folded, app);
    }

    pub(crate) fn show_all(&mut self, app: String) {
        self.opened.insert(app);
    }

    pub(crate) fn app_menu(&mut self, app: String) {
        self.menu = if self.menu.as_ref() == Some(&app) {
            None
        } else {
            Some(app)
        };
    }

    /// `Esc`: put a menu away.
    pub(crate) fn back(&mut self) -> Option<Vec<Effect>> {
        let had = std::mem::take(&mut self.dnd_menu) | self.menu.take().is_some();
        had.then(Vec::new)
    }

    /// Arrows move, Enter opens, Delete dismisses, Left and Right fold, `c`
    /// clears the group, `m` shows what can be done about its application.
    pub(crate) fn key(&mut self, press: &KeyPress, inbox: &Inbox) -> Vec<Effect> {
        let cards = listed(self, inbox);
        let at = cards.iter().position(|(id, _)| Some(*id) == self.selected);
        let current = at.map(|i| cards[i].clone());
        let move_to = |index: usize| cards.get(index).map(|(id, _)| *id);
        match (press.key, current) {
            (Key::Down, _) => {
                let next = at.map_or(0, |i| (i + 1).min(cards.len().saturating_sub(1)));
                self.selected = move_to(next);
            }
            (Key::Up, _) => self.selected = move_to(at.map_or(0, |i| i.saturating_sub(1))),
            (Key::Enter, Some((id, _))) => return vec![Effect::Notify(NotifyMsg::Activate(id))],
            (Key::Delete, Some((id, _))) => {
                // The selection stays where it was in the list.
                self.selected =
                    at.and_then(|i| move_to(i + 1).or_else(|| i.checked_sub(1).and_then(move_to)));
                return vec![Effect::Notify(NotifyMsg::Dismiss(id))];
            }
            (Key::Left, Some((_, app))) => {
                self.folded.insert(app);
            }
            (Key::Right, Some((_, app))) => {
                self.folded.remove(&app);
            }
            (Key::Char('c'), Some((_, app))) => {
                return vec![Effect::Notify(NotifyMsg::Clear(app))];
            }
            (Key::Char('m'), Some((_, app))) if app != "System" => self.app_menu(app),
            _ => {}
        }
        Vec::new()
    }
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let height = (ctx.logical_size.1 as f32 - metric::popover::TOP - metric::bar::SIDE).max(0.0);
    let width = m::WIDTH;
    let inner = width - 2.0 * m::PAD;
    let dnd = state.inbox.dnd;
    let header = row()
        .h(SIZE.control_m)
        .flex_shrink(0.0)
        .items_center()
        .child(row().flex_1().child(text(
            "Notifications",
            TypeStyle::HEADLINE_M,
            theme.scheme.on_surface,
        )))
        .child(button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("notes-dnd"),
                label: state
                    .dnd_until
                    .and_then(|end| crate::panel::until_label(end, state.twelve_hour))
                    .unwrap_or_else(|| "DND".to_owned()),
                lead_icon: Some(Icon::Bedtime),
                tone: if dnd {
                    ButtonTone::Filled
                } else {
                    ButtonTone::Veil
                },
                size: ButtonSize::M,
                disabled: false,
                on_click: Some(send(NotifyMsg::ToggleDnd)),
            },
        ))
        .child(icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named("notes-dnd-menu"),
                icon: if view.dnd_menu {
                    Icon::ExpandLess
                } else {
                    Icon::ExpandMore
                },
                toggled: view.dnd_menu,
                tone: ButtonTone::Veil,
                size: ButtonSize::M,
                disabled: false,
                on_click: Some(send(NotifyMsg::DndMenu)),
            },
        ));
    // How long it stays on.
    let menu = view.dnd_menu.then(|| {
        let chips = card::DndFor::ALL.map(|choice| {
            chip(
                theme,
                Chip {
                    key: NodeKey::named(&format!("notes-dnd-{}", choice.label())),
                    label: choice.label(),
                    kind: ChipKind::Filter,
                    selected: false,
                    on_click: Some(send(NotifyMsg::DndFor(choice))),
                    ..Chip::default()
                },
            )
        });
        let [a, b, c, d, e] = chips;
        col()
            .gap(m::GAP / 2.0)
            .child(row().gap(m::GAP / 2.0).child(a).child(b).child(c))
            .child(row().gap(m::GAP / 2.0).child(d).child(e))
    });
    let menu_height = if menu.is_some() {
        2.0 * metric::chip::HEIGHT + m::GAP / 2.0 + m::GAP
    } else {
        0.0
    };
    let list_height = (height - 2.0 * m::PAD - SIZE.control_m - m::GAP - menu_height).max(0.0);
    let groups = state.inbox.groups();
    let body = if groups.is_empty() {
        col()
            .h(list_height)
            .items_center()
            .justify_center()
            .child(text(
                "Nothing new",
                TypeStyle::BODY_M,
                theme.scheme.on_surface_variant,
            ))
    } else {
        let rendered: Vec<Element<ShellMessage>> = groups
            .iter()
            .map(|(app, items)| group(view, app, items, inner, state, ctx))
            .collect();
        scroll_area(
            NodeKey::named("notes-scroll"),
            list_height,
            ScrollAreaOptions {
                bleed: m::PAD,
                ..ScrollAreaOptions::default()
            },
            theme,
            ctx.interaction,
            ctx.anim,
            [col().gap(m::GAP).children(rendered)],
        )
    };
    let element = panel(Material::Glass, RADII.lg, theme)
        .w(width)
        .h(height)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .child(header)
        .child_opt(menu)
        .child(body);
    Card {
        element,
        hints: Vec::new(),
        placement: Placement::TopRight,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Notify(NotifyMsg::Key(press.clone())))
        }),
    }
}

/// The application's name over its cards.
fn group_header(
    app: &str,
    count: usize,
    folded: bool,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let disc = box_()
        .size(m::DISC, m::DISC)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .pill(m::DISC)
        .bg(theme.veil())
        .child(icon(
            Icon::Notifications,
            IconStyle::Outlined,
            SIZE.icon_m,
            Rgba::from_color(theme.scheme.on_surface),
        ));
    let mut header = row()
        .h(SIZE.control_m)
        .gap(m::GAP)
        .items_center()
        .child(disc)
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .gap(metric::toast::GAP_STACK)
                .items_center()
                .child(text(app.to_owned(), TypeStyle::LABEL_L, theme.scheme.on_surface).truncate())
                .child(text(count.to_string(), TypeStyle::BODY_S, quiet)),
        );
    if count > 1 {
        header = header.child(icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(&format!("notes-fold-{app}")),
                icon: if folded {
                    Icon::ExpandMore
                } else {
                    Icon::ExpandLess
                },
                toggled: false,
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                disabled: false,
                on_click: Some(send(NotifyMsg::Fold(app.to_owned()))),
            },
        ));
    }
    // The shell's own notes are not an application's to switch off.
    if app != "System" {
        header = header.child(icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(&format!("notes-menu-{app}")),
                icon: Icon::MoreHoriz,
                toggled: false,
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                disabled: false,
                on_click: Some(send(NotifyMsg::AppMenu(app.to_owned()))),
            },
        ));
    }
    header.child(text_button(
        &format!("notes-clear-{app}"),
        "Clear".to_owned(),
        NotifyMsg::Clear(app.to_owned()),
        state,
        ctx,
    ))
}

/// What can be done about an application's notifications, under its name.
fn app_menu(app: &str, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let held =
        state
            .notice_apps
            .get(app)
            .cloned()
            .unwrap_or_else(|| crate::notice_apps::NoticeApp {
                name: app.to_owned(),
                enabled: true,
                banners: true,
                history: true,
                urgency: None,
            });
    let option = |what: &str, label: String, change: fn(&mut crate::notice_apps::NoticeApp)| {
        let mut next = held.clone();
        change(&mut next);
        chip(
            theme,
            Chip {
                key: NodeKey::named(&format!("notes-menu-{what}-{app}")),
                label,
                kind: ChipKind::Filter,
                selected: false,
                on_click: Some(send(NotifyMsg::AppChoice(next))),
                ..Chip::default()
            },
        )
    };
    let banners = if held.banners {
        "Hide banners"
    } else {
        "Show banners"
    };
    let history = if held.history {
        "Don't keep"
    } else {
        "Keep in the list"
    };
    row()
        .gap(m::GAP / 2.0)
        .child(option("off", "Turn off".to_owned(), |a| a.enabled = false))
        .child(option("banners", banners.to_owned(), |a| {
            a.banners = !a.banners;
        }))
        .child(option("history", history.to_owned(), |a| {
            a.history = !a.history;
        }))
}

fn text_button(
    key: &str,
    label: String,
    message: NotifyMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(key),
            label,
            lead_icon: None,
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(send(message)),
        },
    )
}

/// Folded, a group shows its newest with the edge of the next under it.
fn group(
    view: &State,
    app: &str,
    items: &[&Entry],
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let folded = view.folded.contains(app) && items.len() > 1;
    let visible = shown(view, app, items);
    let rest = items.len() - visible.len();
    let mut column = col()
        .flex_shrink(0.0)
        .gap(metric::toast::GAP_STACK)
        .child(group_header(app, items.len(), folded, state, ctx))
        .child_opt((view.menu.as_deref() == Some(app)).then(|| app_menu(app, state)));
    for entry in visible {
        let place = Place {
            width,
            row: true,
            selected: view.selected == Some(entry.note.id),
        };
        column = column.child(card::card(entry, place, state, ctx));
    }
    if folded {
        let peek = box_()
            .w(width - 2.0 * m::PEEK_INSET)
            .h(m::PEEK)
            .rounded(triton_engine::Corners::each(
                0.0,
                0.0,
                metric::toast::ROW_RADIUS,
                metric::toast::ROW_RADIUS,
            ))
            .bg(state.theme.veil())
            .opacity(0.7);
        // Pulled up against the card it peeks out from under.
        column = column.child(
            row()
                .justify_center()
                .m(Edges::new(-metric::toast::GAP_STACK, 0.0, 0.0, 0.0))
                .child(peek),
        );
    } else if rest > 0 {
        column = column.child(row().child(text_button(
            &format!("notes-more-{app}"),
            format!("Show {rest} more"),
            NotifyMsg::ShowAll(app.to_owned()),
            state,
            ctx,
        )));
    }
    column
}
