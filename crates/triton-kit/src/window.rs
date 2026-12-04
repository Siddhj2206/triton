//! A window's furniture: the [`window_sidebar`] of [`nav_item`]s beside its
//! pages, and the [`page_heading`] over each page. Settings and the system
//! monitor are built from these.

use crate::Theme;
use crate::surface::{ScrollAreaOptions, ScrollExtent, row_inks, scroll_area};
use crate::theme::StateLayerExt;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::anim::Animator;
use triton_engine::style::{Edges, Rgba};
use triton_engine::ui::{ClickHandler, Element, InteractionState, NodeKey, col, icon, row, text};

/// One page in a [`window_sidebar`].
pub struct NavItem<M> {
    pub key: NodeKey,
    pub icon: Icon,
    pub label: String,
    /// After the label, at the row's end (a figure, a count).
    pub trailing: Option<Element<M>>,
    /// Under the line, inside the item (the monitor's small graph).
    pub below: Option<Element<M>>,
    /// The line's height; `window_sidebar.nav` unless the item carries more.
    pub height: f32,
    /// The page being shown: `secondary_container`, with a filled glyph.
    pub selected: bool,
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> Default for NavItem<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            icon: Icon::Settings,
            label: String::new(),
            trailing: None,
            below: None,
            height: metric::window_sidebar::NAV,
            selected: false,
            on_click: None,
        }
    }
}

impl<M> std::fmt::Debug for NavItem<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NavItem")
            .field("key", &self.key)
            .field("label", &self.label)
            .field("height", &self.height)
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

/// A page's row in a sidebar: glyph, label, then `trailing`, with `below`
/// under them. A one-line item of the usual height is a pill; a taller one
/// rounds at `RADII.lg`. Colour `trailing` with [`row_inks`].
pub fn nav_item<M: 'static>(theme: &Theme, spec: NavItem<M>) -> Element<M> {
    crate::require_key(spec.key, "nav item");
    let s = &theme.scheme;
    let fill = if spec.selected {
        Rgba::from_color(s.secondary_container)
    } else {
        Rgba::from_color(s.surface_container_low)
    };
    let (ink, _) = row_inks(spec.selected, theme);
    let style = if spec.selected {
        IconStyle::Filled
    } else {
        IconStyle::Outlined
    };
    let pad = metric::window_sidebar::ROW_PAD;
    let line = row()
        .h(spec.height)
        .w_full()
        .gap(metric::window_sidebar::ROW_GAP)
        .items_center()
        .child(icon(spec.icon, style, SIZE.icon_m, ink))
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(spec.label, TypeStyle::LABEL_L, ink).truncate()),
        )
        .child_opt(spec.trailing);
    let bottom = if spec.below.is_some() { pad } else { 0.0 };
    let mut el = col()
        .id(spec.key)
        .w_full()
        .flex_shrink(0.0)
        .p(Edges::new(0.0, pad, bottom, pad))
        .rounded((spec.height * 0.5).min(RADII.lg))
        .bg(fill)
        .state_layers(fill, ink)
        .child(line)
        .child_opt(spec.below);
    if let Some(click) = spec.on_click {
        el = el.on_click(click);
    }
    el
}

/// The width a [`NavItem::below`] has inside a sidebar `width` wide.
pub fn nav_item_inner_width(width: f32) -> f32 {
    width - 2.0 * (metric::window_sidebar::PAD + metric::window_sidebar::ROW_PAD)
}

/// Content of a [`window_sidebar`].
pub struct WindowSidebar<M> {
    /// The key of its scrolling list.
    pub key: NodeKey,
    pub width: f32,
    /// What stands over the list (a search field, the window's name).
    pub head: Option<Element<M>>,
    /// [`nav_item`]s, with whatever headings group them.
    pub items: Vec<Element<M>>,
    /// Space between items; group headings space Settings' instead.
    pub item_gap: f32,
}

impl<M> Default for WindowSidebar<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            width: 0.0,
            head: None,
            items: Vec::new(),
            item_gap: 0.0,
        }
    }
}

impl<M> std::fmt::Debug for WindowSidebar<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowSidebar")
            .field("key", &self.key)
            .field("width", &self.width)
            .field("items", &self.items.len())
            .finish_non_exhaustive()
    }
}

/// A window's `surface_container_low` column of pages: `head`, then the
/// items scrolling in what is left of the height.
pub fn window_sidebar<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
    spec: WindowSidebar<M>,
) -> Element<M> {
    crate::require_key(spec.key, "window sidebar");
    let pad = metric::window_sidebar::PAD;
    let nav = scroll_area(
        spec.key,
        ScrollExtent::Fill,
        ScrollAreaOptions {
            gap: spec.item_gap,
            bleed: pad,
            ..ScrollAreaOptions::default()
        },
        theme,
        interaction,
        anim,
        spec.items,
    );
    col()
        .w(spec.width)
        .h_full()
        .flex_shrink(0.0)
        .p(Edges::all(pad))
        .gap(pad)
        .bg(Rgba::from_color(theme.scheme.surface_container_low))
        .child_opt(spec.head.map(|head| head.flex_shrink(0.0)))
        .child(nav)
}

/// A page's name in `HEADLINE_M`, with an optional line under it. Give it
/// `flex_1` when it shares a row with the page's actions.
pub fn page_heading<M>(title: &str, subtitle: Option<&str>, theme: &Theme) -> Element<M> {
    let s = &theme.scheme;
    col()
        .min_w(0.0)
        .child(text(title, TypeStyle::HEADLINE_M, s.on_surface).truncate())
        .child_opt(
            subtitle.map(|line| text(line, TypeStyle::BODY_M, s.on_surface_variant).truncate()),
        )
}
