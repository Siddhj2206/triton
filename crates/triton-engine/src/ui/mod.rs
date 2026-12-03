//! Declarative UI node tree, Taffy layout solver, and automatic interaction/hit-testing.
//!
//! Shell authors build UI in 100% safe Rust using [`col`], [`row`], [`box_`],
//! [`text`], [`icon`], and widgets in `triton-kit`. No manual `HitRect`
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
use crate::vector::{FillRule, Gradient, LineCap, LineJoin, Paint, Path, Stroke};

mod frame;
mod layout;
mod paint;

pub use frame::{BuiltFrame, HitEntry, NodeFlags, NodeInfo, NodeKind, ScrollUpdate};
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

    /// A key for one part of this node, such as an animated value it owns.
    pub fn child(self, part: impl Hash) -> Self {
        let mut h = DefaultHasher::new();
        self.0.hash(&mut h);
        part.hash(&mut h);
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
    /// Vertical wheel or touchpad scroll (positive = content moves up).
    Scroll {
        x: f32,
        y: f32,
        delta_y: f32,
    },
    /// Horizontal wheel or touchpad scroll (positive = content moves left).
    ScrollX {
        x: f32,
        y: f32,
        delta_x: f32,
    },
    /// A key was pressed or repeats. `modifiers` is what is held with it,
    /// Super and Caps Lock included.
    KeyDown {
        key: Key,
        utf8: Option<String>,
        modifiers: Modifiers,
    },
    /// A key was let go. Delivered like [`Self::KeyDown`]: to the focused
    /// handler, then [`Element::on_surface_key`], then any `on_key`.
    /// Modifier keys arrive as [`Key::Alt`], [`Key::Ctrl`], [`Key::Shift`]
    /// and [`Key::Super`]; `modifiers` is the state *after* the release.
    KeyUp {
        key: Key,
        modifiers: Modifiers,
    },
}

/// Keyboard modifiers held at a moment (see [`InteractionState::modifiers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The Super / Logo / Windows key.
    pub logo: bool,
    pub caps_lock: bool,
}

/// A key pressed with its modifiers, named as keyboard shortcuts are written
/// (see [`crate::AppCommand::RecordShortcut`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    /// The xkb name of the key's unshifted symbol: `a`, `1`, `comma`,
    /// `Return`, `F5`, `XF86AudioMute`.
    pub key: String,
    pub modifiers: Modifiers,
}

/// Which pointer button a click came from (see [`Element::on_secondary_click`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    /// `BTN_LEFT` (272).
    Primary,
    /// `BTN_RIGHT` (273).
    Secondary,
    /// `BTN_MIDDLE` (274).
    Middle,
    /// Any other evdev button code.
    Other(u32),
}

impl PointerButton {
    /// Linux evdev code of `BTN_LEFT`.
    pub const BTN_LEFT: u32 = 272;
    /// Linux evdev code of `BTN_RIGHT`.
    pub const BTN_RIGHT: u32 = 273;
    /// Linux evdev code of `BTN_MIDDLE`.
    pub const BTN_MIDDLE: u32 = 274;

    /// Classify an evdev button code.
    pub fn from_code(code: u32) -> Self {
        match code {
            Self::BTN_LEFT => Self::Primary,
            Self::BTN_RIGHT => Self::Secondary,
            Self::BTN_MIDDLE => Self::Middle,
            other => Self::Other(other),
        }
    }

    /// The evdev code of this button.
    pub fn code(self) -> u32 {
        match self {
            Self::Primary => Self::BTN_LEFT,
            Self::Secondary => Self::BTN_RIGHT,
            Self::Middle => Self::BTN_MIDDLE,
            Self::Other(c) => c,
        }
    }
}

/// Phase of a drag reported to [`Element::on_drag_gesture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragPhase {
    /// The press that began the drag (`pos == origin`).
    Start,
    /// The pointer moved while held.
    Move,
    /// The button was released (`pos` is where it was let go).
    End,
}

/// One step of a drag gesture (see [`Element::on_drag_gesture`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragEvent {
    pub phase: DragPhase,
    /// Where the press began, in logical surface px.
    pub origin: (f32, f32),
    /// Current pointer position, in logical surface px.
    pub pos: (f32, f32),
    /// The dragged element's placed rect.
    pub rect: Rect,
}

impl DragEvent {
    /// `pos - origin`.
    pub fn delta(&self) -> (f32, f32) {
        (self.pos.0 - self.origin.0, self.pos.1 - self.origin.1)
    }
}

/// A wheel or touchpad step delivered to [`Element::on_scroll`], in logical px.
/// Positive `dy` scrolls content up (wheel down); positive `dx` scrolls left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollDelta {
    pub dx: f32,
    pub dy: f32,
}

/// Normalized keyboard keys exposed to safe UI code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    PageUp,
    PageDown,
    Space,
    /// Either Shift key.
    Shift,
    /// Either Control key.
    Ctrl,
    /// Either Alt key (`AltGr`, `ISO_Level3_Shift`, is not mapped here).
    Alt,
    /// Either Super / Logo key.
    Super,
    Char(char),
    Other,
}

/// How a single-line [`text`] leaf narrower than its content shows the overflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextOverflow {
    /// Draw the whole run; it may spill past the element (the default).
    #[default]
    Visible,
    /// Cut the run and end it with `…`.
    Ellipsis,
    /// Clip to the element and fade the trailing edge out over the given
    /// logical px.
    Fade(u16),
}

/// Text alignment inside a text node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

/// Where a scroll container puts an element it brings into view (see
/// [`InteractionState::request_scroll_into_view_aligned`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollAlign {
    /// Move by the least amount that shows the element, padding included;
    /// no motion when it is already visible.
    #[default]
    Nearest,
    /// Put the element's centre at the viewport's centre, as far as the
    /// content allows.
    Center,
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
    /// Horizontal offsets of `scroll_x()` containers.
    pub scroll_offsets_x: HashMap<NodeKey, f32>,
    pub pointer_pos: Option<(f32, f32)>,
    /// Live keyboard Caps Lock latch state (synced from Wayland modifiers and
    /// [`InputEvent::KeyDown`]).
    pub caps_lock: bool,
    /// Modifiers held right now, kept live from the seat (including the state
    /// when the surface took the keyboard).
    pub modifiers: Modifiers,
    /// Button of the press in progress, if any.
    pub pressed_button: Option<PointerButton>,
    /// Where the drag in progress began (see [`DragEvent::origin`]).
    pub drag_origin: Option<(f32, f32)>,
    /// Elements to bring into view on the next paint (see
    /// [`InteractionState::request_scroll_into_view`]). Cleared once resolved.
    pub scroll_into_view: Vec<(NodeKey, ScrollAlign)>,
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

    pub fn scroll_offset_x(&self, key: NodeKey) -> f32 {
        self.scroll_offsets_x.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset_x(&mut self, key: NodeKey, offset: f32) {
        self.scroll_offsets_x.insert(key, offset.max(0.0));
    }

    /// Ask the next paint to scroll every scroll container enclosing the
    /// element keyed `key` just far enough that it is fully visible (nearest
    /// edge; no motion when it already is). Requests for keys not in the next
    /// frame are dropped.
    pub fn request_scroll_into_view(&mut self, key: NodeKey) {
        self.request_scroll_into_view_aligned(key, ScrollAlign::Nearest);
    }

    /// Like [`Self::request_scroll_into_view`], with a choice of where the
    /// element lands. [`ScrollAlign::Center`] moves even when the element is
    /// already visible. A later request for the same key replaces its alignment.
    pub fn request_scroll_into_view_aligned(&mut self, key: NodeKey, align: ScrollAlign) {
        if let Some(entry) = self.scroll_into_view.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = align;
        } else {
            self.scroll_into_view.push((key, align));
        }
    }

    /// Modifiers held right now.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }
}

/// A blur region reported by a `Glass` / `Thick` / `Mica` element during paint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlurRect {
    pub rect: Rect,
    /// Corner radii: `tl, tr, br, bl`.
    pub radii: [f32; 4],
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
            color: Rgba::new(1.0, 1.0, 1.0, triton_design::metric::scrollbar::THUMB_ALPHA),
        }
    }
}

pub type ClickHandler<M> = Box<dyn Fn() -> M>;
pub type DragHandler<M> = Box<dyn Fn(f32, f32, Rect) -> M>;
pub type DragGestureHandler<M> = Box<dyn Fn(DragEvent) -> Option<M>>;
pub type KeyHandler<M> = Box<dyn Fn(&InputEvent) -> Option<M>>;
pub type HoverHandler<M> = Box<dyn Fn(bool) -> M>;
pub type ScrollHandler<M> = Box<dyn Fn(ScrollDelta) -> Option<M>>;

/// Click / drag / scroll / key callbacks attached to a declarative [`Element`].
pub struct Handlers<M> {
    /// Primary (left) button click.
    pub on_click: Option<ClickHandler<M>>,
    /// Secondary (right) button click.
    pub on_secondary_click: Option<ClickHandler<M>>,
    /// Middle button click.
    pub on_middle_click: Option<ClickHandler<M>>,
    pub on_drag: Option<DragHandler<M>>,
    pub on_drag_gesture: Option<DragGestureHandler<M>>,
    pub on_key: Option<KeyHandler<M>>,
    /// Keys nothing focused handled (see [`Element::on_surface_key`]).
    pub on_surface_key: Option<KeyHandler<M>>,
    pub on_hover: Option<HoverHandler<M>>,
    pub on_scroll: Option<ScrollHandler<M>>,
}

impl<M> Default for Handlers<M> {
    fn default() -> Self {
        Self {
            on_click: None,
            on_secondary_click: None,
            on_middle_click: None,
            on_drag: None,
            on_drag_gesture: None,
            on_key: None,
            on_surface_key: None,
            on_hover: None,
            on_scroll: None,
        }
    }
}

impl<M> Handlers<M> {
    /// Whether a press of `button` on this element does anything.
    pub fn handles_button(&self, button: PointerButton) -> bool {
        match button {
            PointerButton::Primary => {
                self.on_click.is_some() || self.on_drag.is_some() || self.on_drag_gesture.is_some()
            }
            PointerButton::Secondary => self.on_secondary_click.is_some(),
            PointerButton::Middle => self.on_middle_click.is_some(),
            PointerButton::Other(_) => false,
        }
    }

    fn is_pointer_interactive(&self) -> bool {
        self.on_click.is_some()
            || self.on_secondary_click.is_some()
            || self.on_middle_click.is_some()
            || self.on_drag.is_some()
            || self.on_drag_gesture.is_some()
    }
}

impl<M> std::fmt::Debug for Handlers<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handlers")
            .field("on_click", &self.on_click.is_some())
            .field("on_secondary_click", &self.on_secondary_click.is_some())
            .field("on_middle_click", &self.on_middle_click.is_some())
            .field("on_drag", &self.on_drag.is_some())
            .field("on_drag_gesture", &self.on_drag_gesture.is_some())
            .field("on_key", &self.on_key.is_some())
            .field("on_surface_key", &self.on_surface_key.is_some())
            .field("on_hover", &self.on_hover.is_some())
            .field("on_scroll", &self.on_scroll.is_some())
            .finish()
    }
}

/// Visual paint specification of a single element.
#[derive(Debug, Clone)]
pub struct VisualStyle {
    pub fill: Option<Rgba>,
    /// Gradient background (takes precedence over `fill` unless a hover /
    /// press fill is active).
    pub fill_gradient: Option<Gradient>,
    pub hover_fill: Option<Rgba>,
    pub press_fill: Option<Rgba>,
    /// How large the element and its subtree are while pressed.
    pub press_scale: Option<f32>,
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
            fill_gradient: None,
            hover_fill: None,
            press_fill: None,
            press_scale: None,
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
        overflow: TextOverflow,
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
    /// Vector path with optional fill and stroke (see [`path`]).
    Path(Box<PathContent>),
}

/// Paint description of a [`path`] element.
#[derive(Debug, Clone, PartialEq)]
pub struct PathContent {
    pub path: Path,
    pub fill: Option<Paint>,
    pub fill_rule: FillRule,
    pub stroke: Option<(Stroke, Paint)>,
    /// Visible fraction `(start, end)` of the path length.
    pub trim: (f32, f32),
    /// Path coordinate space scaled (aspect-preserving, centered) into the
    /// element box; `None` draws path units 1:1 as logical px.
    pub view_box: Option<(f32, f32)>,
    /// A path taken out of the fill, with a gap this wide around it, in path
    /// units (see [`Element::cut`]).
    pub cut: Option<(Path, f32)>,
}

/// A declarative UI element producing layout, paint commands, blur regions, and
/// hit-test regions automatically.
#[must_use]
#[derive(Debug)]
pub struct Element<M> {
    pub key: Option<NodeKey>,
    pub layout: Style,
    pub visual: VisualStyle,
    pub content: ElementContent,
    pub children: Vec<Element<M>>,
    pub handlers: Handlers<M>,
    /// Vertical scroll container (`scroll_y()`).
    pub scrollable: bool,
    /// Horizontal scroll container (`scroll_x()`).
    pub scrollable_x: bool,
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
    /// The whole subtree ignores the pointer: it reports no input region and
    /// no hit targets, so clicks fall through to whatever is below (OSDs,
    /// panels on their way out).
    pub input_transparent: bool,
    /// Marks whether this element claims pointer input for Wayland input regions
    /// (defaults to true when it has a fill or interaction handler).
    pub captures_input: bool,
    /// Optional 9-lobe wave SDF `(phase_rad, amp_ratio)`.
    pub wave: Option<(f32, f32)>,
    /// Optional edge-fade widths (logical px) applied to this element's children.
    pub edge_fade: Option<Edges>,
    /// Optional `LayerCache` key: rasterize this subtree into an offscreen FBO
    /// once and composite it as a textured quad while its `content_hash` holds.
    pub layer_key: Option<NodeKey>,
}

/// Minimum compounded `SubtreeTransform` opacity required before emitting a
/// compositor blur region (`ext-background-effect`). Prevents fading surfaces
/// from smearing underlying surfaces with full-strength compositor blur while
/// nearly transparent.
const BLUR_OPACITY_THRESHOLD: f32 = 0.85;

impl<M> Element<M> {
    /// A bare element with `content` and `layout` and every flag off.
    fn with_content(content: ElementContent, layout: Style) -> Self {
        Self {
            key: None,
            layout,
            visual: VisualStyle::default(),
            content,
            children: Vec::new(),
            handlers: Handlers::default(),
            scrollable: false,
            scrollable_x: false,
            scrollbar: ScrollbarStyle::default(),
            focusable: false,
            hoverable: false,
            input_opaque: false,
            input_transparent: false,
            captures_input: false,
            wave: None,
            edge_fade: None,
            layer_key: None,
        }
    }

    fn container(dir: FlexDirection) -> Self {
        Self::with_content(
            ElementContent::Container,
            Style {
                display: Display::Flex,
                position: Position::Relative,
                flex_direction: dir,
                ..Style::default()
            },
        )
    }

    fn adopt_child(&self, child: &mut Element<M>) {
        if self.scrollable || self.scrollable_x {
            child.layout.flex_shrink = 0.0;
        }
    }

    // ── identity & hierarchy ─────────────────────────────────────────────────

    pub fn id(mut self, key: impl Into<NodeKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn child(mut self, mut child: Element<M>) -> Self {
        self.adopt_child(&mut child);
        self.children.push(child);
        self
    }

    pub fn child_opt(mut self, child: Option<Element<M>>) -> Self {
        if let Some(mut c) = child {
            self.adopt_child(&mut c);
            self.children.push(c);
        }
        self
    }

    pub fn children<I: IntoIterator<Item = Element<M>>>(mut self, iter: I) -> Self {
        for mut c in iter {
            self.adopt_child(&mut c);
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

    /// Gradient background, clipped to the element's rounded shape.
    pub fn bg_gradient(mut self, gradient: Gradient) -> Self {
        self.visual.fill_gradient = Some(gradient);
        self.captures_input = true;
        self
    }

    /// Fill with a color or [`Gradient`]. On a [`path`] this fills the path;
    /// on any other element it is [`Self::bg`] / [`Self::bg_gradient`].
    pub fn fill(mut self, paint: impl Into<Paint>) -> Self {
        let paint = paint.into();
        if let ElementContent::Path(p) = &mut self.content {
            p.fill = Some(paint);
            return self;
        }
        match paint {
            Paint::Solid(c) => self.bg(c),
            Paint::Gradient(g) => self.bg_gradient(g),
        }
    }

    /// Stroke with `width` (path units) and a color or [`Gradient`]. On a
    /// [`path`] this strokes the outline; on other elements a solid paint is
    /// [`Self::border`] (gradient borders are not supported and ignored).
    pub fn stroke(mut self, width: f32, paint: impl Into<Paint>) -> Self {
        let paint = paint.into();
        if let ElementContent::Path(p) = &mut self.content {
            let mut stroke = p
                .stroke
                .take()
                .map_or_else(|| Stroke::new(width), |(s, _)| s);
            stroke.width = width;
            p.stroke = Some((stroke, paint));
            return self;
        }
        match paint {
            Paint::Solid(c) => self.border(width, c),
            Paint::Gradient(_) => self,
        }
    }

    /// Path stroke end caps (no-op on non-path elements).
    pub fn stroke_cap(mut self, cap: LineCap) -> Self {
        if let Some((s, _)) = self.path_stroke_mut() {
            s.cap = cap;
        }
        self
    }

    /// Path stroke joins (no-op on non-path elements).
    pub fn stroke_join(mut self, join: LineJoin) -> Self {
        if let Some((s, _)) = self.path_stroke_mut() {
            s.join = join;
        }
        self
    }

    /// Dash the path stroke: alternating dash / gap lengths in path units,
    /// shifted by `offset` (animate `offset` for marching ants).
    pub fn dash(mut self, pattern: &[f32], offset: f32) -> Self {
        if let Some((s, _)) = self.path_stroke_mut() {
            s.dash = pattern.to_vec();
            s.dash_offset = offset;
        }
        self
    }

    /// Show only the part of the path between fractions `start` and `end` of
    /// its length (`trim(0.0, t)` animates a draw-on).
    pub fn trim(mut self, start: f32, end: f32) -> Self {
        if let ElementContent::Path(p) = &mut self.content {
            p.trim = (start.clamp(0.0, 1.0), end.clamp(0.0, 1.0));
        }
        self
    }

    /// Treat the path's coordinates as a `w × h` canvas scaled to fit the
    /// element (like SVG `viewBox` + `xMidYMid meet`). Unless an explicit size
    /// is set, the element becomes `w × h` logical px.
    pub fn view_box(mut self, w: f32, h: f32) -> Self {
        if let ElementContent::Path(p) = &mut self.content {
            let natural = path_natural_size(&p.path, p.view_box);
            if self.layout.size.width == length(natural.0) {
                self.layout.size.width = length(w);
            }
            if self.layout.size.height == length(natural.1) {
                self.layout.size.height = length(h);
            }
            p.view_box = Some((w, h));
        }
        self
    }

    /// Fill rule for the path fill (no-op on non-path elements).
    /// Take `other`, and a gap `gap` wide around it, out of this path's fill,
    /// so that what lies behind shows there: shapes that overlap and stay
    /// apart, over any background. `other` is in the same path units.
    pub fn cut(mut self, other: Path, gap: f32) -> Self {
        if let ElementContent::Path(p) = &mut self.content
            && !other.is_empty()
        {
            p.cut = Some((other, gap));
        }
        self
    }

    pub fn fill_rule(mut self, rule: FillRule) -> Self {
        if let ElementContent::Path(p) = &mut self.content {
            p.fill_rule = rule;
        }
        self
    }

    fn path_stroke_mut(&mut self) -> Option<&mut (Stroke, Paint)> {
        match &mut self.content {
            ElementContent::Path(p) => p.stroke.as_mut(),
            _ => None,
        }
    }

    pub fn hover_bg(mut self, color: impl Into<Rgba>) -> Self {
        self.visual.hover_fill = Some(color.into());
        self
    }

    /// Shrink to `scale` while pressed. Needs a key, as `press_bg` does.
    pub fn press_scale(mut self, scale: f32) -> Self {
        self.visual.press_scale = Some(scale);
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

    /// Fully round ends across `short_side`: a circle or a capsule, with no
    /// corner smoothing (a smoothed full radius bulges).
    pub fn pill(self, short_side: f32) -> Self {
        self.rounded(short_side * 0.5).smoothing(0.0)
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

    /// Horizontal scroll container: children keep their width and the row
    /// scrolls sideways under the wheel (vertical wheel steps scroll it too
    /// when it does not also scroll vertically), the scrollbar, and
    /// [`InteractionState::request_scroll_into_view`]. Pair with `.id(..)`:
    /// the offset is keyed by it.
    pub fn scroll_x(mut self) -> Self {
        self.visual.clip = true;
        self.scrollable_x = true;
        self.layout.overflow.x = Overflow::Scroll;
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

    /// Right-button click. Without it a right click on this element does
    /// nothing (it never falls back to [`Self::on_click`]).
    pub fn on_secondary_click(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.handlers.on_secondary_click = Some(Box::new(f));
        self.captures_input = true;
        self
    }

    /// Middle-button click.
    pub fn on_middle_click(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.handlers.on_middle_click = Some(Box::new(f));
        self.captures_input = true;
        self
    }

    pub fn on_drag(mut self, f: impl Fn(f32, f32, Rect) -> M + 'static) -> Self {
        self.handlers.on_drag = Some(Box::new(f));
        self.captures_input = true;
        self
    }

    /// Full drag gesture: [`DragPhase::Start`] on press, `Move` while held
    /// (even outside the element) and `End` on release, each carrying where
    /// the press began. Return `None` to ignore a step. If the element also
    /// has [`Self::on_click`], a release within 4 px of the press is a click
    /// as well (after `End`), so a swipeable card stays clickable.
    pub fn on_drag_gesture(mut self, f: impl Fn(DragEvent) -> Option<M> + 'static) -> Self {
        self.handlers.on_drag_gesture = Some(Box::new(f));
        self.captures_input = true;
        self
    }

    pub fn on_key(mut self, f: impl Fn(&InputEvent) -> Option<M> + 'static) -> Self {
        self.handlers.on_key = Some(Box::new(f));
        self.focusable = true;
        self.captures_input = true;
        self
    }

    /// Keys for the surface as a whole: a key the focused element did not
    /// handle (or any key while nothing is focused) goes to the topmost
    /// `on_surface_key` first, before the remaining `on_key` handlers are
    /// tried from the top of the paint order. Put it on a surface's root so
    /// an idle text field painted above cannot swallow the surface's keys.
    /// Does not make the element focusable or claim input.
    pub fn on_surface_key(mut self, f: impl Fn(&InputEvent) -> Option<M> + 'static) -> Self {
        self.handlers.on_surface_key = Some(Box::new(f));
        self
    }

    /// Message when the pointer enters (`true`) or leaves (`false`) this
    /// element or any of its descendants (the same test as
    /// [`InteractionState::is_hovered_within`]). Needs `.id(..)`.
    pub fn on_hover(mut self, f: impl Fn(bool) -> M + 'static) -> Self {
        self.handlers.on_hover = Some(Box::new(f));
        self.hoverable = true;
        self.captures_input = true;
        self
    }

    /// Wheel and touchpad scroll over this element. Return `Some` to consume
    /// the step; `None` lets it reach the scroll container below. The topmost
    /// `on_scroll` or scroll container under the pointer is asked first.
    pub fn on_scroll(mut self, f: impl Fn(ScrollDelta) -> Option<M> + 'static) -> Self {
        self.handlers.on_scroll = Some(Box::new(f));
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

    /// Make the whole subtree ignore the pointer: no input region and no hit
    /// targets, so a shaped-input surface is click-through wherever only this
    /// subtree is painted. Handlers inside stay attached but never fire.
    pub fn input_transparent(mut self) -> Self {
        self.input_transparent = true;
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
    Element::with_content(
        ElementContent::Text {
            text: content.into(),
            font: font.into(),
            color: color.into(),
            align: TextAlign::Start,
            wrap: false,
            overflow: TextOverflow::Visible,
        },
        Style {
            flex_shrink: 1.0,
            ..Style::default()
        },
    )
}

/// Icon leaf using Triton's embedded symbol fonts.
pub fn icon<M>(glyph: Icon, style: IconStyle, size: f32, color: impl Into<Rgba>) -> Element<M> {
    let font = FontSpec {
        family: style.family(size),
        size,
        line_height: size,
        weight: 500,
        letter_spacing: 0.0,
        uppercase: false,
        tabular: false,
    };
    text(glyph.codepoint().to_string(), font, color)
        .w(size)
        .h(size)
        .flex_shrink(0.0)
}

/// Textured image leaf backed by the engine's [`crate::ImageStore`] (wallpapers,
/// album art, avatars, live screencopy previews).
///
/// Supports the standard layout/visual builders: `.w()`, `.h()`, `.size()`,
/// `.rounded()`, `.smoothing()`, `.wave()`, `.wave_animated()`, `.opacity()`,
/// `.shadow()`, `.border()`, `.transform()`, `.edge_fade()`, `.on_click()`.
pub fn image<M>(id: ImageId, style: ImageStyle) -> Element<M> {
    Element::with_content(ElementContent::Image { id, style }, Style::default())
}

/// Round-capped SDF polyline leaf stroked at `width` logical px.
///
/// `points` are in local logical coordinates relative to this element's top-left
/// corner (matching the geometry returned by `triton_design::wave::wavy_line`
/// and `triton_design::wave::wavy_ring`). Give the element explicit dimensions
/// via `.size(w, h)` / `.w()` / `.h()`.
pub fn polyline<M>(points: Vec<Point>, width: f32, color: impl Into<Rgba>) -> Element<M> {
    Element::with_content(
        ElementContent::Polyline {
            points,
            width,
            color: color.into(),
        },
        Style::default(),
    )
}

/// Natural element size of a path: its view box, or the extent of its
/// geometry measured from the origin.
fn path_natural_size(path: &Path, view_box: Option<(f32, f32)>) -> (f32, f32) {
    view_box.unwrap_or_else(|| {
        let b = path.bounds();
        ((b.x + b.w).max(0.0), (b.y + b.h).max(0.0))
    })
}

/// Vector [`Path`] leaf. Nothing is drawn until you add `.fill(..)` and/or
/// `.stroke(..)`.
///
/// The element is sized to the path's extent from its origin (or to
/// `.view_box(w, h)`); `.size(..)` overrides it and the view box scales to
/// fit. Paths are rasterized once and cached, so moving, fading, scaling or
/// rotating them through [`SubtreeTransform`] is cheap; changing `trim`,
/// dashes or the geometry re-rasterizes that path only.
///
/// ```
/// use std::f32::consts::PI;
/// use triton_engine::{Element, Gradient, LineCap, Path, Rgba, path};
///
/// // A 64 px progress ring at 70 %, round caps, gradient stroke.
/// let ring: Element<()> = path(Path::arc(32.0, 32.0, 26.0, -PI / 2.0, 2.0 * PI))
///     .view_box(64.0, 64.0)
///     .stroke(6.0, Gradient::conic(-PI / 2.0).colors([
///         Rgba::new(0.4, 0.6, 1.0, 1.0),
///         Rgba::new(0.8, 0.4, 1.0, 1.0),
///     ]))
///     .stroke_cap(LineCap::Round)
///     .trim(0.0, 0.7);
///
/// // A filled icon from SVG path data, scaled from its 24×24 canvas to 18 px.
/// let check: Element<()> = path(Path::svg("M9 16.2 4.8 12l-1.4 1.4L9 19 21 7l-1.4-1.4z"))
///     .view_box(24.0, 24.0)
///     .size(18.0, 18.0)
///     .fill(Rgba::WHITE);
/// # let _ = (ring, check);
/// ```
pub fn path<M>(path: Path) -> Element<M> {
    let (w, h) = path_natural_size(&path, None);
    Element::with_content(
        ElementContent::Path(Box::new(PathContent {
            path,
            fill: None,
            fill_rule: FillRule::NonZero,
            stroke: None,
            trim: (0.0, 1.0),
            view_box: None,
            cut: None,
        })),
        Style {
            size: Size {
                width: length(w),
                height: length(h),
            },
            flex_shrink: 0.0,
            ..Style::default()
        },
    )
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

    /// How a single-line text leaf shows content wider than itself. Any mode
    /// but [`TextOverflow::Visible`] also lets the leaf shrink below its
    /// natural width in a flex row (`min-width: 0`), so a long title in a
    /// fixed-width row ends in `…` or a fade instead of pushing siblings out.
    pub fn text_overflow(mut self, mode: TextOverflow) -> Self {
        if let ElementContent::Text { overflow, .. } = &mut self.content {
            *overflow = mode;
            if mode != TextOverflow::Visible {
                self.layout.min_size.width = length(0.0);
            }
        }
        self
    }

    /// Shorthand for `.text_overflow(TextOverflow::Ellipsis)`.
    pub fn truncate(self) -> Self {
        self.text_overflow(TextOverflow::Ellipsis)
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
