//! The Bar & Shell page.

use crate::prefs::REVEAL_DELAYS;
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, choice, group, send, toggle};
use crate::shell::ShellMessage;
use crate::state::{BarMode, ShellState};
use std::time::Duration;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, NodeKey, Rgba, ViewContext, box_, col, icon, row, text};
use triton_kit::{ButtonSize, ButtonTone, StateLayerExt};

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let choices = [
        (
            BarMode::Autohide,
            "Auto-hide",
            "Show when the pointer reaches the top edge",
        ),
        (BarMode::Pinned, "Pinned", "Always visible"),
        (BarMode::Hidden, "Hidden", "Show with Super+B"),
    ];
    let cards = row().gap(m::ROW_GAP).children(
        choices
            .into_iter()
            .map(|(mode, title, caption)| bar_choice(mode, title, caption, state)),
    );
    let mut page = vec![group(
        "Bar",
        [col().p(Edges::all(m::ROW_PAD)).child(cards)],
        state,
    )];
    if state.prefs.bar_mode == BarMode::Autohide {
        page.push(group("", [reveal_delay(state)], state));
    }
    page.push(bar_items(state, ctx));
    page.push(readings(state, ctx));
    page.push(qs_tiles(state, ctx));
    page
}

/// What the bar holds and where: each item in a corner, the centre or off,
/// and its place among its neighbours.
fn bar_items(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    use crate::surfaces::bar_layout::{BarItem, Section};
    let layout = &state.prefs.bar_layout;
    let placed = Section::ALL.into_iter().flat_map(|section| {
        layout
            .section(section)
            .into_iter()
            .enumerate()
            .map(move |(at, item)| (item, Some(section), at))
    });
    let off = BarItem::ALL
        .into_iter()
        .filter(|item| layout.section_of(*item).is_none())
        .map(|item| (item, None, 0));
    let rows: Vec<(BarItem, Option<Section>, usize)> = placed.chain(off).collect();
    let items = rows.into_iter().map(|(item, section, at)| {
        let mut places: Vec<(String, bool, SettingsMsg)> = Section::ALL
            .into_iter()
            .map(|s| {
                let to = SettingsMsg::BarPlace(item, Some(s));
                (s.title().to_owned(), section == Some(s), to)
            })
            .collect();
        places.push((
            "Off".to_owned(),
            section.is_none(),
            SettingsMsg::BarPlace(item, None),
        ));
        let [a, b, c, d]: [(String, bool, SettingsMsg); 4] = places
            .try_into()
            .unwrap_or_else(|_| unreachable!("four places"));
        let picker = choice(
            &format!("settings-bar-item-{}", item.name()),
            [a, b, c, d],
            state,
        );
        let raise = (section.is_some() && at > 0).then(|| {
            triton_kit::icon_button(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                triton_kit::IconButton {
                    key: NodeKey::named(&format!("settings-bar-raise-{}", item.name())),
                    icon: Icon::ExpandLess,
                    toggled: false,
                    tone: ButtonTone::Text,
                    size: ButtonSize::S,
                    disabled: false,
                    on_click: Some(ClickHandler::new(send(SettingsMsg::BarRaise(item)))),
                },
            )
        });
        let control = row()
            .gap(m::HEADING_GAP)
            .items_center()
            .child_opt(raise)
            .child(picker);
        Setting::new(item.title()).control(control).build(state)
    });
    group("Items", items, state)
}

/// Which tiles Quick Settings shows, in order, then the ones it does not.
fn qs_tiles(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    use crate::surfaces::panel::quick_settings::TileId;
    let tiles = &state.prefs.qs_tiles;
    let shown = tiles.shown();
    let hidden = TileId::ALL.into_iter().filter(|t| !tiles.is_shown(*t));
    let rows: Vec<(usize, TileId, bool)> = shown
        .iter()
        .copied()
        .enumerate()
        .map(|(at, t)| (at, t, true))
        .chain(hidden.map(|t| (0, t, false)))
        .collect();
    let items = rows.into_iter().map(|(at, tile, on)| {
        let raise = (on && at > 0).then(|| {
            triton_kit::icon_button(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                triton_kit::IconButton {
                    key: NodeKey::named(&format!("settings-qs-raise-{}", tile.name())),
                    icon: Icon::ExpandLess,
                    toggled: false,
                    tone: ButtonTone::Text,
                    size: ButtonSize::S,
                    disabled: false,
                    on_click: Some(ClickHandler::new(send(SettingsMsg::QsTileRaise(tile)))),
                },
            )
        });
        let flip = toggle(
            &format!("settings-qs-tile-{}", tile.name()),
            on,
            send(SettingsMsg::QsTile(tile, !on)),
            state,
            ctx,
        );
        let control = row()
            .gap(m::HEADING_GAP)
            .items_center()
            .child_opt(raise)
            .child(flip);
        Setting::new(tile.title()).control(control).build(state)
    });
    group("Quick Settings tiles", items, state)
}

/// Which of the machine's readings the bar shows, each its own pill.
fn readings(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let shown = state.prefs.bar_stats;
    type Flip = fn(&mut crate::state::BarStats) -> &mut bool;
    let rows: [(&'static str, &str, &str, bool, Flip); 6] = [
        (
            "settings-bar-stat-cpu",
            "Processor",
            "How busy it is",
            shown.cpu,
            |s| &mut s.cpu,
        ),
        (
            "settings-bar-stat-cpu-temp",
            "Processor temperature",
            "Beside how busy it is",
            shown.cpu_temp,
            |s| &mut s.cpu_temp,
        ),
        (
            "settings-bar-stat-memory",
            "Memory",
            "How much is in use",
            shown.memory,
            |s| &mut s.memory,
        ),
        (
            "settings-bar-stat-gpu",
            "Graphics",
            "How busy it is, and how warm",
            shown.gpu,
            |s| &mut s.gpu,
        ),
        (
            "settings-bar-stat-network",
            "Network",
            "Download and upload speed",
            shown.network,
            |s| &mut s.network,
        ),
        (
            "settings-bar-stat-disk",
            "Disk space",
            "How full the system drive is",
            shown.disk,
            |s| &mut s.disk,
        ),
    ];
    let items = rows.into_iter().map(|(key, title, caption, on, flip)| {
        let mut next = shown;
        *flip(&mut next) = !on;
        let control = toggle(key, on, send(SettingsMsg::BarStats(next)), state, ctx);
        Setting::new(title)
            .subtitle(caption)
            .control(control)
            .build(state)
    });
    group("System readings", items, state)
}

/// A choice that is easier to see than to name.
fn bar_choice(
    mode: BarMode,
    title: &str,
    caption: &str,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let selected = state.prefs.bar_mode == mode;
    let (fill, ink) = if selected {
        (scheme.secondary_container, scheme.on_secondary_container)
    } else {
        (scheme.surface_container_high, scheme.on_surface)
    };
    let (fill, ink) = (Rgba::from_color(fill), Rgba::from_color(ink));
    let primary = Rgba::from_color(scheme.primary);
    let mut screen = col()
        .h(m::OPTION_PREVIEW)
        .rounded(m::PREVIEW_RADIUS)
        .bg(Rgba::from_color(scheme.surface_container_lowest));
    screen = match mode {
        BarMode::Pinned => screen.child(box_().w_full().h(m::STRIP).bg(primary)),
        BarMode::Autohide => screen.p(Edges::all(m::HEADING_GAP)).items_center().child(
            box_()
                .w(m::ISLAND)
                .h(m::STRIP)
                .rounded(m::STRIP * 0.5)
                .bg(primary),
        ),
        BarMode::Hidden => screen,
    };
    let name = row()
        .gap(m::HEADING_GAP)
        .items_center()
        .child_opt(selected.then(|| icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_s, ink)))
        .child(text(title.to_owned(), TypeStyle::LABEL_L, ink));
    col()
        .id(NodeKey::named(&format!("settings-bar-{title}")))
        .flex_1()
        .min_w(0.0)
        .p(Edges::all(m::ROW_PAD))
        .gap(m::HEADING_GAP)
        .rounded(m::PREVIEW_RADIUS + m::ROW_PAD * 0.5)
        .bg(fill)
        .state_layers(fill, ink)
        .on_click(send(SettingsMsg::BarMode(mode)))
        .child(screen)
        .child(name)
        .child(
            text(
                caption.to_owned(),
                TypeStyle::BODY_S,
                scheme.on_surface_variant,
            )
            .text_wrap(),
        )
}

fn reveal_delay(state: &ShellState) -> Element<ShellMessage> {
    let held = u64::try_from(state.prefs.reveal_delay.as_millis()).unwrap_or(u64::MAX);
    let options = REVEAL_DELAYS.map(|ms| {
        let label = if ms == 0 {
            "None".to_owned()
        } else {
            format!("{ms} ms")
        };
        let msg = SettingsMsg::RevealDelay(Duration::from_millis(ms));
        (label, ms == held, msg)
    });
    Setting::new("Reveal delay")
        .subtitle("Delay before the bar appears")
        .below(choice("settings-delay", options, state))
        .build(state)
}
