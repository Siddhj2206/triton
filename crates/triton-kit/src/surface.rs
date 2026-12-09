//! Surface and layout primitives: material panels, islands, cards, scrims,
//! dialogs, dividers, empty states, grouped lists, and scroll containers.

use crate::MaterialExt;
use crate::Theme;
use crate::metric;
use crate::theme::StateLayerExt;
use triton_design::color::{Color, STATE_LAYER};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::motion::Spring;
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE, list_corners};
use triton_design::typography::TypeStyle;
use triton_engine::anim::Animator;
use triton_engine::style::{Corners, DropShadow, Edges, Rgba};
use triton_engine::ui::{
    ClickHandler, Element, InteractionState, NodeKey, ScrollbarStyle, box_, col, icon, row, text,
};

// ── Panels & islands ─────────────────────────────────────────────────────────

/// Floating or solid Triton panel with automatic material tint, 1px top highlight,
/// optional soft shadow, and compositor blur reporting.
///
/// Floating materials (Glass, Thick) stay circular (`smoothing 0`) to match
/// niri's window corners; grounded materials (Solid, Mica) keep the in-shell
/// `CORNER_SMOOTHING` (design spec: "floating panels and windows stay
/// circular").
pub fn panel<M>(material: Material, radius: f32, theme: &Theme) -> Element<M> {
    let mut el = col()
        .material(material, theme)
        .rounded(radius)
        .smoothing(if material.floats() {
            0.0
        } else {
            CORNER_SMOOTHING
        });
    if let Some(sh) = material.shadow() {
        el = el.shadow(sh);
    }
    el
}

/// Top-bar floating Glass island: a `SIZE.bar_height` pill with circular endcaps.
pub fn island<M>(theme: &Theme) -> Element<M> {
    row()
        .h(SIZE.bar_height)
        .px(metric::bar::PAD)
        .gap(metric::bar::GAP)
        .items_center()
        .material(Material::Glass, theme)
        .rounded(RADII.full)
        .smoothing(0.0) // full pill uses true semicircular endcaps
        .shadow(ShadowToken::FLOATING)
}

/// Wrap a floating element in transparent padding sized from its drop shadow so
/// the SDF shadow reaches zero alpha before the layer-surface edge clips it.
pub fn shadow_gutter<M>(element: Element<M>) -> Element<M> {
    let gutter = element
        .visual
        .shadow
        .map_or(Edges::ZERO, DropShadow::gutter);
    box_().p(gutter).child(element)
}

// ── Cards ────────────────────────────────────────────────────────────────────

/// `.t-card` reading surface on `surface_container_low`.
///
/// Rows inside a card step up one tone — build them with [`ListFill::Raised`]
/// or `surface_container_high` fills (`.t-card .t-li`).
pub fn card<M>(theme: &Theme) -> Element<M> {
    col()
        .bg(Rgba::from_color(theme.scheme.surface_container_low))
        .rounded(metric::card::RADIUS)
        .smoothing(CORNER_SMOOTHING)
        .p(Edges::all(metric::card::PAD))
}

// ── Scrim & dialog ───────────────────────────────────────────────────────────

/// Full-surface modal dim: `BLACK` at 45% (Containers board "scrim 45%",
/// the scrim rule). Fills its parent and is `input_opaque`,
/// so clicks, wheel scrolls, and hover queries can never reach content below
/// — even without the optional tap-to-dismiss `.on_click(..)`.
pub fn scrim<M>() -> Element<M> {
    box_()
        .w_full()
        .h_full()
        .input_opaque()
        .bg(Rgba::from_color(Color::BLACK).with_alpha(metric::ink::SCRIM))
}

/// Content of a [`dialog_card`].
///
/// Destructive actions always use `error_container` styling — build them with
/// [`crate::button`] and `ButtonTone::Destructive`, never `Filled`
/// (Containers board: "Move to Trash" pattern).
#[derive(Debug)]
pub struct DialogCard<M> {
    /// The card's key; the card is input-opaque, so a press that starts on it
    /// never releases onto whatever lies behind.
    pub key: NodeKey,
    /// Optional leading icon on a `tertiary_container` wave disc.
    pub icon: Option<Icon>,
    pub title: String,
    /// A line under the title, such as whose password is asked for.
    pub subtitle: Option<String>,
    pub body: Option<String>,
    /// Optional custom width in logical px (defaults to `metric::dialog::WIDTH`).
    pub width: Option<f32>,
    /// What the dialog asks for, under the body: a field, a code, a note.
    pub content: Vec<Element<M>>,
    /// Right-aligned action row (typically [`crate::button`] elements).
    pub actions: Vec<Element<M>>,
}

impl<M> Default for DialogCard<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            icon: None,
            title: String::new(),
            subtitle: None,
            body: None,
            width: None,
            content: Vec::new(),
            actions: Vec::new(),
        }
    }
}

/// A dialog: an r28 Thick Glass card (`glass 88%, blur 40`), `metric::dialog`
/// wide, with a disc and headline, the body, what it asks for and its
/// actions. Only the card: whoever shows it supplies the scrim and the
/// placement. The card is input-opaque, so clicks on it never reach behind.
pub fn dialog_card<M: 'static>(theme: &Theme, spec: DialogCard<M>) -> Element<M> {
    crate::require_key(spec.key, "dialog_card");
    let s = &theme.scheme;
    let disc = spec.icon.map(|glyph| {
        box_()
            .size(metric::dialog::DISC, metric::dialog::DISC)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .wave()
            .bg(Rgba::from_color(s.tertiary_container))
            .child(icon(
                glyph,
                IconStyle::Filled,
                SIZE.icon_l,
                Rgba::from_color(s.on_tertiary_container),
            ))
    });
    let title = col()
        .flex_1()
        .min_w(0.0)
        .child(
            text(
                spec.title,
                TypeStyle::HEADLINE_M,
                Rgba::from_color(s.on_surface),
            )
            .text_wrap(),
        )
        .child_opt(spec.subtitle.map(|line| {
            text(
                line,
                TypeStyle::BODY_S,
                Rgba::from_color(s.on_surface_variant),
            )
            .truncate()
        }));
    let header = row()
        .w_full()
        .gap(metric::dialog::HEADER_GAP)
        .items_center()
        .child_opt(disc)
        .child(title);
    let body = spec.body.map(|body| {
        text(
            body,
            TypeStyle::BODY_M,
            Rgba::from_color(s.on_surface_variant),
        )
        .text_wrap()
    });
    let actions = (!spec.actions.is_empty()).then(|| {
        row()
            .w_full()
            .justify_end()
            .items_center()
            .gap(metric::dialog::ACTIONS_GAP)
            .children(spec.actions)
    });
    panel(Material::Thick, RADII.xl, theme)
        .id(spec.key)
        .w(spec.width.unwrap_or(metric::dialog::WIDTH))
        .p(Edges::all(metric::dialog::PAD))
        .gap(metric::dialog::GAP)
        .input_opaque()
        .child(header)
        .child_opt(body)
        .children(spec.content)
        .child_opt(actions)
}

/// Full-surface modal [`scrim`] with a centered dialog on top.
///
/// Clicking the scrim outside the dialog fires `on_dismiss` when provided;
/// the dialog card itself is `input_opaque` so clicks inside it never dismiss.
pub fn modal_overlay<M: 'static>(
    scrim_key: NodeKey,
    on_dismiss: Option<ClickHandler<M>>,
    dialog: Element<M>,
) -> Element<M> {
    let mut backdrop = scrim()
        .id(scrim_key)
        .overlay()
        .items_center()
        .justify_center()
        .child(dialog);
    if let Some(dismiss) = on_dismiss {
        backdrop = backdrop.on_click(dismiss);
    }
    backdrop
}

/// Content and behavior of a reusable [`confirm_dialog`].
#[derive(Debug)]
pub struct ConfirmDialog<M> {
    pub key: NodeKey,
    pub icon: Option<Icon>,
    pub title: String,
    pub body: String,
    pub cancel_label: String,
    pub confirm_label: String,
    /// Uses [`crate::ButtonTone::Destructive`] when `true`, [`crate::ButtonTone::Filled`] otherwise.
    pub destructive: bool,
    pub on_cancel: ClickHandler<M>,
    /// Optional scrim-click dismiss handler (usually the same message as `on_cancel`).
    pub on_dismiss: Option<ClickHandler<M>>,
    pub on_confirm: ClickHandler<M>,
}

/// A modal confirmation dialog over a [`scrim`]: cancel button (tonal) +
/// confirm button (destructive or filled), with optional scrim-click dismiss.
pub fn confirm_dialog<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
    spec: ConfirmDialog<M>,
) -> Element<M> {
    crate::require_key(spec.key, "confirm_dialog");
    let actions = vec![
        crate::button(
            theme,
            interaction,
            anim,
            crate::Button {
                key: spec.key.child("cancel"),
                label: spec.cancel_label,
                tone: crate::ButtonTone::Tonal,
                on_click: Some(spec.on_cancel),
                ..crate::Button::default()
            },
        ),
        crate::button(
            theme,
            interaction,
            anim,
            crate::Button {
                key: spec.key.child("confirm"),
                label: spec.confirm_label,
                tone: if spec.destructive {
                    crate::ButtonTone::Destructive
                } else {
                    crate::ButtonTone::Filled
                },
                on_click: Some(spec.on_confirm),
                ..crate::Button::default()
            },
        ),
    ];
    let card = dialog_card(
        theme,
        DialogCard {
            key: spec.key,
            icon: spec.icon,
            title: spec.title,
            body: Some(spec.body),
            actions,
            ..DialogCard::default()
        },
    );
    modal_overlay(spec.key.child("scrim"), spec.on_dismiss, card)
}

// ── Dividers ─────────────────────────────────────────────────────────────────

/// Hairline axis for a [`divider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// `w_full` × `1px` horizontal rule.
    Horizontal,
    /// `1px` × `h_full` vertical rule.
    Vertical,
}

/// Hairline tone for a [`divider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DividerStyle {
    /// `outline_variant` — the standard 1px divider on solid surfaces.
    Standard,
    /// Subtle hairline that stays visible on Glass/Thick fills.
    OnGlass,
}

/// 1px [`divider`](Orientation) in `outline_variant` (or the on-glass variant).
pub fn divider<M>(orientation: Orientation, style: DividerStyle, theme: &Theme) -> Element<M> {
    let color = match style {
        DividerStyle::Standard => Rgba::from_color(theme.scheme.outline_variant),
        DividerStyle::OnGlass => {
            Rgba::from_color(theme.scheme.on_surface).with_alpha(STATE_LAYER.disabled_container)
        }
    };
    let el = match orientation {
        Orientation::Horizontal => box_().w_full().h(1.0),
        Orientation::Vertical => box_().w(1.0).h_full(),
    };
    el.bg(color)
}

// ── Empty state ──────────────────────────────────────────────────────────────

/// Centered "nothing here" placeholder: optional icon, title, and subtitle in
/// `on_surface_variant`. Fills its flex parent and centers within it.
pub fn empty_state<M>(
    glyph: Option<Icon>,
    title: &str,
    subtitle: Option<&str>,
    theme: &Theme,
) -> Element<M> {
    let onv = Rgba::from_color(theme.scheme.on_surface_variant);
    col()
        .flex_1()
        .min_h(metric::empty::MIN_HEIGHT)
        .items_center()
        .justify_center()
        .gap(metric::empty::GAP)
        .child_opt(glyph.map(|g| {
            icon(
                g,
                IconStyle::Outlined,
                metric::empty::ICON,
                onv.with_alpha(metric::ink::SECONDARY),
            )
        }))
        .child(text(title, TypeStyle::TITLE_M, onv))
        .child_opt(
            subtitle.map(|s| text(s, TypeStyle::BODY_S, onv.with_alpha(metric::ink::SECONDARY))),
        )
}

/// [`empty_state`]'s look for something still on its way: a turning ring
/// over `label`.
pub fn loading_state<M>(label: &str, theme: &Theme, anim: &mut Animator) -> Element<M> {
    col()
        .flex_1()
        .min_h(metric::empty::MIN_HEIGHT)
        .items_center()
        .justify_center()
        .gap(metric::empty::GAP)
        .child(crate::progress::turning_ring(
            metric::empty::ICON,
            theme,
            anim,
        ))
        .child(text(
            label,
            TypeStyle::TITLE_M,
            theme.scheme.on_surface_variant,
        ))
}

// ── Grouped lists ────────────────────────────────────────────────────────────

/// Row fill for [`list_group`] and [`list_row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListFill {
    /// `surface_container` — a list on a plain reading surface (`.t-li`).
    Container,
    /// `surface_container_high` — rows step up one tone inside a [`card`]
    /// (`.t-card .t-li`).
    Raised,
    /// `theme.veil()` — a list sitting on Glass, Thick, or a scrim, where a
    /// solid container would read as a hole in the material.
    Veil,
}

impl ListFill {
    fn color(self, theme: &Theme) -> Rgba {
        match self {
            Self::Container => Rgba::from_color(theme.scheme.surface_container),
            Self::Raised => Rgba::from_color(theme.scheme.surface_container_high),
            Self::Veil => theme.veil(),
        }
    }
}

/// How a [`section_header`] names what is under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SectionStyle {
    /// A window's group of rows (Settings, the system monitor): `LABEL_L` in
    /// `primary`, in line with the rows' text.
    #[default]
    Group,
    /// A popout's or picker's run of rows (the launcher, the clipboard, Quick
    /// Settings, the agenda): `LABEL_S` in `on_surface_variant`, on a line of
    /// its own `section.height` tall.
    List,
}

/// The name over a run of rows, in its [`SectionStyle`].
pub fn section_header<M>(title: &str, style: SectionStyle, theme: &Theme) -> Element<M> {
    match style {
        SectionStyle::Group => row().flex_shrink(0.0).px(metric::list::PAD_X).child(text(
            title.to_owned(),
            TypeStyle::LABEL_L,
            theme.scheme.primary,
        )),
        SectionStyle::List => row()
            .h(metric::section::HEIGHT)
            .flex_shrink(0.0)
            .px(metric::section::PAD)
            .items_center()
            .child(text(
                title.to_owned(),
                TypeStyle::LABEL_S,
                theme.scheme.on_surface_variant,
            )),
    }
}

/// A [`section_header`] over `body`, `section.gap` apart. An empty `title`
/// leaves the body alone in the column.
pub fn section<M>(title: &str, style: SectionStyle, body: Element<M>, theme: &Theme) -> Element<M> {
    let head = (!title.is_empty()).then(|| section_header(title, style, theme));
    col()
        .w_full()
        .gap(metric::section::GAP)
        .child_opt(head)
        .child(body)
}

/// `.t-list` grouped list: a tight column that assigns each row its
/// [`list_corners`] radii and fills unstyled rows with `fill`.
pub fn list_group<M>(
    fill: ListFill,
    theme: &Theme,
    rows: impl IntoIterator<Item = Element<M>>,
) -> Element<M> {
    let rows: Vec<Element<M>> = rows.into_iter().collect();
    let count = rows.len();
    let fill_color = fill.color(theme);
    col()
        .gap(metric::list::GROUP_GAP)
        .children(rows.into_iter().enumerate().map(|(i, mut row)| {
            row.visual.radii = Corners(list_corners(i, count));
            if row.visual.fill.is_none() {
                row.visual.fill = Some(fill_color);
            }
            row
        }))
}

/// `.t-li` list row: `SIZE.list_row_min` tall, centered items.
///
/// Standalone it gets only-child corners; inside [`list_group`] its
/// radii are reassigned by position. `fill` must be the group's: the row
/// paints it and lays its state layers over it, so the group's own fill
/// (which is only for rows that have none) never applies. `selected` paints the
/// `secondary_container`/`on_secondary_container` `.on` state; `on_click` adds
/// the interactive state layer.
pub fn list_row<M: 'static>(
    key: impl Into<NodeKey>,
    fill: ListFill,
    selected: bool,
    theme: &Theme,
    on_click: Option<ClickHandler<M>>,
    children: impl IntoIterator<Item = Element<M>>,
) -> Element<M> {
    let bg = if selected {
        Rgba::from_color(theme.scheme.secondary_container)
    } else {
        fill.color(theme)
    };
    let (fg, _) = row_inks(selected, theme);

    let mut el = row()
        .id(key)
        .min_h(SIZE.list_row_min)
        .px(metric::list::PAD_X)
        .py(metric::list::PAD_Y)
        .gap(metric::list::GAP)
        .items_center()
        .rounded(Corners(list_corners(0, 1)))
        .smoothing(CORNER_SMOOTHING)
        .bg(bg)
        .children(children);

    if let Some(click) = on_click {
        el = el.state_layers(bg, fg).on_click(click);
    }
    el
}

/// The text colours of a selectable row (or a card that selects like one):
/// `(title, subtitle)`. Selected rows sit on `secondary_container`.
pub fn row_inks(selected: bool, theme: &Theme) -> (Rgba, Rgba) {
    let s = &theme.scheme;
    if selected {
        let ink = Rgba::from_color(s.on_secondary_container);
        (ink, ink.with_alpha(metric::ink::SECONDARY))
    } else {
        (
            Rgba::from_color(s.on_surface),
            Rgba::from_color(s.on_surface_variant),
        )
    }
}

/// `.g` growing text block for a [`list_row`]: title over an
/// `on_surface_variant` supporting line.
pub fn list_row_text<M>(
    title: &str,
    supporting: Option<&str>,
    selected: bool,
    theme: &Theme,
) -> Element<M> {
    let (title_col, sub_col) = row_inks(selected, theme);
    col()
        .flex_1()
        .min_w(0.0)
        .gap(metric::list::TEXT_GAP)
        .child(text(title, TypeStyle::LABEL_L, title_col).truncate())
        .child_opt(supporting.map(|s| text(s, TypeStyle::BODY_S, sub_col).truncate()))
}

// ── Scroll area ──────────────────────────────────────────────────────────────

/// How tall a [`scroll_area`]'s viewport is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollExtent {
    /// Exactly this tall.
    Fixed(f32),
    /// As tall as its content, up to this, then it scrolls.
    AtMost(f32),
    /// Whatever its parent column has left once its siblings are placed. The
    /// parent must have a height of its own (a fixed one, or a flex share).
    Fill,
}

/// Layout options for [`scroll_area`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollAreaOptions {
    /// Vertical gap between children in logical px.
    pub gap: f32,
    /// Inner padding around the scrolled content.
    pub padding: Edges,
    /// Edge-fade widths at list ends (`Edges::xy(0.0, v)` fades top & bottom).
    pub edge_fade: Option<Edges>,
    /// The scrollbar's gutter: reach this far into the parent's right padding
    /// and keep the content out of it, so the thumb never lies over a row and
    /// the content stays as wide as its neighbours. The parent must be a column
    /// at least this padded.
    pub bleed: f32,
}

/// Clipped vertical scroll container with wheel scrolling, an optional edge
/// fade, and the board scrollbar: a thin `on_surface@.5` thumb at rest that
/// widens to `@.75` while the pointer is over the viewport
/// (`InteractionState::is_scroll_hovered`) or it is being dragged.
///
/// The morph runs through `anim` (`Spring::EFFECTS`), so `reduce_motion`
/// degrades it to the standard 120ms fade automatically.
pub fn scroll_area<M>(
    key: impl Into<NodeKey>,
    extent: ScrollExtent,
    options: ScrollAreaOptions,
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
    children: impl IntoIterator<Item = Element<M>>,
) -> Element<M> {
    let key = key.into();
    let active = interaction.is_scroll_hovered(key)
        || interaction.is_scrollbar_dragging(key)
        || interaction.is_dragging(key);

    let width = anim.spring_px(
        key.child("sb width"),
        if active {
            metric::scrollbar::WIDTH_ACTIVE
        } else {
            metric::scrollbar::WIDTH
        },
        Spring::EFFECTS,
    );
    let base = Rgba::from_color(theme.scheme.on_surface);
    let color = anim.color(
        key.child("sb color"),
        base.with_alpha(if active {
            metric::scrollbar::THUMB_ACTIVE
        } else {
            metric::scrollbar::THUMB_REST
        }),
        Spring::EFFECTS,
    );

    let mut padding = options.padding;
    padding.right += options.bleed;
    let el = col().id(key);
    // Stretched by the parent when it bleeds, which a set width would stop.
    let el = if options.bleed > 0.0 {
        el.m(Edges::new(0.0, -options.bleed, 0.0, 0.0))
    } else {
        el.w_full()
    };
    let el = match extent {
        ScrollExtent::Fixed(height) => el.h(height),
        ScrollExtent::AtMost(height) => el.max_h(height),
        // A scroller's automatic minimum is its content; zero lets it shrink.
        ScrollExtent::Fill => el.flex_1().min_h(0.0),
    };
    let mut el = el
        .p(padding)
        .gap(options.gap)
        .scroll_y()
        .scrollbar_style(ScrollbarStyle {
            width,
            margin: metric::scrollbar::MARGIN,
            track_inset: metric::scrollbar::INSET,
            min_thumb: metric::scrollbar::THUMB_MIN,
            color,
        })
        .children(children);
    if let Some(fade) = options.edge_fade {
        el = el.edge_fade(fade);
    }
    el
}

/// Tracks vertical item positions in a column of fixed `width` and `gap`,
/// returning each item's `translate_y` offset so items spring from their
/// previous slot instead of jumping when siblings are inserted or removed.
pub struct ReflowStack {
    width: f32,
    gap: f32,
    y: f32,
}

impl ReflowStack {
    pub fn new(width: f32, gap: f32) -> Self {
        Self { width, gap, y: 0.0 }
    }

    /// Measure `element`, advance the stack cursor, and return the vertical
    /// offset (`translate_y`) from its new slot to its animated position.
    pub fn shift<Msg>(
        &mut self,
        element: &Element<Msg>,
        key: NodeKey,
        ctx: &mut triton_engine::ViewContext<'_>,
    ) -> f32 {
        let (_, height) = triton_engine::measure_tree(element, (Some(self.width), None), ctx.text);
        let y = self.y;
        self.y += height + self.gap;
        ctx.anim.spring_px(key.child("y"), y, Spring::SPATIAL) - y
    }

    /// Measure `element`, advance the stack cursor, and wrap it with a
    /// vertical reflow transform.
    pub fn place<Msg>(
        &mut self,
        element: Element<Msg>,
        key: NodeKey,
        ctx: &mut triton_engine::ViewContext<'_>,
    ) -> Element<Msg> {
        let translate_y = self.shift(&element, key, ctx);
        element.transform(triton_engine::SubtreeTransform {
            translate_y,
            ..triton_engine::SubtreeTransform::IDENTITY
        })
    }
}
