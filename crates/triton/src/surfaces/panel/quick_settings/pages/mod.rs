//! The Wi-Fi, Bluetooth, sound, power, Caffeinate and VPN sub-pages.

use crate::metric::quick_settings as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::motion::Motion;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, NodeKey, Rgba, SubtreeTransform, ViewContext, col, icon, row, text};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, ListFill, PasswordField, ScrollAreaOptions,
    ScrollExtent, SearchField, SearchMode, SegmentedItem, SegmentedStyle, SliderOptions,
    SliderSurface, button, empty_state, icon_button, list_group, list_row, list_row_text,
    password_field, scroll_area, search_field, segmented, slider, switch,
};
use triton_kit::{SectionStyle, section_header};
use triton_services::{
    AccessPoint, AudioCard, AudioDevice, BluetoothDevice, CardProfile, DeviceKind, LinkState,
};

use super::{Join, Page, QsMessage, State, identity_key, message, password_key};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// How far a sub-page slides in from the right.
const SLIDE: f32 = 24.0;

type Rows = Vec<Element<ShellMessage>>;

/// Where a page's controls are shown: the panel, or a Settings page.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Host {
    pub width: f32,
    /// Long lists scroll in place; otherwise whatever holds them does.
    pub scrolls: bool,
    pub fill: ListFill,
    pub slider: SliderSurface,
}

const PANEL: Host = Host {
    width: m::WIDTH - 2.0 * m::PAD,
    scrolls: true,
    fill: ListFill::Veil,
    slider: SliderSurface::OnGlass,
};

fn page(
    key: &'static str,
    title: &str,
    trailing: Rows,
    body: Element<ShellMessage>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let offset = ctx
        .anim
        .animate_from(NodeKey::named(key), SLIDE, 0.0, Motion::ENTER);
    let back = icon_action(
        "qs-back",
        Icon::ArrowBack,
        false,
        QsMessage::Show(Page::Main),
        theme,
        ctx,
    );
    let header = row()
        .gap(m::GAP)
        .items_center()
        .child(back)
        .child(row().flex_1().child(text(
            title.to_owned(),
            TypeStyle::TITLE_M,
            theme.scheme.on_surface,
        )))
        .children(trailing);
    col()
        .id(NodeKey::named(key))
        .gap(m::GAP)
        .transform(SubtreeTransform {
            translate_x: offset,
            ..SubtreeTransform::IDENTITY
        })
        .child(header)
        .child(body)
}

fn icon_action(
    key: &'static str,
    glyph: Icon,
    disabled: bool,
    action: QsMessage,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(key),
            icon: glyph,
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            disabled,
            on_click: Some(ClickHandler::new(message(action))),
        },
    )
}

fn placeholder(glyph: Icon, title: &str, subtitle: &str, theme: &Theme) -> Element<ShellMessage> {
    col()
        .py(m::GAP)
        .child(empty_state(Some(glyph), title, Some(subtitle), theme))
}

/// The name over a list, as whatever holds it names its groups.
fn section(title: &str, host: Host, theme: &Theme) -> Element<ShellMessage> {
    let style = if host.scrolls {
        SectionStyle::List
    } else {
        SectionStyle::Group
    };
    section_header(title, style, theme)
}

/// A grouped list that scrolls only once it outgrows the panel.
fn list(
    key: &'static str,
    rows: Rows,
    host: Host,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let group = list_group(host.fill, theme, rows);
    if !host.scrolls {
        return group;
    }
    scroll_area(
        NodeKey::named(key),
        ScrollExtent::AtMost(m::LIST_MAX),
        ScrollAreaOptions {
            bleed: m::PAD,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        [group.flex_shrink(0.0)],
    )
}

/// Leading glyph, two lines of text and an optional trailing glyph.
#[expect(
    clippy::too_many_arguments,
    reason = "one row's content, spelled out at each of the three call sites"
)]
fn entry(
    key: NodeKey,
    lead: Icon,
    title: &str,
    supporting: Option<&str>,
    trail: Option<Icon>,
    selected: bool,
    action: QsMessage,
    theme: &Theme,
    fill: ListFill,
) -> Element<ShellMessage> {
    let color = Rgba::from_color(if selected {
        theme.scheme.on_secondary_container
    } else {
        theme.scheme.on_surface_variant
    });
    let glyph = |g| icon(g, IconStyle::Outlined, SIZE.icon_m, color);
    let mut children = vec![
        glyph(lead),
        // Names are arbitrary: cut them rather than push the glyph out.
        row()
            .flex_1()
            .min_w(0.0)
            .child(list_row_text(title, supporting, selected, theme)),
    ];
    children.extend(trail.map(glyph));
    list_row(
        key,
        fill,
        selected,
        theme,
        Some(ClickHandler::new(message(action))),
        children,
    )
}

mod bluetooth;
mod power_vpn;
mod sound;
mod wifi;
pub(crate) use bluetooth::*;
pub(crate) use power_vpn::*;
pub(crate) use sound::*;
pub(crate) use wifi::*;
