//! Shared fullscreen Material 3 Futura chrome for Mercury's standalone setup
//! apps: the Live ISO Installer (`triton installer`) and First-Boot OOBE
//! (`triton oobe`).
//!
//! Built directly from `triton-kit`'s window grammar (`nav_item`,
//! `page_heading`, `scroll_area`, `wave_avatar`, `tag`, `icon_button`) so the
//! installer and first-boot flow feel unmistakably like Triton.

use std::path::Path;

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{
    Edges, Element, FontSpec, NodeKey, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceSize,
    SurfaceSpec, ViewContext, box_, col, icon, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, NavItem, PillStatus, ScrollAreaOptions, ScrollExtent, TagSize,
    Theme, button, nav_item, page_heading, panel, scroll_area, tag, wave_avatar,
};

use crate::keys::KeyPress;
use crate::session::face::{self, rgba};
use crate::theme::backdrop::{self, Backdrop};

/// Floating setup window dimensions (clamped to smaller outputs).
pub const SHEET_WIDTH: f32 = 960.0;
pub const SHEET_HEIGHT: f32 = 640.0;
/// Width of the left step rail, matching Triton's Settings sidebar proportions.
pub const RAIL_WIDTH: f32 = 264.0;
/// Content pane inner horizontal padding.
pub const STAGE_PAD_X: f32 = 36.0;
/// Content pane inner vertical padding.
pub const STAGE_PAD_Y: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerTone {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Restart,
    ShutDown,
}

impl PowerAction {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Restart => "reboot",
            Self::ShutDown => "poweroff",
        }
    }
}

/// Trigger reboot or poweroff via systemd (no-op when `mock` is true).
pub fn run_power_action(action: PowerAction, mock: bool) {
    if mock {
        tracing::info!(action = action.verb(), "mock setup power action");
        return;
    }
    crate::util::run::detached("triton-setup-power", "systemctl", [action.verb()]);
}

/// Fullscreen layer-shell specs across all outputs: first output takes
/// exclusive keyboard focus, secondary outputs render the matching backdrop.
pub fn surface_specs(namespace: &str, outputs: &[(u32, String)]) -> Vec<(u32, SurfaceSpec)> {
    outputs
        .iter()
        .enumerate()
        .map(|(index, (id, name))| {
            let spec = SurfaceSpec {
                layer: SurfaceLayer::Top,
                anchor: SurfaceAnchor::TOP
                    | SurfaceAnchor::BOTTOM
                    | SurfaceAnchor::LEFT
                    | SurfaceAnchor::RIGHT,
                sizing: SurfaceSize::Stretch,
                keyboard: if index == 0 {
                    SurfaceKeyboard::Exclusive
                } else {
                    SurfaceKeyboard::None
                },
                namespace: namespace.to_owned(),
                exclusive_zone: -1,
                shaped_input: false,
                output: Some(name.clone()),
                ..SurfaceSpec::default()
            };
            (*id, spec)
        })
        .collect()
}

/// Load the kept greeter theme and backdrop when available, falling back to
/// Triton's default dark theme.
pub(crate) fn load_theme_and_backdrop() -> (Theme, Backdrop) {
    let dir = Path::new(backdrop::GREETER_DIR);
    let mut theme = backdrop::kept_theme(dir).unwrap_or_default();
    let backdrop = if let Some(kept) = backdrop::kept_wallpaper(dir, None) {
        if backdrop::kept_theme(dir).is_none() {
            theme = backdrop::theme_from(kept.image.seed);
        }
        Backdrop::Pending(kept.image.data)
    } else {
        Backdrop::None
    };
    (theme, backdrop)
}

/// One step entry in the left setup rail.
pub struct StepRailItem<M> {
    pub key: NodeKey,
    pub icon: Icon,
    pub label: &'static str,
    pub selected: bool,
    pub done: bool,
    pub detail: Option<String>,
    pub on_click: Option<ClickHandler<M>>,
}

/// What a setup screen renders inside the shared two-pane Triton window chrome.
pub struct SetupShell<'a, M> {
    pub root_key: &'static str,
    pub brand_tag: &'a str,
    pub mock: bool,
    pub rail: Vec<StepRailItem<M>>,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub error: Option<&'a str>,
    pub on_restart: M,
    pub on_shutdown: M,
    pub on_key: Box<dyn Fn(KeyPress) -> M>,
    pub body: Element<M>,
    pub footer_left: Vec<Element<M>>,
    pub footer_right: Vec<Element<M>>,
}

/// Render the fullscreen dimmed backdrop with Triton's two-pane Material 3
/// setup sheet: `surface_container_low` step rail on the left, `surface`
/// content stage with `page_heading`, `scroll_area`, and action bar on the right.
pub(crate) fn setup_screen<M: Clone + 'static>(
    theme: &Theme,
    backdrop: &Backdrop,
    ctx: &mut ViewContext<'_>,
    shell: SetupShell<'_, M>,
) -> Element<M> {
    let s = &theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let enter = face::ui_presence(ctx, shell.root_key, true);
    let on_key = shell.on_key;

    let mut root = box_()
        .id(NodeKey::named(shell.root_key))
        .size(width, height)
        .bg(rgba(s.surface))
        .on_surface_key(move |event| KeyPress::from_event(event).map(&on_key));

    root = backdrop.dimmed(root, 0.50, width, height);

    let sheet_w = SHEET_WIDTH.min((width - 64.0).max(680.0));
    let sheet_h = SHEET_HEIGHT.min((height - 64.0).max(480.0));

    // Left rail: Mercury identity + step nav_items + power controls at bottom.
    let mut name_row = row().items_center().gap(8.0).child(text(
        "Mercury",
        FontSpec::from_type_style(TypeStyle::TITLE_L).weight(Weight::Semibold),
        rgba(s.on_surface),
    ));
    if shell.mock {
        name_row = name_row.child(tag("Mock", None, PillStatus::Attention, TagSize::S, theme));
    }

    let brand_head = row()
        .w_full()
        .items_center()
        .gap(12.0)
        .p(Edges::new(4.0, 4.0, 8.0, 4.0))
        .child(wave_avatar("M", 44.0, theme))
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .gap(4.0)
                .child(name_row)
                .child(tag(
                    shell.brand_tag,
                    None,
                    PillStatus::Primary,
                    TagSize::S,
                    theme,
                )),
        );

    let nav_items: Vec<Element<M>> = shell
        .rail
        .into_iter()
        .map(|item| {
            let trailing = if item.done {
                Some(icon(
                    Icon::CheckCircle,
                    IconStyle::Filled,
                    SIZE.icon_s,
                    rgba(s.primary),
                ))
            } else {
                item.detail.map(|detail| {
                    text(
                        detail,
                        FontSpec::from_type_style(TypeStyle::LABEL_S),
                        rgba(s.on_surface_variant),
                    )
                })
            };
            nav_item(
                theme,
                NavItem {
                    key: item.key,
                    icon: item.icon,
                    label: item.label.to_owned(),
                    trailing,
                    selected: item.selected,
                    on_click: item.on_click,
                    ..NavItem::default()
                },
            )
        })
        .collect();

    let nav_list = scroll_area(
        NodeKey::named(shell.root_key).child("rail-scroll"),
        ScrollExtent::Fill,
        ScrollAreaOptions {
            gap: 4.0,
            bleed: 14.0,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        nav_items,
    );

    let on_restart = shell.on_restart;
    let on_shutdown = shell.on_shutdown;
    let power_bar = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(box_().flex_1().child(button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("setup-rail-restart"),
                label: "Restart".to_owned(),
                lead_icon: Some(Icon::RestartAlt),
                tone: ButtonTone::Neutral,
                size: ButtonSize::S,
                on_click: Some(ClickHandler::new(move || on_restart.clone())),
                ..Button::default()
            },
        )))
        .child(box_().flex_1().child(button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("setup-rail-shutdown"),
                label: "Power off".to_owned(),
                lead_icon: Some(Icon::PowerSettingsNew),
                tone: ButtonTone::Neutral,
                size: ButtonSize::S,
                on_click: Some(ClickHandler::new(move || on_shutdown.clone())),
                ..Button::default()
            },
        )));

    let rail = col()
        .w(RAIL_WIDTH)
        .h_full()
        .flex_shrink(0.0)
        .p(Edges::all(16.0))
        .gap(12.0)
        .bg(rgba(s.surface_container_low))
        .child(brand_head)
        .child(nav_list)
        .child(
            box_()
                .w_full()
                .h(1.0)
                .bg(rgba(s.outline_variant).with_alpha(0.35)),
        )
        .child(power_bar);

    // Right content stage: page_heading + scrollable body + bottom action bar.
    let mut stage_items = Vec::new();
    if let Some(err) = shell.error {
        stage_items.push(info_banner(
            theme,
            Icon::Error,
            BannerTone::Error,
            err,
            None,
        ));
    }
    stage_items.push(shell.body);

    let body_scroll = scroll_area(
        NodeKey::named(shell.root_key).child("body-scroll"),
        ScrollExtent::Fill,
        ScrollAreaOptions {
            gap: 16.0,
            bleed: STAGE_PAD_X,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        stage_items,
    );

    let mut stage = col()
        .flex_1()
        .min_w(0.0)
        .h_full()
        .bg(rgba(s.surface))
        .p(Edges::new(STAGE_PAD_Y, STAGE_PAD_X, 22.0, STAGE_PAD_X))
        .gap(20.0)
        .child(page_heading(shell.title, Some(shell.subtitle), theme))
        .child(body_scroll);

    if !shell.footer_left.is_empty() || !shell.footer_right.is_empty() {
        let left = row().items_center().gap(8.0).children(shell.footer_left);
        let right = row().items_center().gap(10.0).children(shell.footer_right);
        let footer = row()
            .w_full()
            .items_center()
            .justify_between()
            .p(Edges::new(12.0, 0.0, 0.0, 0.0))
            .child(left)
            .child(right);
        stage = stage
            .child(
                box_()
                    .w_full()
                    .h(1.0)
                    .bg(rgba(s.outline_variant).with_alpha(0.30)),
            )
            .child(footer);
    }

    let sheet = panel(Material::Solid, RADII.xl, theme)
        .size(sheet_w, sheet_h)
        .clip()
        .shadow(ShadowToken::FLOATING)
        .border(1.0, rgba(s.outline_variant).with_alpha(0.42))
        .child(row().size(sheet_w, sheet_h).child(rail).child(stage));

    let centered = box_()
        .size(width, height)
        .items_center()
        .justify_center()
        .child(face::arrive(sheet, enter, (0.04, 0.88), 14.0));

    root.child(centered)
}

/// Inline callout banner for info, warning, or error states.
pub fn info_banner<M>(
    theme: &Theme,
    banner_icon: Icon,
    tone: BannerTone,
    title: &str,
    detail: Option<&str>,
) -> Element<M> {
    let s = &theme.scheme;
    let (bg, fg) = match tone {
        BannerTone::Info => (rgba(s.secondary_container), rgba(s.on_secondary_container)),
        BannerTone::Warning => (rgba(s.tertiary_container), rgba(s.on_tertiary_container)),
        BannerTone::Error => (rgba(s.error_container), rgba(s.on_error_container)),
    };
    let mut copy = col().gap(2.0).flex_1().min_w(0.0).child(text(
        title.to_owned(),
        FontSpec::from_type_style(TypeStyle::BODY_M).weight(Weight::Medium),
        fg,
    ));
    if let Some(detail) = detail {
        copy = copy.child(text(
            detail.to_owned(),
            FontSpec::from_type_style(TypeStyle::BODY_S),
            fg.with_alpha(0.86),
        ));
    }
    row()
        .w_full()
        .p(Edges::xy(16.0, 13.0))
        .gap(12.0)
        .items_center()
        .rounded(RADII.lg)
        .smoothing(CORNER_SMOOTHING)
        .bg(bg)
        .child(icon(banner_icon, IconStyle::Filled, 20.0, fg))
        .child(copy)
}

/// One slice of a visual disk partition bar (Calamares / Anaconda style).
#[derive(Debug, Clone)]
pub struct PartitionSlice {
    pub label: String,
    pub bytes: u64,
    pub tone: SliceTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceTone {
    Primary,
    Secondary,
    Tertiary,
    Neutral,
}

/// Visual horizontal partition bar with a compact legend underneath.
pub fn partition_bar<M>(theme: &Theme, slices: &[PartitionSlice], total_bytes: u64) -> Element<M> {
    let s = &theme.scheme;
    let color_for = |tone: SliceTone| match tone {
        SliceTone::Primary => rgba(s.primary),
        SliceTone::Secondary => rgba(s.secondary),
        SliceTone::Tertiary => rgba(s.tertiary),
        SliceTone::Neutral => rgba(s.surface_container_highest),
    };

    let denom = total_bytes.max(1) as f32;
    let bar_slices: Vec<Element<M>> = if slices.is_empty() {
        vec![
            box_()
                .flex_grow(1.0)
                .h_full()
                .bg(rgba(s.surface_container_highest)),
        ]
    } else {
        slices
            .iter()
            .map(|slice| {
                let weight = ((slice.bytes as f32) / denom).max(0.06);
                box_().flex_grow(weight).h_full().bg(color_for(slice.tone))
            })
            .collect()
    };

    let bar = row()
        .w_full()
        .h(12.0)
        .gap(2.0)
        .rounded(RADII.full)
        .clip()
        .bg(rgba(s.surface_container_high))
        .children(bar_slices);

    let legend_items: Vec<Element<M>> = if slices.is_empty() {
        vec![text(
            "Unallocated / empty drive",
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.on_surface_variant),
        )]
    } else {
        slices
            .iter()
            .take(5)
            .map(|slice| {
                row()
                    .items_center()
                    .gap(6.0)
                    .child(
                        box_()
                            .size(8.0, 8.0)
                            .rounded(RADII.full)
                            .bg(color_for(slice.tone)),
                    )
                    .child(text(
                        format!("{} ({})", slice.label, format_bytes(slice.bytes)),
                        FontSpec::from_type_style(TypeStyle::BODY_S),
                        rgba(s.on_surface_variant),
                    ))
            })
            .collect()
    };

    col().w_full().gap(8.0).child(bar).child(
        row()
            .w_full()
            .gap(14.0)
            .items_center()
            .children(legend_items),
    )
}

/// Evaluate password strength on a 0..=4 scale for the live strength bar.
pub fn password_strength(password: &str) -> (u8, &'static str) {
    if password.is_empty() {
        return (0, "");
    }
    let mut score: u8 = 0;
    if password.len() >= 6 {
        score += 1;
    }
    if password.len() >= 10 {
        score += 1;
    }
    let has_upper = password.chars().any(char::is_uppercase);
    let has_lower = password.chars().any(char::is_lowercase);
    let has_digit = password.chars().any(|c| c.is_ascii_digit());
    let has_symbol = password.chars().any(|c| !c.is_alphanumeric());
    if (has_upper && has_lower) || (has_digit && (has_upper || has_lower)) {
        score += 1;
    }
    if has_symbol || password.len() >= 14 {
        score += 1;
    }
    let score = score.max(1);
    let label = match score {
        1 => "Weak",
        2 => "Fair",
        3 => "Good",
        _ => "Strong",
    };
    (score, label)
}

/// Compact 4-segment Material 3 passphrase strength indicator.
pub fn strength_meter<M>(theme: &Theme, password: &str) -> Element<M> {
    let s = &theme.scheme;
    let (score, label) = password_strength(password);
    let active_color = match score {
        0 => rgba(s.surface_container_highest),
        1 => rgba(s.error),
        2 => rgba(s.tertiary),
        _ => rgba(s.primary),
    };
    let bars = (1..=4).map(|idx| {
        let fill = if idx <= score {
            active_color
        } else {
            rgba(s.surface_container_highest)
        };
        box_().flex_grow(1.0).h(4.0).rounded(RADII.full).bg(fill)
    });
    row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(row().flex_1().gap(6.0).children(bars))
        .child(text(
            label.to_owned(),
            FontSpec::from_type_style(TypeStyle::LABEL_S).weight(Weight::Medium),
            if score == 0 {
                rgba(s.on_surface_variant)
            } else {
                active_color
            },
        ))
}

/// Format byte sizes cleanly for disk selection cards (decimal SI units,
/// matching drive vendor labels).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1_000.0;
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    const TB: f64 = 1_000_000_000_000.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.1} TB", b / TB)
    } else if b >= GB {
        let gb = b / GB;
        if gb >= 100.0 {
            format!("{gb:.0} GB")
        } else {
            format!("{gb:.1} GB")
        }
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_disk_sizes_cleanly() {
        assert_eq!(format_bytes(512_000_000_000), "512 GB");
        assert_eq!(format_bytes(1_000_000_000_000), "1.0 TB");
        assert_eq!(format_bytes(64_000_000_000), "64.0 GB");
        assert_eq!(format_bytes(500_000_000), "500 MB");
    }
}
