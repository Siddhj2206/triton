//! Bar chrome and identity pieces: the spring-morphing workspace [`pill`],
//! [`status_pill`] / [`overflow_pill`] bar chrome, the `.t-ic` [`icon_disc`],
//! the Wave [`wave_avatar`], notification [`badge`]s, [`keycap`]s, and the
//! [`hint_strip`] of key hints.

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::metric;
use triton_design::motion::PRESS_SCALE;
use triton_design::motion::Spring;
use triton_design::shape::{CORNER_SMOOTHING, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::anim::Animator;
use triton_engine::image::{ImageId, ImageStyle};
use triton_engine::style::{Edges, FontSpec, Rgba, Theme};
use triton_engine::ui::{ClickHandler, Element, NodeKey, box_, col, icon, image, row, text};

// ── Workspace pill ───────────────────────────────────────────────────────────

/// Animation channel salts: XOR is a bijection, so channels derived from the
/// caller's `NodeKey` can never collide with each other or across pills.
const PILL_MORPH_SALT: u64 = 0x7773_5f6d_6f72_7068; // "ws_morph"
const PILL_BG_SALT: u64 = 0x7773_5f62_675f_0001; // "ws_bg"
const PILL_FG_SALT: u64 = 0x7773_5f66_675f_0002; // "ws_fg"
const STAT_BG_SALT: u64 = 0x7374_6174_5f62_6700; // "stat_bg"
const STAT_FG_SALT: u64 = 0x7374_6174_5f66_6700; // "stat_fg"

/// `.ws` workspace pill: a bare number that stretches into a filled pill when
/// active. The width rides a `SPATIAL_FAST` channel keyed by `key` inside
/// `anim`, while the transparent → `primary` color swap runs on
/// non-overshooting `EFFECTS_FAST` channels (spatial springs may overshoot;
/// colors must not).
///
/// The label is the Jost `WORKSPACE` numeral role.
pub fn pill<M: 'static>(
    key: impl Into<NodeKey>,
    label: impl Into<String>,
    active: bool,
    theme: &Theme,
    anim: &mut Animator,
    on_click: impl Fn() -> M + 'static,
) -> Element<M> {
    let key = key.into();
    let m = anim.spring(
        NodeKey(key.0 ^ PILL_MORPH_SALT),
        f32::from(u8::from(active)),
        Spring::SPATIAL_FAST,
    );
    let h = metric::bar::WORKSPACE;
    let w = h + (metric::bar::WORKSPACE_ACTIVE - h) * m;
    let (bg_t, fg_t) = if active {
        (
            Rgba::from_color(theme.scheme.primary),
            Rgba::from_color(theme.scheme.on_primary),
        )
    } else {
        (
            // A bare number: transparent, in the hue it hovers towards.
            Rgba::from_color(theme.scheme.on_surface_variant).with_alpha(0.0),
            Rgba::from_color(theme.scheme.on_surface_variant),
        )
    };
    let bg = anim.color(NodeKey(key.0 ^ PILL_BG_SALT), bg_t, Spring::EFFECTS_FAST);
    let fg = anim.color(NodeKey(key.0 ^ PILL_FG_SALT), fg_t, Spring::EFFECTS_FAST);

    box_()
        .id(key)
        .size(w, h)
        .items_center()
        .justify_center()
        .rounded(h * 0.5)
        .smoothing(0.0)
        .bg(bg)
        .hover_bg(layered(bg, fg, STATE_LAYER.hover))
        .press_bg(layered(bg, fg, STATE_LAYER.press))
        .press_scale(PRESS_SCALE)
        .on_click(on_click)
        .child(text(label, TypeStyle::WORKSPACE, fg))
}

/// A state layer over `bg`, which may be see-through.
fn layered(bg: Rgba, ink: Rgba, opacity: f32) -> Rgba {
    if bg.a < opacity {
        ink.with_alpha(opacity)
    } else {
        bg.over(ink, opacity)
    }
}

// ── Status pill ──────────────────────────────────────────────────────────────

/// Severity tone of a `.stat` bar status pill ("blue fine, rust off, red
/// urgent" — `BarStates` board). Color swaps animate through `anim`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillStatus {
    /// Unadorned `veil`/`on_surface` — the quiet resting state on Glass.
    Neutral,
    /// `primary_container`/`on_primary_container` — the default `.stat`.
    Primary,
    /// `tertiary_container`/`on_tertiary_container` — needs attention.
    Attention,
    /// `error_container`/`on_error_container` — urgent.
    Urgent,
    /// `primary`/`on_primary` — what it opens is open.
    Open,
}

impl PillStatus {
    fn colors(self, theme: &Theme) -> (Rgba, Rgba) {
        let (bg, fg) = match self {
            Self::Neutral => return (theme.veil(), Rgba::from_color(theme.scheme.on_surface)),
            Self::Primary => (
                theme.scheme.primary_container,
                theme.scheme.on_primary_container,
            ),
            Self::Attention => (
                theme.scheme.tertiary_container,
                theme.scheme.on_tertiary_container,
            ),
            Self::Open => (theme.scheme.primary, theme.scheme.on_primary),
            Self::Urgent => (
                theme.scheme.error_container,
                theme.scheme.on_error_container,
            ),
        };
        (Rgba::from_color(bg), Rgba::from_color(fg))
    }
}

/// `.stat` bar status pill: a bar-item-high pill (icons + battery cluster). Children are arbitrary rows/icons/text;
/// passing `on_click` adds the hover/press state layer and hit target.
pub fn status_pill<M: 'static>(
    key: impl Into<NodeKey>,
    status: PillStatus,
    theme: &Theme,
    anim: &mut Animator,
    on_click: Option<ClickHandler<M>>,
    children: impl IntoIterator<Item = Element<M>>,
) -> Element<M> {
    let key = key.into();
    let (bg_t, fg_t) = status.colors(theme);
    let bg = anim.color(NodeKey(key.0 ^ STAT_BG_SALT), bg_t, Spring::EFFECTS_FAST);
    let fg = anim.color(NodeKey(key.0 ^ STAT_FG_SALT), fg_t, Spring::EFFECTS_FAST);

    let mut el = row()
        .id(key)
        .h(metric::bar::ITEM)
        .px(metric::bar::STATUS_PAD)
        .gap(metric::bar::STATUS_GAP)
        .items_center()
        .rounded(metric::bar::ITEM * 0.5)
        .smoothing(0.0)
        .bg(bg)
        .children(children);
    if let Some(click) = on_click {
        el = el
            .hover_bg(bg.over(fg, STATE_LAYER.hover))
            .press_bg(bg.over(fg, STATE_LAYER.press))
            .press_scale(PRESS_SCALE)
            .on_click(click);
    }
    el
}

/// "N more" overflow pill for collapsed bar/toast content: `more_horiz` icon
/// plus a `{hidden} more` count on a quiet `veil` pill.
pub fn overflow_pill<M: 'static>(
    key: impl Into<NodeKey>,
    hidden: usize,
    theme: &Theme,
    on_click: impl Fn() -> M + 'static,
) -> Element<M> {
    let bg = theme.veil();
    let fg = Rgba::from_color(theme.scheme.on_surface_variant);
    row()
        .id(key)
        .h(SIZE.control_s)
        .px(metric::overflow::PAD)
        .gap(metric::button::GAP)
        .items_center()
        .rounded(SIZE.control_s * 0.5)
        .smoothing(0.0)
        .bg(bg)
        .hover_bg(bg.over(fg, STATE_LAYER.hover))
        .press_bg(bg.over(fg, STATE_LAYER.press))
        .press_scale(PRESS_SCALE)
        .on_click(on_click)
        .child(icon(Icon::Stacks, IconStyle::Outlined, SIZE.icon_s, fg))
        .child(text(format!("{hidden} more"), TypeStyle::LABEL_L, fg))
}

// ── Icon disc ────────────────────────────────────────────────────────────────

/// `.t-ic` icon disc: `secondary_container` circle with an
/// `on_secondary_container` glyph — the standard list-row leading icon.
pub fn icon_disc<M>(glyph: Icon, theme: &Theme) -> Element<M> {
    icon_disc_styled(
        glyph,
        metric::disc::SIZE,
        theme.scheme.secondary_container,
        theme.scheme.on_secondary_container,
    )
}

/// [`icon_disc`] with a custom diameter and colors (e.g. call-toast accept
/// disc, app-icon swatch). The glyph scales with the disc.
pub fn icon_disc_styled<M>(
    glyph: Icon,
    diameter: f32,
    bg: impl Into<Rgba>,
    fg: impl Into<Rgba>,
) -> Element<M> {
    box_()
        .size(diameter, diameter)
        .items_center()
        .justify_center()
        .rounded(diameter * 0.5)
        .smoothing(0.0)
        .bg(bg)
        .child(icon(
            glyph,
            IconStyle::Outlined,
            (diameter * 0.5).clamp(SIZE.icon_s, SIZE.icon_xl),
            fg,
        ))
}

// ── Wave avatar ──────────────────────────────────────────────────────────────

/// 9-lobe Wave identity avatar: `tertiary_container` Wave SDF fill carrying
/// Jost 600 initials — never a circle (Wave = identity only: avatars, album
/// art, launcher, loading).
pub fn wave_avatar<M>(initials: impl Into<String>, diameter: f32, theme: &Theme) -> Element<M> {
    box_()
        .size(diameter, diameter)
        .items_center()
        .justify_center()
        .wave()
        .bg(Rgba::from_color(theme.scheme.tertiary_container))
        .child(text(
            initials,
            FontSpec::display(diameter * 0.375).weight(600),
            Rgba::from_color(theme.scheme.on_tertiary_container),
        ))
}

/// Image variant of [`wave_avatar`] (contact photo, album art): the image is
/// wave-clipped on the GPU (`IMAGE_CLIP_WAVE`), `Cover` fit by default.
pub fn wave_avatar_image<M>(id: ImageId, style: ImageStyle, diameter: f32) -> Element<M> {
    image(id, style).size(diameter, diameter).wave()
}

// ── Badges ───────────────────────────────────────────────────────────────────

/// Unread marker attached to a host element's top-right corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Badge {
    /// Small `tertiary` dot ringed of the parent surface color so it
    /// reads through whatever the host paints underneath.
    Dot(Rgba),
    /// `tertiary`/`on_tertiary` count pill; counts above 99 render `99+`.
    Count(u32),
}

/// Standalone badge element for callers that position it themselves. Most
/// hosts want [`badged`], which overlays the top-right corner automatically.
pub fn badge<M>(kind: Badge, theme: &Theme) -> Element<M> {
    let tertiary = Rgba::from_color(theme.scheme.tertiary);
    match kind {
        Badge::Dot(ring) => box_()
            .size(metric::badge::DOT, metric::badge::DOT)
            .rounded(metric::badge::DOT * 0.5)
            .smoothing(0.0)
            .bg(tertiary)
            .border(metric::badge::RING, ring),
        Badge::Count(count) => {
            let label = if count > 99 {
                "99+".to_owned()
            } else {
                count.to_string()
            };
            box_()
                .min_w(metric::badge::COUNT)
                .h(metric::badge::COUNT)
                .px(4.0)
                .items_center()
                .justify_center()
                .rounded(metric::badge::COUNT * 0.5)
                .smoothing(0.0)
                .bg(tertiary)
                .child(text(
                    label,
                    FontSpec::ui(11.0).weight(700),
                    Rgba::from_color(theme.scheme.on_tertiary),
                ))
        }
    }
}

/// Wrap `host` with a [`Badge`] on its top-right corner (the board's unread
/// placement on the notification bell).
pub fn badged<M>(host: Element<M>, kind: Badge, theme: &Theme) -> Element<M> {
    let margin = match kind {
        Badge::Dot(_) => Edges::new(2.0, 2.0, 0.0, 0.0),
        Badge::Count(_) => Edges::new(-4.0, -2.0, 0.0, 0.0),
    };
    box_().child(host).child(
        box_()
            .absolute()
            .inset_all(0.0)
            .items_start()
            .justify_end()
            .child(badge(kind, theme).m(margin)),
    )
}

// ── Keycaps & hint bar ───────────────────────────────────────────────────────

/// Visual treatment of a [`keycap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeycapStyle {
    /// `.t-kbd` flat: JetBrains Mono with an inset 1px border.
    Flat,
    /// `.kc` 3-D settings keycap: `surface_container_high` with
    /// a 2px darker bottom edge strip.
    Raised,
}

/// Single keyboard keycap (`.t-kbd` / `.kc u`). Text is `on_surface`; the flat
/// variant is transparent with an inset border, the raised variant paints a
/// `surface_container_high` body over a darker 2px bottom strip.
pub fn keycap<M>(label: impl Into<String>, style: KeycapStyle, theme: &Theme) -> Element<M> {
    let on_surface = Rgba::from_color(theme.scheme.on_surface);
    match style {
        KeycapStyle::Flat => box_()
            .min_w(metric::keycap::SIZE)
            .h(metric::keycap::SIZE)
            .px(metric::keycap::PAD)
            .items_center()
            .justify_center()
            .rounded(metric::keycap::RADIUS)
            .smoothing(CORNER_SMOOTHING)
            .border(1.0, on_surface.with_alpha(0.35))
            .child(text(
                label,
                FontSpec::mono(metric::keycap::FONT).weight(600),
                on_surface,
            )),
        KeycapStyle::Raised => col()
            .min_w(metric::keycap::SIZE_RAISED)
            .h(metric::keycap::SIZE_RAISED)
            .items_stretch()
            .rounded(metric::keycap::RADIUS)
            .smoothing(CORNER_SMOOTHING)
            .bg(Rgba::from_color(theme.scheme.surface_container_high))
            .child(
                box_()
                    .flex_1()
                    .px(metric::keycap::PAD)
                    .items_center()
                    .justify_center()
                    .child(text(
                        label,
                        FontSpec::mono(metric::keycap::FONT).weight(500),
                        on_surface,
                    )),
            )
            .child(
                box_()
                    .h(2.0)
                    .rounded([0.0, 0.0, metric::keycap::RADIUS, metric::keycap::RADIUS])
                    .smoothing(CORNER_SMOOTHING)
                    .bg(Rgba::from_color(theme.scheme.outline_variant)),
            ),
    }
}

/// A piece of one key cap: a named key as a glyph, or a word or letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapPart {
    Glyph(Icon),
    Word(&'static str),
}

/// One thing a surface's keys do. Combinations and pairs share one cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHint {
    pub cap: Vec<CapPart>,
    /// A verb in sentence case.
    pub does: String,
}

impl KeyHint {
    pub fn new(cap: &[CapPart], does: impl Into<String>) -> Self {
        Self {
            cap: cap.to_vec(),
            does: does.into(),
        }
    }
}

/// The glass strip that stands outside a keyboard surface and says what its
/// keys do: the main action first, leaving it last, four at most.
pub fn hint_strip<M>(hints: &[KeyHint], theme: &Theme) -> Element<M> {
    use metric::hints as m;
    let ink = Rgba::from_color(theme.scheme.on_surface);
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let cap = |parts: &[CapPart]| {
        let mut cap = row()
            .h(m::CAP)
            .min_w(m::CAP)
            .px(m::CAP_PAD)
            .gap(m::CAP_GAP)
            .items_center()
            .justify_center()
            .rounded(m::CAP_RADIUS)
            .smoothing(CORNER_SMOOTHING)
            .bg(theme.veil_hi());
        for part in parts {
            cap = cap.child(match *part {
                CapPart::Glyph(which) => icon(which, IconStyle::Outlined, m::GLYPH, ink),
                CapPart::Word(word) => text(word, FontSpec::ui(m::FONT).weight(600), ink),
            });
        }
        cap
    };
    row()
        .h(m::HEIGHT)
        .p(Edges::new(0.0, m::PAD_RIGHT, 0.0, m::PAD_LEFT))
        .gap(m::GAP)
        .items_center()
        .material(Material::Glass, theme)
        .rounded(m::HEIGHT / 2.0)
        .smoothing(0.0)
        .shadow(ShadowToken::FLOATING)
        .children(hints.iter().map(|hint| {
            row()
                .gap(m::LABEL_GAP)
                .items_center()
                // Without a cap it is only words, such as a place in a list.
                .child_opt((!hint.cap.is_empty()).then(|| cap(&hint.cap)))
                .child(text(hint.does.clone(), TypeStyle::BODY_S, quiet))
        }))
}
