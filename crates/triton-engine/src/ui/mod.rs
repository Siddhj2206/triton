//! Declarative UI node tree, Taffy layout solver, and automatic interaction/hit-testing.
//!
//! Shell authors build UI in 100% safe Rust using [`col`], [`row`], [`box_`],
//! [`text`], [`icon`], and widgets in [`crate::widgets`]. No manual `HitRect`
//! tables, no raw coordinates, no GL calls.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use taffy::Overflow;
use taffy::prelude::*;
use taffy::style_helpers::{auto, length, percent};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::shape::{CORNER_SMOOTHING, Point};

use crate::image::{ImageId, ImageStyle};
use crate::style::{Corners, DropShadow, Edges, FontSpec, Rect, Rgba, SubtreeTransform, Theme};

mod frame;
mod layout;
mod paint;

pub use frame::{BuiltFrame, HitEntry, NodeFlags, NodeInfo, NodeKind};
pub use layout::{LayoutTree, layout_and_paint, measure_tree};

/// Stable widget identity used for hover, press, drag, focus, and scroll state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeKey(pub u64);

impl NodeKey {
    pub fn named(s: &str) -> Self {
        let mut h = DefaultHasher::new();
        s.hash(&mut h);
        Self(h.finish())
    }

    pub fn from_pair(prefix: &str, index: usize) -> Self {
        let mut h = DefaultHasher::new();
        prefix.hash(&mut h);
        index.hash(&mut h);
        Self(h.finish())
    }
}

impl From<&str> for NodeKey {
    fn from(s: &str) -> Self {
        Self::named(s)
    }
}

impl From<&String> for NodeKey {
    fn from(s: &String) -> Self {
        Self::named(s)
    }
}

impl From<String> for NodeKey {
    fn from(s: String) -> Self {
        Self::named(&s)
    }
}

/// `("row", index)` keys an item of a list, same as [`NodeKey::from_pair`].
impl From<(&str, usize)> for NodeKey {
    fn from((prefix, index): (&str, usize)) -> Self {
        Self::from_pair(prefix, index)
    }
}

impl From<u64> for NodeKey {
    fn from(v: u64) -> Self {
        Self(v)
    }
}

/// Interactive event payload produced by pointer and keyboard interaction.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum InputEvent {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerLeave,
    PointerDown {
        x: f32,
        y: f32,
        button: u32,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: u32,
    },
    Scroll {
        x: f32,
        y: f32,
        delta_y: f32,
    },
    KeyDown {
        key: Key,
        utf8: Option<String>,
        ctrl: bool,
        shift: bool,
        alt: bool,
        caps_lock: bool,
    },
}

/// Normalized keyboard keys exposed to safe UI code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Key {
    Escape,
    Enter,
    Tab,
    BackSpace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Space,
    Char(char),
    Other,
}

/// Text alignment inside a text node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

/// Persistent per-surface interaction state owned by the engine runtime.
#[derive(Debug, Default)]
pub struct InteractionState {
    pub hovered: Option<NodeKey>,
    /// Keyed elements under the pointer from topmost downward, stopping at any
    /// `input_opaque` barrier. Lets containers (e.g. hover-pausing toasts or
    /// menus) detect pointer presence even over interactive children.
    pub hovered_keys: Vec<NodeKey>,
    pub pressed: Option<NodeKey>,
    pub dragging: Option<NodeKey>,
    /// Active scrollbar thumb drag target, if the user is dragging a scroll
    /// container's scrollbar directly.
    pub scrollbar_dragging: Option<NodeKey>,
    pub scrollbar_grab_offset: f32,
    pub focused: Option<NodeKey>,
    /// The topmost scroll container under the pointer, if any. Unlike
    /// [`Self::hovered`] this also tracks non-interactive children, so it is
    /// always set while the pointer is anywhere over a scroll viewport.
    pub scroll_hovered: Option<NodeKey>,
    pub scroll_offsets: HashMap<NodeKey, f32>,
    pub pointer_pos: Option<(f32, f32)>,
    /// Live keyboard Caps Lock latch state (synced from Wayland modifiers and
    /// [`InputEvent::KeyDown`]).
    pub caps_lock: bool,
}

impl InteractionState {
    pub fn is_hovered(&self, key: NodeKey) -> bool {
        self.hovered == Some(key)
    }

    /// Whether the pointer is anywhere within `key` (including over interactive
    /// descendants), respecting `input_opaque` barriers above it.
    pub fn is_hovered_within(&self, key: NodeKey) -> bool {
        self.hovered_keys.contains(&key)
    }

    /// Whether the pointer is anywhere over the scroll viewport of `key`,
    /// including over interactive children inside it.
    pub fn is_scroll_hovered(&self, key: NodeKey) -> bool {
        self.scroll_hovered == Some(key)
    }

    pub fn is_pressed(&self, key: NodeKey) -> bool {
        self.pressed == Some(key)
    }

    pub fn is_dragging(&self, key: NodeKey) -> bool {
        self.dragging == Some(key)
    }

    pub fn is_scrollbar_dragging(&self, key: NodeKey) -> bool {
        self.scrollbar_dragging == Some(key)
    }

    pub fn is_focused(&self, key: NodeKey) -> bool {
        self.focused == Some(key)
    }

    pub fn caps_lock(&self) -> bool {
        self.caps_lock
    }

    pub fn scroll_offset(&self, key: NodeKey) -> f32 {
        self.scroll_offsets.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset(&mut self, key: NodeKey, offset: f32) {
        self.scroll_offsets.insert(key, offset.max(0.0));
    }
}

/// A blur region reported by a `Glass` / `Thick` / `Mica` element during paint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlurRect {
    pub rect: Rect,
    pub radius: f32,
}

/// Scrollbar appearance for a `scroll_y()` container.
///
/// The default reproduces the engine's subtle always-on thumb; widgets restyle
/// it (width, color, track geometry) without touching renderer internals.
/// Set `width` to `0.0` to hide the scrollbar entirely.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollbarStyle {
    /// Thumb width in logical px; `0.0` hides the scrollbar.
    pub width: f32,
    /// Gap between the thumb and the container's right edge in logical px.
    pub margin: f32,
    /// Inset of the thumb track from the container's top and bottom edges.
    pub track_inset: f32,
    /// Smallest thumb length for very tall content in logical px.
    pub min_thumb: f32,
    /// Thumb fill color.
    pub color: Rgba,
}

impl Default for ScrollbarStyle {
    fn default() -> Self {
        Self {
            width: 3.5,
            margin: 2.0,
            track_inset: 6.0,
            min_thumb: 24.0,
            color: Rgba::new(1.0, 1.0, 1.0, 0.24),
        }
    }
}

pub type ClickHandler<M> = Box<dyn Fn() -> M>;
pub type DragHandler<M> = Box<dyn Fn(f32, f32, Rect) -> M>;
pub type KeyHandler<M> = Box<dyn Fn(&InputEvent) -> Option<M>>;

/// Click / drag / scroll / key callbacks attached to a declarative [`Element`].
pub struct Handlers<M> {
    pub on_click: Option<ClickHandler<M>>,
    pub on_drag: Option<DragHandler<M>>,
    pub on_key: Option<KeyHandler<M>>,
}

impl<M> Default for Handlers<M> {
    fn default() -> Self {
        Self {
            on_click: None,
            on_drag: None,
            on_key: None,
        }
    }
}

impl<M> std::fmt::Debug for Handlers<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handlers")
            .field("on_click", &self.on_click.is_some())
            .field("on_drag", &self.on_drag.is_some())
            .field("on_key", &self.on_key.is_some())
            .finish()
    }
}

/// Visual paint specification of a single element.
#[derive(Debug, Clone)]
pub struct VisualStyle {
    pub fill: Option<Rgba>,
    pub hover_fill: Option<Rgba>,
    pub press_fill: Option<Rgba>,
    pub border_color: Option<Rgba>,
    pub border_width: f32,
    pub top_highlight: Option<Rgba>,
    pub shadow: Option<DropShadow>,
    pub radii: Corners,
    pub smoothing: f32,
    pub blur: bool,
    pub clip: bool,
    pub transform: SubtreeTransform,
    /// Optional caret drawn inside a `TextInput` node `(x_offset_from_pad, height, color)`.
    pub caret: Option<(f32, f32, Rgba)>,
}

impl Default for VisualStyle {
    fn default() -> Self {
        Self {
            fill: None,
            hover_fill: None,
            press_fill: None,
            border_color: None,
            border_width: 0.0,
            top_highlight: None,
            shadow: None,
            radii: Corners::ZERO,
            smoothing: CORNER_SMOOTHING,
            blur: false,
            clip: false,
            transform: SubtreeTransform::IDENTITY,
            caret: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ElementContent {
    Container,
    Text {
        text: String,
        font: FontSpec,
        color: Rgba,
        align: TextAlign,
        wrap: bool,
    },
    Image {
        id: ImageId,
        style: ImageStyle,
    },
    /// Open or closed polyline stroked with round-capped SDF capsules.
    /// Points are in local logical coordinates relative to this element's top-left.
    Polyline {
        points: Vec<Point>,
        width: f32,
        color: Rgba,
    },
}

/// A declarative UI element producing layout, paint commands, blur regions, and
/// hit-test regions automatically.
#[must_use]
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat per-element flags are the builder API; a state machine would obscure them"
)]
pub struct Element<M> {
    pub key: Option<NodeKey>,
    pub layout: Style,
    pub visual: VisualStyle,
    pub content: ElementContent,
    pub children: Vec<Element<M>>,
    pub handlers: Handlers<M>,
    pub scrollable: bool,
    /// Scrollbar appearance when [`Self::scrollable`] (see [`ScrollbarStyle`]).
    pub scrollbar: ScrollbarStyle,
    pub focusable: bool,
    /// Opt this container into hover hit-testing (`InteractionState::is_hovered_within`)
    /// without giving it click/drag handlers (e.g. hover-pausing toast cards).
    pub hoverable: bool,
    /// Hit-testing treats this element as opaque: interactive elements painted
    /// beneath it cannot be reached through it (modal card over a scrim).
    /// Pair with [`Element::id`] so a press started here cannot release onto a
    /// lower interactive element.
    pub input_opaque: bool,
    /// Marks whether this element claims pointer input for Wayland input regions
    /// (defaults to true when it has a fill or interaction handler).
    pub captures_input: bool,
    /// Optional 9-lobe wave SDF `(phase_rad, amp_ratio)`.
    pub wave: Option<(f32, f32)>,
    /// Optional edge-fade widths (logical px) applied to this element's children.
    pub edge_fade: Option<Edges>,
    /// Optional [`LayerCache`] key: rasterize this subtree into an offscreen FBO
    /// once and composite it as a textured quad while its `content_hash` holds.
    pub layer_key: Option<NodeKey>,
}

/// Minimum compounded `SubtreeTransform` opacity required before emitting a
/// compositor blur region (`ext-background-effect`). Prevents fading surfaces
/// from smearing underlying surfaces with full-strength compositor blur while
/// nearly transparent.
const BLUR_OPACITY_THRESHOLD: f32 = 0.85;

impl<M> Element<M> {
    fn container(dir: FlexDirection) -> Self {
        Self {
            key: None,
            layout: Style {
                display: Display::Flex,
                position: Position::Relative,
                flex_direction: dir,
                ..Style::default()
            },
            visual: VisualStyle::default(),
            content: ElementContent::Container,
            children: Vec::new(),
            handlers: Handlers::default(),
            scrollable: false,
            scrollbar: ScrollbarStyle::default(),
            focusable: false,
            hoverable: false,
            input_opaque: false,
            captures_input: false,
            wave: None,
            edge_fade: None,
            layer_key: None,
        }
    }

    // ── identity & hierarchy ─────────────────────────────────────────────────

    pub fn id(mut self, key: impl Into<NodeKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn child(mut self, mut child: Element<M>) -> Self {
        if self.scrollable {
            child.layout.flex_shrink = 0.0;
        }
        self.children.push(child);
        self
    }

    pub fn child_opt(mut self, child: Option<Element<M>>) -> Self {
        if let Some(mut c) = child {
            if self.scrollable {
                c.layout.flex_shrink = 0.0;
            }
            self.children.push(c);
        }
        self
    }

    pub fn children<I: IntoIterator<Item = Element<M>>>(mut self, iter: I) -> Self {
        for mut c in iter {
            if self.scrollable {
                c.layout.flex_shrink = 0.0;
            }
            self.children.push(c);
        }
        self
    }

    // ── layout (taffy) ───────────────────────────────────────────────────────

    pub fn w(mut self, px: f32) -> Self {
        self.layout.size.width = length(px);
        self
    }

    pub fn h(mut self, px: f32) -> Self {
        self.layout.size.height = length(px);
        self
    }

    pub fn size(self, w: f32, h: f32) -> Self {
        self.w(w).h(h)
    }

    pub fn min_w(mut self, px: f32) -> Self {
        self.layout.min_size.width = length(px);
        self
    }

    pub fn min_h(mut self, px: f32) -> Self {
        self.layout.min_size.height = length(px);
        self
    }

    pub fn max_w(mut self, px: f32) -> Self {
        self.layout.max_size.width = length(px);
        self
    }

    pub fn max_h(mut self, px: f32) -> Self {
        self.layout.max_size.height = length(px);
        self
    }

    pub fn w_full(mut self) -> Self {
        self.layout.size.width = percent(1.0);
        self
    }

    pub fn h_full(mut self) -> Self {
        self.layout.size.height = percent(1.0);
        self
    }

    pub fn flex_1(mut self) -> Self {
        self.layout.flex_grow = 1.0;
        self.layout.flex_shrink = 1.0;
        self.layout.flex_basis = length(0.0);
        self
    }

    pub fn flex_grow(mut self, grow: f32) -> Self {
        self.layout.flex_grow = grow;
        self
    }

    pub fn flex_shrink(mut self, shrink: f32) -> Self {
        self.layout.flex_shrink = shrink;
        self
    }

    pub fn wrap(mut self) -> Self {
        self.layout.flex_wrap = FlexWrap::Wrap;
        self
    }

    pub fn gap(mut self, px: f32) -> Self {
        self.layout.gap = Size {
            width: length(px),
            height: length(px),
        };
        self
    }

    pub fn gap_xy(mut self, x: f32, y: f32) -> Self {
        self.layout.gap = Size {
            width: length(x),
            height: length(y),
        };
        self
    }

    pub fn p(mut self, edges: impl Into<Edges>) -> Self {
        let e = edges.into();
        self.layout.padding = taffy::Rect {
            top: length(e.top),
            right: length(e.right),
            bottom: length(e.bottom),
            left: length(e.left),
        };
        self
    }

    pub fn px(mut self, x: f32) -> Self {
        self.layout.padding.left = length(x);
        self.layout.padding.right = length(x);
        self
    }

    pub fn py(mut self, y: f32) -> Self {
        self.layout.padding.top = length(y);
        self.layout.padding.bottom = length(y);
        self
    }

    pub fn m(mut self, edges: impl Into<Edges>) -> Self {
        let e = edges.into();
        self.layout.margin = taffy::Rect {
            top: length(e.top),
            right: length(e.right),
            bottom: length(e.bottom),
            left: length(e.left),
        };
        self
    }

    pub fn items_center(mut self) -> Self {
        self.layout.align_items = AlignItems::CENTER;
        self
    }

    pub fn items_start(mut self) -> Self {
        self.layout.align_items = AlignItems::START;
        self
    }

    pub fn items_end(mut self) -> Self {
        self.layout.align_items = AlignItems::END;
        self
    }

    pub fn items_stretch(mut self) -> Self {
        self.layout.align_items = AlignItems::STRETCH;
        self
    }

    pub fn justify_center(mut self) -> Self {
        self.layout.justify_content = JustifyContent::CENTER;
        self
    }

    pub fn justify_between(mut self) -> Self {
        self.layout.justify_content = JustifyContent::SPACE_BETWEEN;
        self
    }

    pub fn justify_end(mut self) -> Self {
        self.layout.justify_content = JustifyContent::END;
        self
    }

    pub fn align_self_center(mut self) -> Self {
        self.layout.align_self = Some(AlignSelf::CENTER);
        self
    }

    pub fn absolute(mut self) -> Self {
        self.layout.position = Position::Absolute;
        self
    }

    pub fn inset_xy(mut self, left: f32, top: f32) -> Self {
        self.layout.inset = taffy::Rect {
            left: length(left),
            top: length(top),
            right: auto(),
            bottom: auto(),
        };
        self
    }

    pub fn inset_all(mut self, v: f32) -> Self {
        self.layout.inset = taffy::Rect {
            left: length(v),
            top: length(v),
            right: length(v),
            bottom: length(v),
        };
        self
    }

    // ── visual styling ───────────────────────────────────────────────────────

    pub fn bg(mut self, color: impl Into<Rgba>) -> Self {
        self.visual.fill = Some(color.into());
        self.captures_input = true;
        self
    }

    pub fn hover_bg(mut self, color: impl Into<Rgba>) -> Self {
        self.visual.hover_fill = Some(color.into());
        self
    }

    pub fn press_bg(mut self, color: impl Into<Rgba>) -> Self {
        self.visual.press_fill = Some(color.into());
        self
    }

    pub fn border(mut self, width: f32, color: impl Into<Rgba>) -> Self {
        self.visual.border_width = width;
        self.visual.border_color = Some(color.into());
        self
    }

    pub fn top_highlight(mut self, color: impl Into<Rgba>) -> Self {
        self.visual.top_highlight = Some(color.into());
        self
    }

    pub fn shadow(mut self, shadow: impl Into<DropShadow>) -> Self {
        self.visual.shadow = Some(shadow.into());
        self
    }

    pub fn rounded(mut self, corners: impl Into<Corners>) -> Self {
        self.visual.radii = corners.into();
        self
    }

    pub fn smoothing(mut self, smoothing: f32) -> Self {
        self.visual.smoothing = smoothing;
        self
    }

    /// Apply a Triton design material (`Solid`, `Mica`, `Glass`, `Thick`): sets
    /// fill tint, top highlight, subtle hairline border, and compositor blur flag.
    pub fn material(mut self, material: Material, theme: &Theme) -> Self {
        self.visual.fill = Some(theme.material_fill(material));
        self.visual.top_highlight = theme.material_highlight(material);
        if let Some(border) = theme.material_border(material) {
            self.visual.border_width = 1.0;
            self.visual.border_color = Some(border);
        }
        self.visual.blur = material.spec(theme.variant).is_some();
        self.captures_input = true;
        self
    }

    pub fn clip(mut self) -> Self {
        self.visual.clip = true;
        self
    }

    pub fn scroll_y(mut self) -> Self {
        self.visual.clip = true;
        self.scrollable = true;
        self.layout.overflow.y = Overflow::Scroll;
        // Direct children inside a vertical scroll container should keep their
        // intrinsic/specified height instead of shrinking to fit the viewport.
        for child in &mut self.children {
            child.layout.flex_shrink = 0.0;
        }
        self
    }

    /// Restyle the scrollbar thumb of a `scroll_y()` container.
    pub fn scrollbar_style(mut self, style: ScrollbarStyle) -> Self {
        self.scrollbar = style;
        self
    }

    pub fn transform(mut self, tf: SubtreeTransform) -> Self {
        self.visual.transform = tf;
        self
    }

    /// Cache this subtree in an offscreen `LayerCache` FBO keyed by `key`:
    /// while its inner `content_hash` stays identical the subtree is composited
    /// as a single textured quad instead of re-rasterizing every primitive.
    /// `key` must be stable across frames and unique per surface.
    pub fn layer(mut self, key: impl Into<NodeKey>) -> Self {
        self.layer_key = Some(key.into());
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.visual.transform.opacity = opacity;
        self
    }

    pub fn caret(mut self, x_offset: f32, height: f32, color: impl Into<Rgba>) -> Self {
        self.visual.caret = Some((x_offset, height, color.into()));
        self
    }

    pub fn wave(mut self) -> Self {
        self.wave = Some((0.0, 0.075));
        self
    }

    pub fn wave_animated(mut self, phase: f32, amp_ratio: f32) -> Self {
        self.wave = Some((phase, amp_ratio));
        self
    }

    pub fn edge_fade(mut self, widths: Edges) -> Self {
        self.edge_fade = Some(widths);
        self
    }

    // ── interaction ──────────────────────────────────────────────────────────

    pub fn on_click(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.handlers.on_click = Some(Box::new(f));
        self.captures_input = true;
        self
    }

    pub fn on_drag(mut self, f: impl Fn(f32, f32, Rect) -> M + 'static) -> Self {
        self.handlers.on_drag = Some(Box::new(f));
        self.captures_input = true;
        self
    }

    pub fn on_key(mut self, f: impl Fn(&InputEvent) -> Option<M> + 'static) -> Self {
        self.handlers.on_key = Some(Box::new(f));
        self.focusable = true;
        self.captures_input = true;
        self
    }

    pub fn focusable(mut self) -> Self {
        self.focusable = true;
        self.captures_input = true;
        self
    }

    /// Track pointer presence over this element (and its descendants) in
    /// [`InteractionState::is_hovered_within`] without adding click/drag handlers.
    pub fn hoverable(mut self) -> Self {
        self.hoverable = true;
        self.captures_input = true;
        self
    }

    /// Make this element opaque to hit-testing: pointer events cannot reach
    /// interactive elements painted beneath it (e.g. a modal card over a
    /// dismiss scrim). Give the element an [`Element::id`] so a press started
    /// here cannot release onto a lower interactive element.
    pub fn input_opaque(mut self) -> Self {
        self.input_opaque = true;
        self.captures_input = true;
        self
    }
}

// ── ergonomic constructors ───────────────────────────────────────────────────

/// Vertical flex container (`FlexDirection::Column`).
pub fn col<M>() -> Element<M> {
    Element::container(FlexDirection::Column)
}

/// Horizontal flex container (`FlexDirection::Row`).
pub fn row<M>() -> Element<M> {
    Element::container(FlexDirection::Row)
}

/// Generic flex container (defaults to centered row, ideal for shapes/badges/spacers).
pub fn box_<M>() -> Element<M> {
    Element::container(FlexDirection::Row)
}

/// Text leaf backed by `cosmic-text` shaping & measurement.
pub fn text<M>(
    content: impl Into<String>,
    font: impl Into<FontSpec>,
    color: impl Into<Rgba>,
) -> Element<M> {
    Element {
        key: None,
        layout: Style {
            flex_shrink: 1.0,
            ..Style::default()
        },
        visual: VisualStyle::default(),
        content: ElementContent::Text {
            text: content.into(),
            font: font.into(),
            color: color.into(),
            align: TextAlign::Start,
            wrap: false,
        },
        children: Vec::new(),
        handlers: Handlers::default(),
        scrollable: false,
        scrollbar: ScrollbarStyle::default(),
        focusable: false,
        hoverable: false,
        input_opaque: false,
        captures_input: false,
        wave: None,
        edge_fade: None,
        layer_key: None,
    }
}

/// Material Symbols icon leaf using Triton's embedded symbol fonts.
pub fn icon<M>(glyph: Icon, style: IconStyle, size: f32, color: impl Into<Rgba>) -> Element<M> {
    let font = FontSpec {
        family: style.family(),
        size,
        line_height: size,
        weight: 500,
        letter_spacing: 0.0,
        uppercase: false,
    };
    text(glyph.codepoint().to_string(), font, color)
        .w(size)
        .h(size)
        .flex_shrink(0.0)
}

/// Textured image leaf backed by the engine's [`ImageStore`] (wallpapers,
/// album art, avatars, live screencopy previews).
///
/// Supports the standard layout/visual builders: `.w()`, `.h()`, `.size()`,
/// `.rounded()`, `.smoothing()`, `.wave()`, `.wave_animated()`, `.opacity()`,
/// `.shadow()`, `.border()`, `.transform()`, `.edge_fade()`, `.on_click()`.
pub fn image<M>(id: ImageId, style: ImageStyle) -> Element<M> {
    Element {
        key: None,
        layout: Style::default(),
        visual: VisualStyle::default(),
        content: ElementContent::Image { id, style },
        children: Vec::new(),
        handlers: Handlers::default(),
        scrollable: false,
        scrollbar: ScrollbarStyle::default(),
        focusable: false,
        hoverable: false,
        input_opaque: false,
        captures_input: false,
        wave: None,
        edge_fade: None,
        layer_key: None,
    }
}

/// Round-capped SDF polyline leaf stroked at `width` logical px.
///
/// `points` are in local logical coordinates relative to this element's top-left
/// corner (matching the geometry returned by `triton_design::wave::wavy_line`
/// and `triton_design::wave::wavy_ring`). Give the element explicit dimensions
/// via `.size(w, h)` / `.w()` / `.h()`.
pub fn polyline<M>(points: Vec<Point>, width: f32, color: impl Into<Rgba>) -> Element<M> {
    Element {
        key: None,
        layout: Style::default(),
        visual: VisualStyle::default(),
        content: ElementContent::Polyline {
            points,
            width,
            color: color.into(),
        },
        children: Vec::new(),
        handlers: Handlers::default(),
        scrollable: false,
        scrollbar: ScrollbarStyle::default(),
        focusable: false,
        hoverable: false,
        input_opaque: false,
        captures_input: false,
        wave: None,
        edge_fade: None,
        layer_key: None,
    }
}

impl<M> Element<M> {
    pub fn text_align(mut self, align: TextAlign) -> Self {
        if let ElementContent::Text { align: a, .. } = &mut self.content {
            *a = align;
        }
        self
    }

    pub fn text_wrap(mut self) -> Self {
        if let ElementContent::Text { wrap, .. } = &mut self.content {
            *wrap = true;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::DrawList;
    use crate::image::ImageStore;
    use crate::text::TextEngine;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Clicked(&'static str),
        Dragged(i32),
    }

    #[test]
    fn automatic_hit_testing_and_scroll_clamping() {
        let mut text = TextEngine::new();
        let mut draw_list = DrawList::default();
        let mut interaction = InteractionState::default();

        let root: Element<Msg> = col()
            .id("root")
            .w(200.0)
            .h(120.0)
            .p(10.0)
            .gap(8.0)
            .child(
                box_()
                    .id("btn-a")
                    .w(180.0)
                    .h(40.0)
                    .bg(Rgba::WHITE)
                    .on_click(|| Msg::Clicked("a")),
            )
            .child(
                col()
                    .id("scroller")
                    .w(180.0)
                    .h(50.0)
                    .scroll_y()
                    .children((0..5).map(|i| {
                        box_()
                            .id(NodeKey::from_pair("row", i))
                            .w(180.0)
                            .h(30.0)
                            .bg(Rgba::BLACK)
                    })),
            );

        let frame = layout_and_paint(
            root,
            (Some(200.0), Some(120.0)),
            1.75,
            &interaction,
            &mut text,
            &ImageStore::new(),
            &mut draw_list,
        );

        // Hover + click btn-a at (50, 25)
        let (m0, dirty0) = frame.dispatch_event(
            &InputEvent::PointerMove { x: 50.0, y: 25.0 },
            &mut interaction,
        );
        assert!(m0.is_empty() && dirty0);
        assert_eq!(interaction.hovered, Some(NodeKey::named("btn-a")));

        let (_, _) = frame.dispatch_event(
            &InputEvent::PointerDown {
                x: 50.0,
                y: 25.0,
                button: 272,
            },
            &mut interaction,
        );
        let (m1, _) = frame.dispatch_event(
            &InputEvent::PointerUp {
                x: 50.0,
                y: 25.0,
                button: 272,
            },
            &mut interaction,
        );
        assert_eq!(m1, vec![Msg::Clicked("a")]);

        // Scroll inside scroller (starts around y=58..108)
        let (_, dirty_scroll) = frame.dispatch_event(
            &InputEvent::Scroll {
                x: 50.0,
                y: 80.0,
                delta_y: 40.0,
            },
            &mut interaction,
        );
        assert!(dirty_scroll);
        assert_eq!(interaction.scroll_offset(NodeKey::named("scroller")), 40.0);

        // Overscroll clamps to content_height - viewport_height (150 - 50 = 100)
        let (_, _) = frame.dispatch_event(
            &InputEvent::Scroll {
                x: 50.0,
                y: 80.0,
                delta_y: 500.0,
            },
            &mut interaction,
        );
        assert_eq!(interaction.scroll_offset(NodeKey::named("scroller")), 100.0);
    }

    #[test]
    fn drag_captures_pointer_outside_bounds() {
        let mut text = TextEngine::new();
        let mut draw_list = DrawList::default();
        let mut interaction = InteractionState::default();

        let root: Element<Msg> = box_()
            .id("slider")
            .w(100.0)
            .h(30.0)
            .bg(Rgba::WHITE)
            .on_drag(|x, _y, rect| {
                let pct = ((x - rect.x) / rect.w).clamp(0.0, 1.0);
                Msg::Dragged((pct * 100.0).round() as i32)
            });

        let frame = layout_and_paint(
            root,
            (Some(100.0), Some(30.0)),
            1.0,
            &interaction,
            &mut text,
            &ImageStore::new(),
            &mut draw_list,
        );

        let (m_down, _) = frame.dispatch_event(
            &InputEvent::PointerDown {
                x: 25.0,
                y: 15.0,
                button: 272,
            },
            &mut interaction,
        );
        assert_eq!(m_down, vec![Msg::Dragged(25)]);

        let (m_move, _) = frame.dispatch_event(
            &InputEvent::PointerMove { x: 80.0, y: 90.0 },
            &mut interaction,
        );
        assert_eq!(m_move, vec![Msg::Dragged(80)]);
    }
}
