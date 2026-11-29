//! The workspace preview: rest on a number in the Bar to see what is on it.
//! niri hands out no pictures of windows, so each one is its icon and title.

use std::time::Duration;

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::{bar, popover, preview as m};
use triton_design::shape::{RADII, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    DropShadow, Edges, Element, ImageStyle, NodeKey, Rgba, SubtreeTransform, SurfaceAnchor,
    SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec, ViewContext, box_, col, icon, image,
    row, text,
};
use triton_kit::{panel, shadow_gutter};
use triton_services::apps;

use crate::pictures::PictureKey;
use crate::presence;
use crate::shell::ShellMessage;
use crate::state::{BarMode, ShellState, SurfaceRole, WindowInfo, WorkspaceInfo};

/// How long the pointer rests on a number before its preview opens.
pub const PREVIEW_DWELL: Duration = Duration::from_millis(300);
/// How long the preview waits for the pointer to cross over to it.
pub const PREVIEW_LINGER: Duration = Duration::from_millis(200);

/// The preview, from the moment it opens until it has left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub output: String,
    pub workspace: u64,
    pub open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreviewMsg {
    /// The pointer came onto or left a workspace number.
    Pill(u64, bool),
    /// The pointer came onto or left the preview.
    Card(bool),
    /// A window was clicked.
    Focus(u64),
}

/// The windows on `workspace`, oldest first.
pub(crate) fn windows_on(state: &ShellState, workspace: u64) -> Vec<&WindowInfo> {
    let mut windows: Vec<_> = state
        .windows
        .iter()
        .filter(|w| w.workspace_id == Some(workspace))
        .collect();
    windows.sort_by_key(|w| w.id);
    windows
}

/// The icon of the application `window` belongs to.
pub(crate) fn icon_key(window: &WindowInfo, state: &ShellState) -> Option<PictureKey> {
    let app = apps::find_by_app_id(&state.apps, window.app_id.as_deref()?)?;
    app.icon.clone().map(PictureKey::Icon)
}

pub(crate) fn surface_spec(output: &str) -> SurfaceSpec {
    SurfaceSpec {
        namespace: SurfaceRole::Preview.namespace().to_owned(),
        layer: SurfaceLayer::Overlay,
        anchor: SurfaceAnchor::TOP | SurfaceAnchor::LEFT,
        margin: (0, 0, 0, 0),
        keyboard: SurfaceKeyboard::None,
        exclusive_zone: -1,
        sizing: SurfaceSize::FitContent {
            max_w: None,
            max_h: None,
        },
        shaped_input: true,
        output: Some(output.to_owned()),
        ..SurfaceSpec::default().lingering()
    }
}

fn card_width(count: usize) -> f32 {
    let shown = count.clamp(1, m::TILES as usize) as f32;
    let tiles = shown * m::TILE_WIDTH + (shown - 1.0) * m::GAP;
    (tiles + 2.0 * m::PAD).max(m::MIN_WIDTH)
}

/// Where the card starts: under the middle of its number, kept on screen.
fn card_left(state: &ShellState, preview: &Preview, width: f32) -> f32 {
    let mut strip: Vec<&WorkspaceInfo> = state
        .workspaces
        .iter()
        .filter(|w| w.output == preview.output)
        .collect();
    strip.sort_by_key(|w| w.idx);
    // The launcher button comes before the strip.
    let inset = if state.bar_mode == BarMode::Pinned {
        bar::DOCKED_START
    } else {
        bar::SIDE + bar::PAD
    };
    let mut start = inset + bar::ITEM + bar::GAP;
    for workspace in strip {
        let pill = if workspace.is_active {
            bar::WORKSPACE_ACTIVE
        } else {
            bar::WORKSPACE
        };
        if workspace.id == preview.workspace {
            return (start + (pill - width) * 0.5).max(bar::SIDE).round();
        }
        start += pill + bar::GAP;
    }
    bar::SIDE
}

pub(crate) fn view(
    preview: &Preview,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let windows = windows_on(state, preview.workspace);
    let Some(workspace) = state.workspaces.iter().find(|w| w.id == preview.workspace) else {
        return box_();
    };
    let theme = &state.theme;
    let width = card_width(windows.len());

    let name = workspace
        .name
        .clone()
        .unwrap_or_else(|| format!("Workspace {}", workspace.idx));
    let count = match windows.len() {
        1 => "1 window".to_owned(),
        n => format!("{n} windows"),
    };
    let heading = row()
        .gap(SPACE[2])
        .items_center()
        .p(Edges::new(0.0, SPACE[1], 0.0, SPACE[1]))
        .child(
            text(
                name,
                TypeStyle::TITLE_M,
                Rgba::from_color(theme.scheme.on_surface),
            )
            .truncate(),
        )
        .child(text(
            count,
            TypeStyle::BODY_S,
            Rgba::from_color(theme.scheme.on_surface_variant),
        ));

    let mut tiles = row().gap(m::GAP);
    for window in windows.iter().take(m::TILES as usize) {
        let active = workspace.active_window_id == Some(window.id);
        tiles = tiles.child(tile(window, active, state));
    }

    let progress = presence::surface(ctx, "preview", preview.open);
    let scale = popover::ENTER_SCALE;
    let moves = preview.open && !state.reduce_motion;
    let transform = SubtreeTransform {
        translate_y: if moves {
            (progress - 1.0) * popover::RISE
        } else {
            0.0
        },
        scale: if moves {
            scale + (1.0 - scale) * progress
        } else {
            1.0
        },
        opacity: progress.clamp(0.0, 1.0),
        ..SubtreeTransform::IDENTITY
    };

    let card = panel(Material::Glass, RADII.panel, theme)
        .id(NodeKey::named("preview"))
        .w(width)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .on_hover(|inside| ShellMessage::Preview(PreviewMsg::Card(inside)))
        .child(heading)
        .child(tiles);
    // The gutter makes room for the shadow; take it back off the placement.
    let gutter = card.visual.shadow.map_or(Edges::ZERO, DropShadow::gutter);
    let top = (popover::TOP - gutter.top).max(0.0);
    let left = (card_left(state, preview, width) - gutter.left).max(0.0);
    box_()
        .p(Edges::new(top, 0.0, 0.0, left))
        .child(shadow_gutter(card).transform(transform))
}

fn tile(window: &WindowInfo, active: bool, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let (fill, ink) = if active {
        (
            theme.scheme.secondary_container,
            theme.scheme.on_secondary_container,
        )
    } else {
        (theme.scheme.surface_container_high, theme.scheme.on_surface)
    };
    let (fill, ink) = (Rgba::from_color(fill), Rgba::from_color(ink));
    let picture = icon_key(window, state).and_then(|key| state.pictures.get(&key));
    let glyph = match picture {
        Some(id) => image(id, ImageStyle::default()).size(m::ICON, m::ICON),
        None => icon(Icon::WebAsset, IconStyle::Filled, m::ICON, ink),
    };
    let id = window.id;
    col()
        .id(NodeKey::named(&format!("preview-window-{id}")))
        .h(m::TILE_HEIGHT)
        .flex_1()
        .items_center()
        .justify_center()
        .gap(SPACE[2])
        .p(Edges::new(0.0, SPACE[2], 0.0, SPACE[2]))
        .rounded(m::TILE_RADIUS)
        .bg(fill)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(move || ShellMessage::Preview(PreviewMsg::Focus(id)))
        .child(glyph)
        .child(
            row()
                .w_full()
                .justify_center()
                .child(text(window.title.clone(), TypeStyle::BODY_S, ink).truncate()),
        )
}
