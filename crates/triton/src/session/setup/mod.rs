//! Shared fullscreen Material 3 Futura chrome for Mercury's standalone setup
//! apps: the Live ISO Installer (`triton installer`) and First-Boot OOBE
//! (`triton oobe`).
//!
//! Built directly from `triton-kit`'s window grammar (`nav_item`,
//! `page_heading`, `scroll_area`, `section_header`, `list_group`, `list_row`,
//! `search_field`, `tag`) and `session::face` power controls so setup flows
//! match Triton's Settings and Greeter screens.

use std::path::Path;

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{
    Edges, Element, FontSpec, InputEvent, NodeKey, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer,
    SurfaceSize, SurfaceSpec, ViewContext, box_, col, icon, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, ListFill, NavItem, PillStatus, ScrollAreaOptions, ScrollExtent,
    SearchField, SearchMode, SectionStyle, TagSize, TextInputState, Theme, button, list_group,
    list_row, list_row_text, nav_item, page_heading, panel, scroll_area, search_field,
    section_header, tag,
};

use crate::keys::KeyPress;
use crate::metric::settings as sm;
use crate::session::face::{self, rgba};
use crate::theme::backdrop::{self, Backdrop};

/// Floating setup window dimensions (clamped to smaller outputs), scaled from
/// Settings (`920x640`, `220px` sidebar) for comfortable multi-step setup flows.
pub const SHEET_WIDTH: f32 = 1040.0;
pub const SHEET_HEIGHT: f32 = 680.0;
/// Width of the left step rail, aligned with Settings' sidebar proportions.
pub const RAIL_WIDTH: f32 = 236.0;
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
}

impl PowerAction {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Restart => "reboot",
        }
    }
}

/// Read the OS display name from `/etc/os-release` (`NAME=...`), falling back
/// to `"Mercury"` in `--mock` mode or when absent.
pub fn os_name(mock: bool) -> String {
    if mock {
        return "Mercury".to_owned();
    }
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| parse_os_name(&text))
        .unwrap_or_else(|| "Mercury".to_owned())
}

fn parse_os_name(os_release: &str) -> Option<String> {
    for line in os_release.lines() {
        let trimmed = line.trim();
        if let Some(raw) = trimmed.strip_prefix("NAME=") {
            let unquoted = raw.trim();
            let clean = unquoted
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| {
                    unquoted
                        .strip_prefix('\'')
                        .and_then(|s| s.strip_suffix('\''))
                })
                .unwrap_or(unquoted)
                .trim();
            if !clean.is_empty() {
                return Some(clean.to_owned());
            }
        }
    }
    None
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

/// Load the kept greeter theme when available, falling back to Triton's
/// default dark theme, without decoding a wallpaper texture.
pub(crate) fn load_theme() -> Theme {
    let dir = Path::new(backdrop::GREETER_DIR);
    if let Some(kept_theme) = backdrop::kept_theme(dir) {
        return kept_theme;
    }
    backdrop::kept_wallpaper(dir, None)
        .map(|kept| backdrop::theme_from(kept.image.seed))
        .unwrap_or_default()
}

/// Load the kept greeter theme and backdrop when available, falling back to
/// Triton's default dark theme.
pub(crate) fn load_theme_and_backdrop() -> (Theme, Backdrop) {
    let dir = Path::new(backdrop::GREETER_DIR);
    let kept_theme = backdrop::kept_theme(dir);
    let mut theme = kept_theme.unwrap_or_default();
    let backdrop = if let Some(kept) = backdrop::kept_wallpaper(dir, None) {
        if kept_theme.is_none() {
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
    pub os_name: &'a str,
    pub brand_tag: &'a str,
    pub mock: bool,
    pub rail: Vec<StepRailItem<M>>,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub error: Option<&'a str>,
    pub on_key: Box<dyn Fn(KeyPress) -> M>,
    pub body: Element<M>,
    pub footer_left: Vec<Element<M>>,
    pub footer_right: Vec<Element<M>>,
}

/// Build the shared two-pane Material 3 setup content: `surface_container_low`
/// step rail on the left, `surface` content stage with `page_heading`,
/// `scroll_area`, and action bar on the right.
fn setup_pane<M: Clone + 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    shell: SetupShell<'_, M>,
    width: f32,
    height: f32,
) -> Element<M> {
    let s = &theme.scheme;
    let root_key = shell.root_key;

    // Left rail: quiet typographic header matching Triton Settings' calm tone,
    // followed by the Setup section header and `nav_item` step list.
    let mut title_row = row().w_full().items_center().gap(8.0).child(text(
        shell.os_name.to_owned(),
        FontSpec::from_type_style(TypeStyle::TITLE_L).weight(Weight::Semibold),
        rgba(s.on_surface),
    ));
    if shell.mock {
        title_row = title_row.child(tag("Mock", None, PillStatus::Attention, TagSize::S, theme));
    }

    let brand_head = col()
        .w_full()
        .gap(2.0)
        .p(Edges::new(4.0, 8.0, 8.0, 8.0))
        .child(title_row)
        .child(text(
            shell.brand_tag.to_owned(),
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.on_surface_variant),
        ));

    let mut nav_items: Vec<Element<M>> = vec![
        row()
            .p(Edges::new(
                4.0,
                sm::ROW_PAD - triton_kit::metric::section::PAD,
                4.0,
                sm::ROW_PAD - triton_kit::metric::section::PAD,
            ))
            .child(section_header("Setup", SectionStyle::List, theme)),
    ];

    nav_items.extend(shell.rail.into_iter().map(|item| {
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
    }));

    let nav_list = scroll_area(
        NodeKey::named(root_key).child("rail-scroll"),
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

    let rail = col()
        .w(RAIL_WIDTH)
        .h_full()
        .flex_shrink(0.0)
        .p(Edges::all(16.0))
        .gap(8.0)
        .bg(rgba(s.surface_container_low))
        .child(brand_head)
        .child(nav_list);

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
        NodeKey::named(root_key).child("body-scroll"),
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

    row().size(width, height).child(rail).child(stage)
}

/// Render the two-pane Material 3 setup UI filling an xdg-shell window (used
/// by `triton installer` inside the live desktop session).
pub(crate) fn setup_window<M: Clone + 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    mut shell: SetupShell<'_, M>,
) -> Element<M> {
    let s = &theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let root_key = shell.root_key;
    let on_key = std::mem::replace(&mut shell.on_key, Box::new(|_| unreachable!()));
    let pane = setup_pane(theme, ctx, shell, width, height);

    box_()
        .id(NodeKey::named(root_key))
        .size(width, height)
        .bg(rgba(s.surface))
        .on_surface_key(move |event| KeyPress::from_event(event).map(&on_key))
        .child(pane)
}

/// Render the fullscreen dimmed backdrop with Triton's two-pane Material 3
/// setup sheet (used by standalone fullscreen `triton oobe`).
pub(crate) fn setup_screen<M: Clone + 'static>(
    theme: &Theme,
    backdrop: &Backdrop,
    ctx: &mut ViewContext<'_>,
    mut shell: SetupShell<'_, M>,
) -> Element<M> {
    let s = &theme.scheme;
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let root_key = shell.root_key;
    let enter = face::ui_presence(ctx, root_key, true);
    let sheet_w = SHEET_WIDTH.min((width - 64.0).max(680.0));
    let sheet_h = SHEET_HEIGHT.min((height - 64.0).max(480.0));
    let on_key = std::mem::replace(&mut shell.on_key, Box::new(|_| unreachable!()));
    let pane = setup_pane(theme, ctx, shell, sheet_w, sheet_h);

    let root = box_()
        .id(NodeKey::named(root_key))
        .size(width, height)
        .bg(rgba(s.surface))
        .on_surface_key(move |event| KeyPress::from_event(event).map(&on_key));

    let root = backdrop.dimmed(root, 0.50, width, height);

    let sheet = panel(Material::Solid, RADII.xl, theme)
        .size(sheet_w, sheet_h)
        .clip()
        .shadow(ShadowToken::FLOATING)
        .border(1.0, rgba(s.outline_variant).with_alpha(0.42))
        .child(pane);

    let centered = box_()
        .size(width, height)
        .items_center()
        .justify_center()
        .child(face::arrive(sheet, enter, (0.04, 0.88), 14.0));

    root.child(centered)
}

/// One candidate row inside an expanded [`searchable_picker`].
pub struct PickerMatch<M> {
    pub key: NodeKey,
    pub label: String,
    pub supporting: Option<String>,
    pub selected: bool,
    pub on_click: ClickHandler<M>,
}

pub type SearchKeyHandler<M> = Box<dyn Fn(&InputEvent) -> Option<M>>;

/// Configuration for a Settings-style expandable searchable dropdown row
/// inside a `list_group(ListFill::Container, ...)`.
pub struct SearchablePicker<'a, M> {
    pub button_key: NodeKey,
    pub search_key: NodeKey,
    pub icon: Icon,
    pub label: &'a str,
    pub current: &'a str,
    pub open: bool,
    pub placeholder: &'a str,
    pub query: &'a TextInputState,
    pub on_toggle: ClickHandler<M>,
    pub on_search_event: SearchKeyHandler<M>,
    pub matches: Vec<PickerMatch<M>>,
}

/// Settings-grammar searchable picker row: displays the current value with a
/// tonal `Change` / `Done` button, and when open expands a `search_field` plus
/// a raised `list_group` of matching choices directly beneath.
pub(crate) fn searchable_picker<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: SearchablePicker<'_, M>,
) -> Element<M> {
    let s = &theme.scheme;
    let toggle = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: spec.button_key,
            label: if spec.open { "Done" } else { "Change" }.to_owned(),
            tone: ButtonTone::Tonal,
            size: ButtonSize::S,
            on_click: Some(spec.on_toggle),
            ..Button::default()
        },
    );

    let line = row()
        .min_h(sm::ROW_HEIGHT)
        .py(sm::HEADING_GAP)
        .gap(sm::ROW_GAP)
        .items_center()
        .child(icon(
            spec.icon,
            IconStyle::Outlined,
            SIZE.icon_m,
            rgba(s.on_surface),
        ))
        .child(row().flex_1().min_w(0.0).child(list_row_text(
            spec.label,
            Some(spec.current),
            false,
            theme,
        )))
        .child(toggle);

    let mut el = col().px(sm::ROW_PAD).child(line);

    if spec.open {
        let field = search_field(
            theme,
            ctx.interaction,
            ctx.text,
            spec.query,
            SearchField {
                key: spec.search_key,
                placeholder: spec.placeholder.to_owned(),
                mode: SearchMode::Search,
                keycap_hint: None,
                on_clear: None,
                on_event: Some(spec.on_search_event),
            },
        );
        let list_body = if spec.matches.is_empty() {
            text(
                "No matches",
                FontSpec::from_type_style(TypeStyle::BODY_S),
                rgba(s.on_surface_variant),
            )
        } else {
            let rows = spec.matches.into_iter().take(6).map(|m| {
                let trailing = m.selected.then(|| {
                    icon(
                        Icon::CheckCircle,
                        IconStyle::Filled,
                        SIZE.icon_m,
                        rgba(s.primary),
                    )
                });
                list_row(
                    m.key,
                    ListFill::Raised,
                    m.selected,
                    theme,
                    Some(m.on_click),
                    [list_row_text(
                        &m.label,
                        m.supporting.as_deref(),
                        m.selected,
                        theme,
                    )]
                    .into_iter()
                    .chain(trailing),
                )
            });
            list_group(ListFill::Raised, theme, rows)
        };
        let below = col()
            .p(Edges::new(0.0, 0.0, sm::ROW_PAD, 0.0))
            .gap(sm::HEADING_GAP)
            .child(field)
            .child(list_body);
        el = el.child(below);
    }

    el
}

/// Key/value summary row inside a `list_group(ListFill::Container, ...)`.
pub fn summary_row<M: 'static>(
    theme: &Theme,
    key: NodeKey,
    row_icon: Icon,
    label: &str,
    value: &str,
) -> Element<M> {
    let s = &theme.scheme;
    list_row(
        key,
        ListFill::Container,
        false,
        theme,
        None,
        [
            icon(row_icon, IconStyle::Outlined, SIZE.icon_m, rgba(s.primary)),
            list_row_text(label, None, false, theme),
            text(
                value.to_owned(),
                FontSpec::from_type_style(TypeStyle::BODY_M).weight(Weight::Medium),
                rgba(s.on_surface),
            ),
        ],
    )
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
    let slice_gap = if slices.len() > 1 { 2.0 } else { 0.0 };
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
                let weight = ((slice.bytes as f32) / denom).max(0.05);
                box_().flex_grow(weight).h_full().bg(color_for(slice.tone))
            })
            .collect()
    };

    let bar = row()
        .w_full()
        .h(12.0)
        .gap(slice_gap)
        .rounded(RADII.full)
        .clip()
        .bg(rgba(s.surface_container_high))
        .children(bar_slices);

    let legend: Element<M> = if slices.is_empty() {
        text(
            "Empty / unpartitioned drive",
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.on_surface_variant),
        )
    } else {
        let mut legend_rows = col().w_full().gap(4.0);
        for chunk in slices.iter().take(6).collect::<Vec<_>>().chunks(3) {
            let items = chunk.iter().map(|slice| {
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
            });
            legend_rows =
                legend_rows.child(row().w_full().gap(16.0).items_center().children(items));
        }
        legend_rows
    };

    col().w_full().gap(8.0).child(bar).child(legend)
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
        .child(box_().w(48.0).items_end().child(text(
            label.to_owned(),
            FontSpec::from_type_style(TypeStyle::LABEL_S).weight(Weight::Medium),
            if score == 0 {
                rgba(s.on_surface_variant)
            } else {
                active_color
            },
        )))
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

    #[test]
    fn parses_os_release_name() {
        assert_eq!(
            parse_os_name("NAME=\"Mercury Linux\"\nID=mercury\n"),
            Some("Mercury Linux".to_owned())
        );
        assert_eq!(parse_os_name("NAME=Mercury\n"), Some("Mercury".to_owned()));
        assert_eq!(parse_os_name("ID=fedora\n"), None);
    }
}
