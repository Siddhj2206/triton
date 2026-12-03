//! The [`toast_card`] notification: floating toast or notification-center
//! row, with dismiss routing kept apart from activation.

use crate::MaterialExt;
use crate::Theme;
use crate::theme::StateLayerExt;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::metric;
use triton_design::shape::{CORNER_SMOOTHING, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::anim::Animator;
use triton_engine::style::{Corners, Edges, Rgba};
use triton_engine::ui::{
    ClickHandler, Element, InteractionState, NodeKey, box_, col, icon, image, row, text,
};

use crate::button::{Button, ButtonTone, button};
use crate::chrome::{icon_disc, wave_avatar, wave_avatar_image};
use crate::progress::{Progress, wavy_progress};

// ── Toast card ───────────────────────────────────────────────────────────────

/// Board `.nc` translucency for a critical card: `error_container` at 78%
/// keeps the compositor blur working underneath, exactly like the reference's
/// `rgb(147 0 10 / .78)`.
const CRITICAL_FILL_ALPHA: f32 = metric::toast::CRITICAL_ALPHA;

/// Visual family of a [`toast_card`] (Notifications board card types).
#[derive(Debug, Clone, PartialEq)]
pub enum ToastVariant {
    /// Glass fill, `on_surface` / `on_surface_variant` content — auto-dismiss
    /// timing is the caller's timer.
    Standard,
    /// `error_container` fill at 78% over the same Glass blur +
    /// `on_error_container` content; stays until dismissed and ignores DND.
    Critical,
    /// Live transfer/install card: composes [`crate::wavy_progress`] plus a
    /// percent readout. `label` replaces the auto `{value}%` text when set.
    Progress { value: f32, label: Option<String> },
}

/// Optional leading identity element of a [`toast_card`] (the `.hx`
/// wave avatar for contacts or a `.t-ic` app icon disc).
#[derive(Debug, Clone, PartialEq)]
pub enum ToastIdentity {
    /// Contact initials on a 9-lobe `tertiary_container` Wave.
    Initials(String),
    /// App glyph on a `secondary_container` disc (app/file icons are circles,
    /// never Waves).
    AppIcon(Icon),
    /// The application's own icon, inside a veil disc.
    AppImage(
        triton_engine::image::ImageId,
        triton_engine::image::ImageStyle,
    ),
    /// Contact photo / album art clipped to the Wave.
    Image(
        triton_engine::image::ImageId,
        triton_engine::image::ImageStyle,
    ),
}

/// Content and behavior of a [`toast_card`] notification (`.nc`).
pub struct ToastCard<M> {
    /// Hit-test + hover-pause key; the card is marked [`Element::hoverable`]
    /// so `InteractionState::is_hovered_within(key)` stays true over its child
    /// buttons.
    pub key: NodeKey,
    /// Fixed card width in logical px.
    pub width: f32,
    pub variant: ToastVariant,
    pub identity: Option<ToastIdentity>,
    /// Headline (`.nc .hd b`).
    pub title: Option<String>,
    /// `on_surface_variant` timestamp (`.nc .hd span`).
    pub timestamp: Option<String>,
    /// `on_surface_variant` body copy (`.nc .bd`, wraps).
    pub body: Option<String>,
    /// The action row: ordinary [`button`]s at size `M`. On a critical card
    /// a `Filled` action is drawn `Inverse`; an `Accept` among them shares
    /// the row's width with the others (a call's answers).
    pub actions: Vec<Button<M>>,
    /// Renders the dedicated `close` button in the header; its click
    /// emits this message without triggering `on_activate`.
    pub on_dismiss: Option<ClickHandler<M>>,
    /// Card-body activation (tap to open the app). Never fires from the
    /// dismiss or action buttons — dispatch routes the click to the deepest
    /// hit target only.
    pub on_activate: Option<ClickHandler<M>>,
    /// A row in a list rather than a floating toast: veil fill, tighter
    /// corners, no shadow and no identity.
    pub row: bool,
    /// Ring the card as the keyboard's selection.
    pub selected: bool,
    /// Lines of body before it is cut off.
    pub body_lines: u8,
    /// Anything under the body, such as a reply field.
    pub extra: Option<Element<M>>,
}

impl<M> Default for ToastCard<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            width: metric::toast::WIDTH,
            variant: ToastVariant::Standard,
            identity: None,
            title: None,
            timestamp: None,
            body: None,
            actions: Vec::new(),
            on_dismiss: None,
            on_activate: None,
            row: false,
            selected: false,
            body_lines: 2,
            extra: None,
        }
    }
}

impl<M> std::fmt::Debug for ToastCard<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToastCard")
            .field("key", &self.key)
            .field("width", &self.width)
            .field("variant", &self.variant)
            .field("identity", &self.identity)
            .field("title", &self.title)
            .field("timestamp", &self.timestamp)
            .field("body", &self.body)
            .field("actions", &self.actions.len())
            .field("on_dismiss", &self.on_dismiss.is_some())
            .field("on_activate", &self.on_activate.is_some())
            .field("row", &self.row)
            .field("selected", &self.selected)
            .field("body_lines", &self.body_lines)
            .field("extra", &self.extra.is_some())
            .finish()
    }
}

/// Title, time and the close button, as tall as the button so nothing moves
/// when it appears. The title gives way to the other two.
fn toast_header<M: 'static>(
    key: NodeKey,
    title: Option<String>,
    timestamp: Option<String>,
    on_dismiss: Option<ClickHandler<M>>,
    (content, muted): (Rgba, Rgba),
) -> Element<M> {
    let title = title.map(|title| text(title, TypeStyle::LABEL_L, content).truncate());
    let mut header = row()
        .w_full()
        .h(metric::toast::DISMISS)
        .gap(metric::toast::HEADER_GAP)
        .items_center()
        .child(row().flex_1().min_w(0.0).child_opt(title));
    if let Some(time) = timestamp {
        header = header.child(text(time, TypeStyle::BODY_S, muted));
    }
    if let Some(dismiss) = on_dismiss {
        header = header.child(
            box_()
                .id(key.child("toast dismiss"))
                .size(metric::toast::DISMISS, metric::toast::DISMISS)
                .items_center()
                .justify_center()
                .pill(metric::toast::DISMISS)
                .state_layers(Rgba::TRANSPARENT, content)
                .on_click(dismiss)
                .child(icon(Icon::Close, IconStyle::Outlined, SIZE.icon_s, muted)),
        );
    }
    header
}

/// Material 3 Futura notification card (`.nc`): a Glass floating surface with
/// the board's asymmetric corners — round everywhere except a tight
/// bottom-right (`Corners` order `tl, tr, br, bl`), the corner that points
/// away from the screen edge the toast arrived from.
///
/// The card is [`Element::input_opaque`] (a press on the card can never
/// release onto surfaces beneath) and `hoverable`, so
/// `InteractionState::is_hovered_within` can pause the auto-dismiss timer even while the
/// pointer is over the dismiss or action buttons.
pub fn toast_card<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
    spec: ToastCard<M>,
) -> Element<M> {
    crate::require_key(spec.key, "toast_card");
    let s = &theme.scheme;
    let critical = matches!(spec.variant, ToastVariant::Critical);
    let (content, muted) = if critical {
        (
            Rgba::from_color(s.on_error_container),
            Rgba::from_color(s.on_error_container),
        )
    } else {
        (
            Rgba::from_color(s.on_surface),
            Rgba::from_color(s.on_surface_variant),
        )
    };
    let identity_w = if spec.identity.is_some() && !spec.row {
        metric::toast::IDENTITY + metric::toast::GAP
    } else {
        0.0
    };

    let (radius, tail) = if spec.row {
        (metric::toast::ROW_RADIUS, metric::toast::ROW_TAIL)
    } else {
        (metric::toast::RADIUS, metric::toast::TAIL)
    };
    let mut card = row().id(spec.key).hoverable().input_opaque().w(spec.width);
    card = if spec.row {
        card.bg(theme.veil())
    } else {
        card.material(Material::Glass, theme)
            .shadow(ShadowToken::FLOATING)
    };
    card = card
        // The tight corner is bottom-right.
        .rounded(Corners::each(radius, radius, tail, radius))
        .smoothing(CORNER_SMOOTHING)
        .p(Edges::all(metric::toast::PAD))
        .gap(metric::toast::GAP);
    if critical {
        // Keep Glass's blur + highlight + hairline, swap the tint.
        let alpha = if spec.row { 1.0 } else { CRITICAL_FILL_ALPHA };
        card = card.bg(Rgba::from_color(s.error_container).with_alpha(alpha));
    }
    if spec.selected {
        card = card.border(metric::selection::RING, Rgba::from_color(s.primary));
    }
    if let Some(activate) = spec.on_activate {
        card = card.on_click(activate);
    }

    card = card.child_opt(
        spec.identity
            .filter(|_| !spec.row)
            .map(|identity| toast_identity(identity, critical, theme)),
    );

    let hd = toast_header(
        spec.key,
        spec.title,
        spec.timestamp,
        spec.on_dismiss,
        (content, muted),
    );

    let mut tx = col().flex_1().min_w(0.0).gap(2.0).child(hd);
    if let Some(body) = spec.body {
        let height = f32::from(spec.body_lines) * metric::toast::LINE;
        tx = tx.child(
            box_()
                .max_h(height)
                .clip()
                .child(text(body, TypeStyle::BODY_S, muted).text_wrap()),
        );
    }

    if let ToastVariant::Progress { value, label } = spec.variant {
        // Bar spans the text column minus the readout and its gap.
        let bar_w =
            (spec.width - 2.0 * metric::toast::PAD - identity_w - metric::toast::READOUT).max(24.0);
        let status = label.unwrap_or_else(|| format!("{:.0}%", value.clamp(0.0, 1.0) * 100.0));
        tx = tx.child(
            row()
                .gap(metric::toast::READOUT_GAP)
                .items_center()
                .m(Edges::new(8.0, 0.0, 0.0, 0.0))
                .child(wavy_progress(
                    spec.key.child("toast progress"),
                    bar_w,
                    metric::toast::PROGRESS_STROKE,
                    Progress::Determinate(value),
                    theme,
                    anim,
                ))
                .child(text(status, TypeStyle::BODY_S, muted)),
        );
    }

    tx = tx.child_opt(spec.extra);
    if !spec.actions.is_empty() {
        tx = tx.child(toast_actions(
            spec.actions,
            critical,
            theme,
            interaction,
            anim,
        ));
    }

    card.child(tx)
}

fn toast_identity<M>(identity: ToastIdentity, critical: bool, theme: &Theme) -> Element<M> {
    let s = &theme.scheme;
    let size = metric::toast::IDENTITY;
    match identity {
        ToastIdentity::Initials(initials) => wave_avatar(initials, size, theme),
        ToastIdentity::AppIcon(glyph) => {
            // Inverted on the error container, where a neutral disc is lost.
            let (disc, ink) = if critical {
                (s.on_error_container, s.error_container)
            } else {
                (s.secondary_container, s.on_secondary_container)
            };
            icon_disc(glyph, size, disc, ink)
        }
        ToastIdentity::Image(id, style) => wave_avatar_image(id, style, size),
        ToastIdentity::AppImage(id, style) => box_()
            .size(size, size)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .pill(size)
            .bg(theme.veil())
            .child(image(id, style).size(SIZE.icon_l, SIZE.icon_l)),
    }
}

fn toast_actions<M: 'static>(
    actions: Vec<Button<M>>,
    critical: bool,
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
) -> Element<M> {
    // A call's two answers share the width between them.
    let split = actions.iter().any(|a| a.tone == ButtonTone::Accept);
    let mut row_el = row()
        .w_full()
        .gap(metric::toast::GAP_ACTIONS)
        .items_center()
        .m(Edges::new(metric::toast::GAP_ACTIONS, 0.0, 0.0, 0.0));
    for mut action in actions {
        if critical && action.tone == ButtonTone::Filled {
            action.tone = ButtonTone::Inverse;
        }
        let el = button(theme, interaction, anim, action);
        row_el = row_el.child(if split { el.flex_1() } else { el });
    }
    row_el
}
