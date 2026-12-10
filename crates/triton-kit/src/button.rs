//! Buttons: spring-morphing [`button`], toggled [`icon_button`], selectable
//! [`chip`], Quick Settings [`toggle_tile`] and connected [`segmented`] groups.
//!
//! All state morphs run through the caller's [`Animator`], so `reduce_motion`
//! degrades every one of them to the standard 120ms fade.

use crate::Theme;
use crate::metric;
use crate::theme::StateLayerExt;
use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::motion::{PRESS_SCALE, Spring};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE, connected_corners};
use triton_design::typography::TypeStyle;
use triton_engine::anim::Animator;
use triton_engine::style::{Corners, Edges, Rgba};
use triton_engine::ui::{
    ClickHandler, Element, InteractionState, NodeKey, box_, col, icon, row, text,
};

// ── Tones & sizes ────────────────────────────────────────────────────────────

/// Visual emphasis of a [`button`], [`icon_button`], or [`segmented`] cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonTone {
    /// `primary`/`on_primary` — the single high-emphasis action (`.t-btn`).
    #[default]
    Filled,
    /// `secondary_container`/`on_secondary_container` — medium emphasis.
    Tonal,
    /// Transparent with an inset 1px `outline` border, `primary` content.
    Outlined,
    /// Transparent, `primary` content, tighter `0 14` padding (`.t-btn.text`).
    Text,
    /// `surface_container_highest`/`on_surface_variant` — the unselected
    /// toggle look (`.t-ibtn.neutral`).
    Neutral,
    /// `theme.veil()`/`on_surface` — the fill for controls that sit on Glass,
    /// Thick, or a scrim, where a solid container reads as a hole.
    Veil,
    /// `error_container`/`on_error_container` — the only tone for destructive
    /// actions (dialogs, "Move to Trash"), never `Filled` primary.
    Destructive,
    /// `tertiary`/`on_tertiary` — answering a call.
    Accept,
    /// `on_error_container`/`error_container` — the high-emphasis action on
    /// an error container, where `Filled` would clash (a critical toast).
    Inverse,
}

/// Triton control height token for [`button`] and [`icon_button`] (`SIZE.control_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonSize {
    /// `control_s`.
    S,
    /// `control_m` — the default `.t-btn`.
    #[default]
    M,
    /// `control_l`.
    L,
    /// `control_xl`.
    Xl,
}

impl ButtonSize {
    fn height(self) -> f32 {
        match self {
            Self::S => SIZE.control_s,
            Self::M => SIZE.control_m,
            Self::L => SIZE.control_l,
            Self::Xl => SIZE.control_xl,
        }
    }

    /// Horizontal padding for the solid/tonal tones (`.t-btn` per-size rules).
    fn padding(self) -> f32 {
        match self {
            Self::S => metric::button::PAD_S,
            Self::M => metric::button::PAD_M,
            Self::L => metric::button::PAD_L,
            Self::Xl => metric::button::PAD_XL,
        }
    }

    fn font(self) -> TypeStyle {
        match self {
            Self::S | Self::M | Self::L => TypeStyle::LABEL_L,
            Self::Xl => TypeStyle::TITLE_M,
        }
    }

    /// Leading-glyph size: `icon_s` under `S`, `icon_m` otherwise.
    fn lead_icon(self) -> f32 {
        match self {
            Self::S => SIZE.icon_s,
            _ => SIZE.icon_m,
        }
    }
}

/// `(container, content)` colors for a tone on a text [`button`].
fn tone_colors(tone: ButtonTone, theme: &Theme) -> (Rgba, Rgba) {
    let s = &theme.scheme;
    match tone {
        ButtonTone::Filled => (Rgba::from_color(s.primary), Rgba::from_color(s.on_primary)),
        ButtonTone::Tonal => (
            Rgba::from_color(s.secondary_container),
            Rgba::from_color(s.on_secondary_container),
        ),
        ButtonTone::Outlined | ButtonTone::Text => (Rgba::TRANSPARENT, Rgba::from_color(s.primary)),
        ButtonTone::Neutral => (
            Rgba::from_color(s.surface_container_highest),
            Rgba::from_color(s.on_surface_variant),
        ),
        ButtonTone::Veil => (theme.veil(), Rgba::from_color(s.on_surface)),
        ButtonTone::Destructive => (
            Rgba::from_color(s.error_container),
            Rgba::from_color(s.on_error_container),
        ),
        ButtonTone::Accept => (
            Rgba::from_color(s.tertiary),
            Rgba::from_color(s.on_tertiary),
        ),
        ButtonTone::Inverse => (
            Rgba::from_color(s.on_error_container),
            Rgba::from_color(s.error_container),
        ),
    }
}

/// `(container, content)` colors for a tone on an [`icon_button`]: the
/// transparent tones take `on_surface_variant` (`.t-ibtn` default) rather
/// than `primary`, since a bare icon carries no label emphasis.
fn icon_tone_colors(tone: ButtonTone, theme: &Theme) -> (Rgba, Rgba) {
    let s = &theme.scheme;
    match tone {
        ButtonTone::Outlined | ButtonTone::Text => {
            (Rgba::TRANSPARENT, Rgba::from_color(s.on_surface_variant))
        }
        _ => tone_colors(tone, theme),
    }
}

/// M3 disabled treatment: `on_surface` at the state-layer alphas. Outlined and
/// Text keep a transparent container; Outlined keeps its hairline.
fn disabled_colors(tone: ButtonTone, theme: &Theme) -> (Option<Rgba>, Rgba, Option<Rgba>) {
    let on_surface = Rgba::from_color(theme.scheme.on_surface);
    let content = on_surface.with_alpha(STATE_LAYER.disabled_content);
    let container = match tone {
        ButtonTone::Outlined | ButtonTone::Text => None,
        _ => Some(on_surface.with_alpha(STATE_LAYER.disabled_container)),
    };
    let border = (tone == ButtonTone::Outlined)
        .then(|| on_surface.with_alpha(STATE_LAYER.disabled_container));
    (container, content, border)
}

// ── button ───────────────────────────────────────────────────────────────────

/// Content and behavior of a [`button`].
#[derive(Debug)]
pub struct Button<M> {
    /// Hit-test and animation key.
    pub key: NodeKey,
    pub label: String,
    /// Optional leading icon before the label.
    pub lead_icon: Option<Icon>,
    /// Optional icon after the label, such as the chevron of a picker.
    pub trail_icon: Option<Icon>,
    pub tone: ButtonTone,
    pub size: ButtonSize,
    /// Emits no clicks and paints the M3 disabled alphas.
    pub disabled: bool,
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> Default for Button<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            label: String::new(),
            lead_icon: None,
            trail_icon: None,
            tone: ButtonTone::Filled,
            size: ButtonSize::M,
            disabled: false,
            on_click: None,
        }
    }
}

/// `.t-btn` pill button: hover/press state layers, a slight shrink and a
/// spring corner-tightening to a squircle while pressed, optional leading icon,
/// and M3 disabled alphas.
pub fn button<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
    spec: Button<M>,
) -> Element<M> {
    crate::require_key(spec.key, "button");
    let h = spec.size.height();
    let interactive = !spec.disabled && spec.on_click.is_some();

    let (bg, fg, border) = if spec.disabled {
        let (container, content, outline) = disabled_colors(spec.tone, theme);
        (container.unwrap_or(Rgba::TRANSPARENT), content, outline)
    } else {
        let (bg, fg) = tone_colors(spec.tone, theme);
        let outline =
            (spec.tone == ButtonTone::Outlined).then(|| Rgba::from_color(theme.scheme.outline));
        (bg, fg, outline)
    };

    // Press morphs the pill into a squircle; release springs back.
    let rest = h * 0.5;
    let target_r = if interaction.is_pressed(spec.key) {
        metric::button::PRESS_RADIUS
    } else {
        rest
    };
    let corners = anim.corners(
        spec.key.child("corner"),
        Corners::all(target_r),
        Spring::SPATIAL_FAST,
    );

    let pad = if spec.tone == ButtonTone::Text {
        metric::button::PAD_TEXT // `.t-btn.text` is tight at every size
    } else {
        spec.size.padding()
    };

    // A label longer than the room it is given ends in an ellipsis; the
    // icons keep their size.
    let mut el =
        row()
            .id(spec.key)
            .h(h)
            .min_w(0.0)
            .px(pad)
            .gap(metric::button::GAP)
            .items_center()
            .justify_center()
            .rounded(corners)
            .smoothing(CORNER_SMOOTHING)
            .bg(bg)
            .child_opt(spec.lead_icon.map(|ic| {
                icon(ic, IconStyle::Outlined, spec.size.lead_icon(), fg).flex_shrink(0.0)
            }))
            .child(text(spec.label, spec.size.font(), fg).min_w(0.0).truncate())
            .child_opt(spec.trail_icon.map(|ic| {
                icon(ic, IconStyle::Outlined, spec.size.lead_icon(), fg).flex_shrink(0.0)
            }));

    if let Some(outline) = border {
        el = el.border(1.0, outline);
    }
    if interactive {
        el = el.state_layers(bg, fg).press_scale(PRESS_SCALE);
    }
    if let Some(click) = spec.on_click.filter(|_| !spec.disabled) {
        el = el.on_click(click);
    }
    el
}

// ── icon_button ──────────────────────────────────────────────────────────────

/// Content and behavior of an [`icon_button`].
#[derive(Debug)]
pub struct IconButton<M> {
    /// Hit-test and animation key.
    pub key: NodeKey,
    pub icon: Icon,
    /// Selected/toggled state: squircle corners, `primary` fill, Filled glyph.
    pub toggled: bool,
    pub tone: ButtonTone,
    pub size: ButtonSize,
    /// Emits no clicks and paints the M3 disabled alphas.
    pub disabled: bool,
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> Default for IconButton<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            icon: Icon::Settings,
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::M,
            disabled: false,
            on_click: None,
        }
    }
}

/// `.t-ibtn` icon button: a circle at rest that morphs into a squircle when
/// `toggled` (radius `diameter * 0.3`), flips
/// the glyph to `IconStyle::Filled`, and takes the `primary` fill. The morph
/// runs on one `Spring::SPATIAL` progress channel so radius and smoothing move
/// together; a pointer press pre-tightens toward the same squircle on
/// `Spring::SPATIAL_FAST` (the `.t-btn` press affordance).
pub fn icon_button<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
    spec: IconButton<M>,
) -> Element<M> {
    crate::require_key(spec.key, "icon_button");
    let d = spec.size.height();
    let p = anim.spring(
        spec.key.child("toggle"),
        f32::from(u8::from(spec.toggled)),
        Spring::SPATIAL,
    );
    let press = anim.spring(
        spec.key.child("press"),
        f32::from(u8::from(interaction.is_pressed(spec.key))),
        Spring::SPATIAL_FAST,
    );
    let morph = p.max(press);

    let (bg, fg, border) = if spec.disabled {
        let (container, content, outline) = disabled_colors(spec.tone, theme);
        (container.unwrap_or(Rgba::TRANSPARENT), content, outline)
    } else if spec.toggled {
        (
            Rgba::from_color(theme.scheme.primary),
            Rgba::from_color(theme.scheme.on_primary),
            None,
        )
    } else {
        let (bg, fg) = icon_tone_colors(spec.tone, theme);
        let outline =
            (spec.tone == ButtonTone::Outlined).then(|| Rgba::from_color(theme.scheme.outline));
        (bg, fg, outline)
    };

    // r = d/2 at rest → a squircle when toggled; 0 → 0.6 smoothing.
    let toggled_r = (d * metric::button::TOGGLED_RATIO).round();
    let radius = (d * 0.5) + (toggled_r - d * 0.5) * morph;
    let smoothing = CORNER_SMOOTHING * morph;
    let glyph_style =
        if spec.toggled || spec.icon.prefers_filled() || spec.tone == ButtonTone::Filled {
            IconStyle::Filled
        } else {
            IconStyle::Outlined
        };
    let glyph_size = (d * 0.5).clamp(SIZE.icon_s, SIZE.icon_l);

    let mut el = box_()
        .id(spec.key)
        .size(d, d)
        .items_center()
        .justify_center()
        .rounded(radius)
        .smoothing(smoothing)
        .bg(bg)
        .child(icon(spec.icon, glyph_style, glyph_size, fg));

    if let Some(outline) = border {
        el = el.border(1.0, outline);
    }
    if !spec.disabled && spec.on_click.is_some() {
        el = el.state_layers(bg, fg).press_scale(PRESS_SCALE);
    }
    if let Some(click) = spec.on_click.filter(|_| !spec.disabled) {
        el = el.on_click(click);
    }
    el
}

// ── chip ─────────────────────────────────────────────────────────────────────

/// Behavior of a [`chip`]: selectable filter or read-only status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChipKind {
    /// Selectable filter chip: `outline` hairline at rest, fills
    /// `secondary_container`/`on_secondary_container` and shows a check when
    /// `selected` (`.t-chip.on`).
    #[default]
    Filter,
    /// A picker's filter tag: like `Filter`, but the fill alone marks the
    /// selection, so its width never changes.
    Tag,
    /// Read-only neutral status on `surface_container_high`.
    StatusNeutral,
    /// Read-only warm status on `tertiary_container` ("Needs attention").
    StatusWarm,
    /// Read-only urgent status on `error_container`.
    StatusError,
}

/// Content and behavior of a [`chip`].
#[derive(Debug)]
pub struct Chip<M> {
    /// Hit-test key.
    pub key: NodeKey,
    pub label: String,
    /// Leading glyph; a selected `Filter` chip replaces it with `check`.
    pub icon: Option<Icon>,
    pub kind: ChipKind,
    /// `Filter` only — swaps the hairline for the `secondary_container` fill.
    pub selected: bool,
    pub on_click: Option<ClickHandler<M>>,
    /// Trailing `close` affordance with its own hit area (input-chip dismiss).
    pub on_dismiss: Option<ClickHandler<M>>,
}

impl<M> Default for Chip<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            label: String::new(),
            icon: None,
            kind: ChipKind::Filter,
            selected: false,
            on_click: None,
            on_dismiss: None,
        }
    }
}

/// `.t-chip` chip: filter chips carry an `outline` hairline until
/// `selected` swaps it for `secondary_container` + a leading `check`; status
/// chips are read-only container fills. `on_dismiss` adds a trailing `close`
/// hit area (`input` chips).
pub fn chip<M: 'static>(theme: &Theme, spec: Chip<M>) -> Element<M> {
    crate::require_key(spec.key, "chip");
    let s = &theme.scheme;
    let selectable =
        matches!(spec.kind, ChipKind::Filter | ChipKind::Tag) && spec.on_click.is_some();
    let (bg, fg, outlined) = match spec.kind {
        ChipKind::Filter | ChipKind::Tag if spec.selected => (
            Rgba::from_color(s.secondary_container),
            Rgba::from_color(s.on_secondary_container),
            false,
        ),
        ChipKind::Filter => (
            Rgba::TRANSPARENT,
            Rgba::from_color(s.on_surface_variant),
            true,
        ),
        ChipKind::Tag => (Rgba::TRANSPARENT, Rgba::from_color(s.on_surface), true),
        ChipKind::StatusNeutral => (
            Rgba::from_color(s.surface_container_high),
            Rgba::from_color(s.on_surface),
            false,
        ),
        ChipKind::StatusWarm => (
            Rgba::from_color(s.tertiary_container),
            Rgba::from_color(s.on_tertiary_container),
            false,
        ),
        ChipKind::StatusError => (
            Rgba::from_color(s.error_container),
            Rgba::from_color(s.on_error_container),
            false,
        ),
    };

    // A selected filter chip leads with the check mark (`.t-chip.on` + board
    // "leading check on selected"), replacing any caller-supplied icon.
    let lead = if spec.selected && spec.kind == ChipKind::Filter {
        Some(Icon::Check)
    } else {
        spec.icon
    };

    let chip_role = match spec.kind {
        ChipKind::Tag => "chip-tag",
        ChipKind::Filter => "chip-filter",
        ChipKind::StatusNeutral | ChipKind::StatusWarm | ChipKind::StatusError => "chip-status",
    };
    let mut el = row()
        .id(spec.key)
        .semantic_role(chip_role)
        .h(metric::chip::HEIGHT)
        .px(if spec.kind == ChipKind::Tag {
            metric::chip::TAG_PAD
        } else {
            metric::chip::PAD
        })
        .gap(metric::chip::GAP)
        .items_center()
        .rounded(metric::chip::RADIUS)
        .smoothing(CORNER_SMOOTHING)
        .bg(bg)
        .child_opt(lead.map(|ic| icon(ic, IconStyle::Outlined, SIZE.icon_s, fg)))
        .child(text(spec.label, TypeStyle::LABEL_L, fg));

    if outlined {
        let line = if spec.kind == ChipKind::Tag {
            s.outline_variant
        } else {
            s.outline
        };
        el = el.border(1.0, Rgba::from_color(line));
    }
    if selectable {
        el = el.state_layers(bg, fg).press_scale(PRESS_SCALE);
    }
    if let Some(click) = spec.on_click {
        el = el.on_click(click);
    }
    if let Some(dismiss) = spec.on_dismiss {
        let close = box_()
            .id(spec.key.child("chip dismiss"))
            .size(metric::chip::DISMISS, metric::chip::DISMISS)
            .items_center()
            .justify_center()
            .pill(metric::chip::DISMISS)
            .state_layers(Rgba::TRANSPARENT, fg)
            .press_scale(PRESS_SCALE)
            .on_click(dismiss)
            .child(icon(Icon::Close, IconStyle::Outlined, SIZE.icon_s, fg));
        el = el.child(close);
    }
    el
}

// ── toggle_tile ──────────────────────────────────────────────────────────────

/// Content and behavior of a [`toggle_tile`] Quick Settings tile.
#[derive(Debug)]
pub struct ToggleTile<M> {
    /// Hit-test and animation key.
    pub key: NodeKey,
    pub icon: Icon,
    pub title: String,
    /// Supporting line under the title (`.tile span`).
    pub subtitle: Option<String>,
    /// `primary`/`on_primary` when on, veil when off.
    pub on: bool,
    pub on_click: Option<ClickHandler<M>>,
    /// Trailing sub-page chevron with its own click handler (Wi-Fi → list).
    pub on_sub_page: Option<ClickHandler<M>>,
}

impl<M> Default for ToggleTile<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            icon: Icon::Wifi,
            title: String::new(),
            subtitle: None,
            on: false,
            on_click: None,
            on_sub_page: None,
        }
    }
}

/// Quick Settings `.tile`: a veil pill that morphs on `Spring::SPATIAL`
/// into a `primary` squircle when `on` — corners, fill, and content color
/// all run through `anim`. Carries icon, title and optional subtitle, and a trailing `chevron_right` with a separate handler when the
/// toggle owns a sub-page.
pub fn toggle_tile<M: 'static>(
    theme: &Theme,
    anim: &mut Animator,
    spec: ToggleTile<M>,
) -> Element<M> {
    crate::require_key(spec.key, "toggle_tile");
    let s = &theme.scheme;
    let h = metric::tile::HEIGHT;
    let (target_bg, target_fg, target_sub) = if spec.on {
        (
            Rgba::from_color(s.primary),
            Rgba::from_color(s.on_primary),
            Rgba::from_color(s.on_primary).with_alpha(metric::ink::SECONDARY),
        )
    } else {
        (
            theme.veil(),
            Rgba::from_color(s.on_surface),
            Rgba::from_color(s.on_surface_variant),
        )
    };
    let corners = anim.corners(
        spec.key.child("tile corner"),
        Corners::all(if spec.on {
            metric::tile::ON_RADIUS
        } else {
            h * 0.5
        }),
        Spring::SPATIAL,
    );
    let bg = anim.color(spec.key.child("tile bg"), target_bg, Spring::EFFECTS);
    let fg = anim.color(spec.key.child("tile fg"), target_fg, Spring::EFFECTS);

    let mut texts = col()
        .flex_1()
        // Without it a long line keeps the column as wide as itself.
        .min_w(0.0)
        .child(text(spec.title, TypeStyle::LABEL_L, fg).truncate());
    if let Some(sub) = spec.subtitle {
        texts = texts.child(text(sub, TypeStyle::BODY_S, target_sub).truncate());
    }

    let mut el = row()
        .id(spec.key)
        .h(h)
        .w_full()
        .p(Edges::new(
            0.0,
            metric::tile::PAD_END,
            0.0,
            metric::tile::PAD,
        ))
        .gap(metric::tile::GAP)
        .items_center()
        .rounded(corners)
        .smoothing(CORNER_SMOOTHING)
        .bg(bg)
        .child(icon(spec.icon, IconStyle::Outlined, SIZE.icon_l, fg))
        .child(texts);

    if let Some(sub_page) = spec.on_sub_page {
        let chevron = box_()
            .id(spec.key.child("tile chevron"))
            .size(metric::tile::DRILL, metric::tile::DRILL)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .pill(metric::tile::DRILL)
            .state_layers(Rgba::TRANSPARENT, fg)
            .press_scale(PRESS_SCALE)
            .on_click(sub_page)
            .child(icon(
                Icon::ChevronRight,
                IconStyle::Outlined,
                SIZE.icon_m,
                fg,
            ));
        el = el.child(chevron);
    }
    if spec.on_click.is_some() {
        el = el.state_layers(bg, fg).press_scale(PRESS_SCALE);
    }
    if let Some(click) = spec.on_click {
        el = el.on_click(click);
    }
    el
}

// ── segmented ────────────────────────────────────────────────────────────────

/// Look of a [`segmented`] group (`.t-seg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SegmentedStyle {
    /// Cells on `surface_container_high`, `connected_end` outer radii.
    #[default]
    Standard,
    /// `.t-seg.l` — taller cells with pill ends.
    Large,
    /// `.t-seg.veil` — standard sizing, `theme.veil()` cells on Glass/scrim.
    Veil,
    /// `.t-seg.l.veil` — Large sizing with
    /// `theme.veil()` cells for Glass/Thick/scrim surfaces.
    LargeVeil,
}

impl SegmentedStyle {
    fn height(self) -> f32 {
        match self {
            Self::Large | Self::LargeVeil => metric::segmented::HEIGHT_LARGE,
            _ => metric::segmented::HEIGHT,
        }
    }

    fn end_radius(self) -> f32 {
        match self {
            Self::Large | Self::LargeVeil => self.height() * 0.5,
            _ => RADII.connected_end,
        }
    }

    fn font(self) -> TypeStyle {
        match self {
            Self::Large | Self::LargeVeil => TypeStyle::TITLE_M,
            _ => TypeStyle::LABEL_L,
        }
    }

    /// Unselected-cell fill: veil on Glass/Thick/scrim, container elsewhere.
    fn cell_fill(self, theme: &Theme) -> Rgba {
        match self {
            Self::Veil | Self::LargeVeil => theme.veil(),
            _ => Rgba::from_color(theme.scheme.surface_container_high),
        }
    }
}

/// One cell of a [`segmented`] group.
#[derive(Debug)]
pub struct SegmentedItem<M> {
    /// Leading glyph.
    pub icon: Option<Icon>,
    pub label: Option<String>,
    pub on_click: Option<ClickHandler<M>>,
}

/// `.t-seg` connected button group: `flex:1` cells with a small gap and
/// [`connected_corners`] joins. A group of six or more cells pads them less, so
/// a row of short presets fits a narrow panel. The
/// `selected` cell paints `primary`/`on_primary` (`.on`); unselected cells
/// take the style fill — `surface_container_high`, or `theme.veil()` on Glass.
pub fn segmented<M: 'static>(
    key: impl Into<NodeKey>,
    style: SegmentedStyle,
    selected: Option<usize>,
    theme: &Theme,
    items: Vec<SegmentedItem<M>>,
) -> Element<M> {
    let group_key = key.into();
    let s = &theme.scheme;
    let count = items.len();
    let h = style.height();
    let end = style.end_radius();
    let pad = if count as f32 >= metric::segmented::DENSE_FROM {
        metric::segmented::PAD_DENSE
    } else {
        metric::segmented::PAD
    };

    let cells = items.into_iter().enumerate().map(|(i, item)| {
        let cell_key = group_key.child(("seg cell", i));
        let on = selected == Some(i);
        let (bg, fg) = if on {
            (Rgba::from_color(s.primary), Rgba::from_color(s.on_primary))
        } else {
            (style.cell_fill(theme), Rgba::from_color(s.on_surface))
        };
        let mut cell = row()
            .id(cell_key)
            .h(h)
            .flex_1()
            .px(pad)
            .gap(metric::button::GAP)
            .items_center()
            .justify_center()
            .rounded(Corners(connected_corners(i, count, end)))
            .smoothing(CORNER_SMOOTHING)
            .bg(bg)
            .child_opt(
                item.icon
                    .map(|ic| icon(ic, IconStyle::Outlined, SIZE.icon_m, fg)),
            )
            .child_opt(item.label.map(|l| text(l, style.font(), fg)));
        if let Some(click) = item.on_click {
            cell = cell
                .state_layers(bg, fg)
                .press_scale(PRESS_SCALE)
                .on_click(click);
        }
        cell
    });

    row()
        .id(group_key)
        .w_full()
        .gap(metric::segmented::GAP)
        .children(cells)
}

/// Animated [`segmented`] connected button group: the selected cell's fill,
/// ink, and corners morph smoothly through `anim` — unselected cells keep tight
/// [`connected_corners`] joins while the active cell springs open into a full
/// pill (`Spring::SPATIAL_EXPRESSIVE_FAST`). Settles to 0 fps at rest.
pub fn segmented_animated<M: 'static>(
    key: impl Into<NodeKey>,
    style: SegmentedStyle,
    selected: Option<usize>,
    theme: &Theme,
    anim: &mut Animator,
    items: Vec<SegmentedItem<M>>,
) -> Element<M> {
    let group_key = key.into();
    let s = &theme.scheme;
    let count = items.len();
    let h = style.height();
    let end = style.end_radius();
    let pad = if count as f32 >= metric::segmented::DENSE_FROM {
        metric::segmented::PAD_DENSE
    } else {
        metric::segmented::PAD
    };

    let cells = items.into_iter().enumerate().map(|(i, item)| {
        let cell_key = group_key.child(("seg cell", i));
        let on = selected == Some(i);
        let (target_bg, target_fg) = if on {
            (Rgba::from_color(s.primary), Rgba::from_color(s.on_primary))
        } else {
            (style.cell_fill(theme), Rgba::from_color(s.on_surface))
        };
        let target_corners = if on {
            Corners::all(h * 0.5)
        } else {
            Corners(connected_corners(i, count, end))
        };
        let bg = anim.color(cell_key.child("seg bg"), target_bg, Spring::EFFECTS);
        let fg = anim.color(cell_key.child("seg fg"), target_fg, Spring::EFFECTS);
        let corners = anim.corners(
            cell_key.child("seg corner"),
            target_corners,
            Spring::SPATIAL_EXPRESSIVE_FAST,
        );
        let mut cell = row()
            .id(cell_key)
            .h(h)
            .flex_1()
            .px(pad)
            .gap(metric::button::GAP)
            .items_center()
            .justify_center()
            .rounded(corners)
            .smoothing(CORNER_SMOOTHING)
            .bg(bg)
            .child_opt(
                item.icon
                    .map(|ic| icon(ic, IconStyle::Outlined, SIZE.icon_m, fg)),
            )
            .child_opt(item.label.map(|l| text(l, style.font(), fg)));
        if let Some(click) = item.on_click {
            cell = cell
                .state_layers(bg, fg)
                .press_scale(PRESS_SCALE)
                .on_click(click);
        }
        cell
    });

    row()
        .id(group_key)
        .w_full()
        .gap(metric::segmented::GAP)
        .children(cells)
}

/// Wrapping horizontal strip of [`chip`] elements with consistent spacing.
pub fn chip_strip<M: 'static>(chips: impl IntoIterator<Item = Element<M>>) -> Element<M> {
    row()
        .w_full()
        .wrap()
        .gap(metric::button::GAP)
        .children(chips)
}
