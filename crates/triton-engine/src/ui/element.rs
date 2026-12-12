//! The declarative [`Element`] and the builders that make one.

use super::{DragEvent, InputEvent, NodeKey, PointerButton, ScrollDelta};

use taffy::Overflow;
use taffy::prelude::*;
use taffy::style_helpers::{auto, length, percent};
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{CORNER_SMOOTHING, Point};

use crate::image::{ImageId, ImageStyle};
use crate::style::{Corners, DropShadow, Edges, FontSpec, Rect, Rgba, SubtreeTransform};
use crate::vector::{FillRule, Gradient, LineCap, LineJoin, Paint, Path, Stroke};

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
            color: Rgba::from_rgba(1.0, 1.0, 1.0, 0.24),
        }
    }
}

/// A click callback: what a click on an element (or a kit control's spec)
/// sends. Any `Fn() -> M` converts into one, and its `Debug` prints only the
/// type name, so a spec holding one can derive `Debug`.
pub struct ClickHandler<M>(Box<dyn Fn() -> M>);

impl<M> ClickHandler<M> {
    pub fn new(f: impl Fn() -> M + 'static) -> Self {
        Self(Box::new(f))
    }

    /// The message this click sends.
    pub fn call(&self) -> M {
        (self.0)()
    }
}

impl<M, F: Fn() -> M + 'static> From<F> for ClickHandler<M> {
    fn from(f: F) -> Self {
        Self::new(f)
    }
}

impl<M> std::fmt::Debug for ClickHandler<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClickHandler")
    }
}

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

    pub(super) fn is_pointer_interactive(&self) -> bool {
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
    /// Stretch the view box to the element box on each axis instead of
    /// fitting it whole (see [`Element::stretch`]).
    pub stretch: bool,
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
    /// Optional semantic role tag (e.g. `"chip-tag"`, `"button"`) recorded on
    /// [`crate::NodeInfo::role`] for semantic audits and accessibility.
    pub role: Option<&'static str>,
    /// Marks whether this element claims pointer input for Wayland input regions
    /// (defaults to true when it has a fill or interaction handler).
    pub captures_input: bool,
    /// Optional 9-lobe wave SDF `(phase_rad, amp_ratio)`.
    pub wave: Option<(f32, f32)>,
    /// Optional edge-fade widths (logical px) applied to this element's children.
    pub edge_fade: Option<Edges>,
}

/// Minimum compounded `SubtreeTransform` opacity required before emitting a
/// compositor blur region (`ext-background-effect`). Prevents fading surfaces
/// from smearing underlying surfaces with full-strength compositor blur while
/// nearly transparent.
pub(super) const BLUR_OPACITY_THRESHOLD: f32 = 0.85;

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
            role: None,
            captures_input: false,
            wave: None,
            edge_fade: None,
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

    /// Tag this element with a semantic role (e.g. `"chip-tag"`, `"button"`).
    pub fn semantic_role(mut self, role: &'static str) -> Self {
        self.role = Some(role);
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

    /// Position absolutely filling the direct parent (`absolute().inset_all(0.0)`).
    pub fn overlay(self) -> Self {
        self.absolute().inset_all(0.0)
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

    /// Treat the path's coordinates as a `w × h` canvas stretched to the
    /// element on each axis (SVG `preserveAspectRatio="none"`), so a chart
    /// can take whatever box layout gives it (`.w_full()`). Stroke widths
    /// stay in logical px. Unlike [`Self::view_box`] the element takes no
    /// size from the canvas: give it one.
    pub fn stretch(mut self, w: f32, h: f32) -> Self {
        if let ElementContent::Path(p) = &mut self.content {
            p.view_box = Some((w, h));
            p.stretch = true;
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

    pub fn shadow(mut self, shadow: DropShadow) -> Self {
        self.visual.shadow = Some(shadow);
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

    /// Ask the compositor to blur what is behind this element's shape
    /// (`ext-background-effect`), while it is opaque enough. Like a fill, it
    /// claims pointer input.
    pub fn blur_behind(mut self) -> Self {
        self.visual.blur = true;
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

    pub fn on_click(mut self, f: impl Into<ClickHandler<M>>) -> Self {
        self.handlers.on_click = Some(f.into());
        self.captures_input = true;
        self
    }

    /// Right-button click. Without it a right click on this element does
    /// nothing (it never falls back to [`Self::on_click`]).
    pub fn on_secondary_click(mut self, f: impl Into<ClickHandler<M>>) -> Self {
        self.handlers.on_secondary_click = Some(f.into());
        self.captures_input = true;
        self
    }

    /// Middle-button click.
    pub fn on_middle_click(mut self, f: impl Into<ClickHandler<M>>) -> Self {
        self.handlers.on_middle_click = Some(f.into());
        self.captures_input = true;
        self
    }

    pub fn on_drag(mut self, f: impl Fn(f32, f32, Rect) -> M + 'static) -> Self {
        self.handlers.on_drag = Some(Box::new(f));
        self.captures_input = true;
        self
    }

    /// Full drag gesture: [`DragPhase::Start`] on press, `Move` while held
    /// (even outside the element) and `End` on release, or `Cancel` if the
    /// pointer leaves the surface before it is released, each carrying where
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
///         Rgba::from_rgba(0.4, 0.6, 1.0, 1.0),
///         Rgba::from_rgba(0.8, 0.4, 1.0, 1.0),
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
            stretch: false,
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
    use crate::ui::{InteractionState, layout_and_paint};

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
