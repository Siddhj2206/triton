//! In-process Material 3 live theming pipeline powered by `material-colors`.
//!
//! Extracts a 28-role [`triton_design::Scheme`] from the active wallpaper for
//! both [`Variant::Dark`] and [`Variant::Light`] (replacing the hand-picked
//! reference light scheme at runtime), writes GTK3/4 `triton.css` (imported
//! by the user's `gtk.css`) and niri `triton/theme.kdl` atomically under an explicit config root, and gates
//! `gsettings` strictly behind [`BackendMode::RealServices`].

use std::fs;
use std::path::{Path, PathBuf};

use material_colors::color::Rgb;
use material_colors::hct::Hct;
use material_colors::image::extract_color;
use material_colors::scheme::variant::SchemeTonalSpot;
use thiserror::Error;
use triton_design::color::{Color, STATE_LAYER, Scheme, Variant};
use triton_design::material::{Material, ShadowToken};
use triton_engine::ImageData;

use crate::niri::owned::{self, NiriConfigError};
use crate::util::fs_util;

const GENERATED_CSS_HEADER: &str =
    "/* Written by triton. Changes here are overwritten on theme/wallpaper updates. */\n";

/// Errors produced by the live theming pipeline when writing config files.
#[derive(Debug, Error)]
pub enum ThemePipelineError {
    /// A filesystem operation failed; `path` is the file or directory involved.
    #[error("{op} failed for {}: {source}", path.display())]
    Io {
        /// What was attempted (`"create directory"`, `"write"`, `"rename"`).
        op: &'static str,
        /// The file or directory targeted.
        path: PathBuf,
        /// The underlying IO error.
        source: std::io::Error,
    },
    /// Updating niri's owned `triton/theme.kdl` failed.
    #[error("update niri theme.kdl: {0}")]
    NiriConfig(#[from] NiriConfigError),
}

impl ThemePipelineError {
    fn io(op: &'static str, path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { op, path, source }
    }
}

/// File paths written by [`sync_config_files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeSyncPaths {
    pub gtk3: PathBuf,
    pub gtk4: PathBuf,
    pub niri_theme: PathBuf,
}

/// Target configuration for syncing the live [`Scheme`] and [`Variant`] to
/// external desktop files (GTK3/4 `gtk.css`, niri `triton/colors.kdl`) and
/// optionally `gsettings`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeSyncConfig {
    /// Root XDG config directory (e.g. `~/.config` or an ephemeral `TempDir`).
    pub config_root: PathBuf,
    /// Whether to invoke `gsettings` when syncing under
    /// [`BackendMode::RealServices`].
    pub apply_gsettings: bool,
}

impl ThemeSyncConfig {
    /// Production `--real-services` target: writes GTK3/4 `triton.css`,
    /// `niri/triton/colors.kdl`, and updates GNOME `color-scheme` via
    /// `gsettings`.
    pub fn real_services(config_root: PathBuf) -> Self {
        Self {
            config_root,
            apply_gsettings: true,
        }
    }

    /// Filesystem-only target (e.g. integration tests): writes GTK3/4
    /// `triton.css` and `niri/triton/colors.kdl` into `config_root` without ever
    /// invoking `gsettings`.
    pub fn files_only(config_root: PathBuf) -> Self {
        Self {
            config_root,
            apply_gsettings: false,
        }
    }
}

/// GNOME's `color-scheme` for `variant`, which GTK and portals follow.
pub const fn color_scheme(variant: Variant) -> &'static str {
    match variant {
        Variant::Dark => "prefer-dark",
        Variant::Light => "prefer-light",
    }
}

/// Nearest GNOME `org.gnome.desktop.interface accent-color` enum name for
/// `color`, so `xdg-desktop-portal-gnome` advertises a matching appearance
/// portal accent to sandboxed GTK and Qt apps.
pub fn accent_color_name(color: Color) -> &'static str {
    let r = color.r.clamp(0.0, 1.0);
    let g = color.g.clamp(0.0, 1.0);
    let b = color.b.clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    if delta < 0.08 {
        return "slate";
    }
    let mut hue = if (max - r).abs() < f32::EPSILON {
        60.0 * (((g - b) / delta) % 6.0)
    } else if (max - g).abs() < f32::EPSILON {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    if hue < 0.0 {
        hue += 360.0;
    }
    match hue {
        h if !(12.0..345.0).contains(&h) => "red",
        h if h < 45.0 => "orange",
        h if h < 75.0 => "yellow",
        h if h < 155.0 => "green",
        h if h < 195.0 => "teal",
        h if h < 255.0 => "blue",
        h if h < 305.0 => "purple",
        _ => "pink",
    }
}

/// Maximum sample dimension along each axis before quantizing wallpaper pixels.
/// 128x128 = 16,384 pixels keeps Celebi quantization under ~1-2 ms even on 4K
/// wallpapers while preserving dominant chromatic clusters.
const MAX_QUANTIZE_DIM: u32 = 128;

/// Fallback seed color (Material 3 default blue) when an image has no opaque
/// pixels to quantize.
const FALLBACK_SEED: Rgb = Rgb {
    red: 66,
    green: 133,
    blue: 244,
};

/// Extract the dominant Material 3 source (seed) color from an RGBA8 wallpaper
/// image in-process via `material-colors` (Celebi quantization + HCT scoring).
pub fn extract_source_color(image: &ImageData) -> Color {
    let pixels = sample_opaque_rgb(image);
    if pixels.is_empty() {
        return rgb_to_color(FALLBACK_SEED);
    }
    rgb_to_color(extract_color(&pixels))
}

/// Derive a full 28-role Material 3 [`Scheme`] (tonal-spot) from a seed color
/// for the requested [`Variant`].
///
/// The 26 Material 3 accent, error, surface, and outline roles are generated
/// by `SchemeTonalSpot`; `signal_warn` and `signal_info` are preserved from
/// `triton-design`'s semantic signal tokens.
pub fn scheme_from_seed(seed: Color, variant: Variant) -> Scheme {
    let is_dark = matches!(variant, Variant::Dark);
    let hct = Hct::new(color_to_rgb(seed));
    let dynamic = SchemeTonalSpot::new(hct, is_dark, None).scheme;
    let reference = Scheme::reference(variant);

    Scheme {
        primary: rgb_to_color(dynamic.primary()),
        on_primary: rgb_to_color(dynamic.on_primary()),
        primary_container: rgb_to_color(dynamic.primary_container()),
        on_primary_container: rgb_to_color(dynamic.on_primary_container()),
        secondary: rgb_to_color(dynamic.secondary()),
        on_secondary: rgb_to_color(dynamic.on_secondary()),
        secondary_container: rgb_to_color(dynamic.secondary_container()),
        on_secondary_container: rgb_to_color(dynamic.on_secondary_container()),
        tertiary: rgb_to_color(dynamic.tertiary()),
        on_tertiary: rgb_to_color(dynamic.on_tertiary()),
        tertiary_container: rgb_to_color(dynamic.tertiary_container()),
        on_tertiary_container: rgb_to_color(dynamic.on_tertiary_container()),
        error: rgb_to_color(dynamic.error()),
        on_error: rgb_to_color(dynamic.on_error()),
        error_container: rgb_to_color(dynamic.error_container()),
        on_error_container: rgb_to_color(dynamic.on_error_container()),
        surface: rgb_to_color(dynamic.surface()),
        surface_container_lowest: rgb_to_color(dynamic.surface_container_lowest()),
        surface_container_low: rgb_to_color(dynamic.surface_container_low()),
        surface_container: rgb_to_color(dynamic.surface_container()),
        surface_container_high: rgb_to_color(dynamic.surface_container_high()),
        surface_container_highest: rgb_to_color(dynamic.surface_container_highest()),
        on_surface: rgb_to_color(dynamic.on_surface()),
        on_surface_variant: rgb_to_color(dynamic.on_surface_variant()),
        outline: rgb_to_color(dynamic.outline()),
        outline_variant: rgb_to_color(dynamic.outline_variant()),
        signal_warn: reference.signal_warn,
        signal_info: reference.signal_info,
    }
}

/// Extract a full 28-role Material 3 [`Scheme`] directly from an RGBA8
/// wallpaper image for the given [`Variant`].
pub fn extract_scheme(image: &ImageData, variant: Variant) -> Scheme {
    let seed = extract_source_color(image);
    scheme_from_seed(seed, variant)
}

/// Render the GTK4 / libadwaita overrides from a [`Scheme`].
///
/// Colours and backgrounds only (never layout or spacing rules), so stock
/// GNOME / libadwaita apps take Triton's palette without being re-laid out.
pub fn render_gtk4_css(scheme: &Scheme, variant: Variant) -> String {
    let accent_bg = hex6(scheme.primary);
    let accent_fg = hex6(scheme.on_primary);
    let accent_text = match variant {
        Variant::Dark => hex6(scheme.primary),
        Variant::Light => hex6(scheme.on_primary_container),
    };
    let destructive_bg = hex6(scheme.error);
    let destructive_fg = hex6(scheme.on_error);
    let warning_bg = hex6(scheme.signal_warn);
    let warning_fg = hex6(match variant {
        Variant::Dark => scheme.surface,
        Variant::Light => scheme.on_surface,
    });
    let success_bg = hex6(scheme.tertiary);
    let success_fg = hex6(scheme.on_tertiary);
    // dux-shell's tones: the view, then the window, then the sidebar. The bare
    // surface is near black in dark schemes, so containers carry the order.
    let window_bg = hex6(scheme.surface_container);
    let window_fg = hex6(scheme.on_surface);
    let view_bg = hex6(scheme.surface_container_low);
    let view_fg = window_fg.clone();
    let headerbar_bg = window_bg.clone();
    let headerbar_fg = window_fg.clone();
    let headerbar_border = hex6(scheme.outline_variant);
    let headerbar_backdrop = window_bg.clone();
    let card_bg = hex6(scheme.surface_container_high);
    let card_fg = window_fg.clone();
    let dialog_bg = window_bg.clone();
    let dialog_fg = window_fg.clone();
    let popover_bg = card_bg.clone();
    let popover_fg = window_fg.clone();
    let sidebar_bg = card_bg.clone();
    let sidebar_fg = window_fg.clone();
    let sidebar_backdrop = card_bg.clone();
    let secondary_sidebar_bg = window_bg.clone();
    let secondary_sidebar_fg = window_fg.clone();
    let selected_bg = hex6(scheme.secondary_container);
    let selected_fg = hex6(scheme.on_secondary_container);
    // callisto's glass: the window and its sidebar let niri's blur through,
    // the content stays solid.
    let alpha = Material::Mica.spec(variant).map_or(1.0, |spec| spec.alpha);
    let glass = rgba_css(scheme.surface_container.with_alpha(alpha));
    let shade = rgba_css(match variant {
        Variant::Dark => ShadowToken::FLOATING.color,
        Variant::Light => Color::BLACK.with_alpha(STATE_LAYER.disabled_container),
    });
    let scrollbar_outline = rgba_css(
        scheme
            .outline_variant
            .with_alpha(ShadowToken::RAISED.color.a),
    );

    format!(
        "{GENERATED_CSS_HEADER}\
@define-color accent_bg_color {accent_bg};\n\
@define-color accent_fg_color {accent_fg};\n\
@define-color accent_color {accent_text};\n\
@define-color destructive_bg_color {destructive_bg};\n\
@define-color destructive_fg_color {destructive_fg};\n\
@define-color destructive_color {destructive_bg};\n\
@define-color warning_bg_color {warning_bg};\n\
@define-color warning_fg_color {warning_fg};\n\
@define-color warning_color {warning_bg};\n\
@define-color success_bg_color {success_bg};\n\
@define-color success_fg_color {success_fg};\n\
@define-color success_color {success_bg};\n\
@define-color window_bg_color {window_bg};\n\
@define-color window_fg_color {window_fg};\n\
@define-color view_bg_color {view_bg};\n\
@define-color view_fg_color {view_fg};\n\
@define-color headerbar_bg_color {headerbar_bg};\n\
@define-color headerbar_fg_color {headerbar_fg};\n\
@define-color headerbar_border_color {headerbar_border};\n\
@define-color headerbar_backdrop_color {headerbar_backdrop};\n\
@define-color headerbar_shade_color {shade};\n\
@define-color card_bg_color {card_bg};\n\
@define-color card_fg_color {card_fg};\n\
@define-color dialog_bg_color {dialog_bg};\n\
@define-color dialog_fg_color {dialog_fg};\n\
@define-color popover_bg_color {popover_bg};\n\
@define-color popover_fg_color {popover_fg};\n\
@define-color sidebar_bg_color {sidebar_bg};\n\
@define-color sidebar_fg_color {sidebar_fg};\n\
@define-color sidebar_backdrop_color {sidebar_backdrop};\n\
@define-color secondary_sidebar_bg_color {secondary_sidebar_bg};\n\
@define-color secondary_sidebar_fg_color {secondary_sidebar_fg};\n\
@define-color shade_color {shade};\n\
@define-color scrollbar_outline_color {scrollbar_outline};\n\
window.background {{ background-color: {glass}; }}\n\
.sidebar-pane {{ background-color: transparent; }}\n\
.content-pane {{ background-color: {view_bg}; }}\n\
.navigation-sidebar row:selected, \
.navigation-sidebar child:selected {{ background-color: {selected_bg}; color: {selected_fg}; }}\n"
    )
}

/// Render pure `@define-color` GTK3 overrides from a [`Scheme`].
///
/// Covers both standard Adwaita GTK3 tokens (`theme_*`, `borders`,
/// `insensitive_*`) and the shared libadwaita/adw-gtk3 named colors.
pub fn render_gtk3_css(scheme: &Scheme, variant: Variant) -> String {
    let accent_bg = hex6(scheme.primary);
    let accent_fg = hex6(scheme.on_primary);
    let accent_text = match variant {
        Variant::Dark => hex6(scheme.primary),
        Variant::Light => hex6(scheme.on_primary_container),
    };
    let bg = hex6(scheme.surface_container);
    let fg = hex6(scheme.on_surface);
    let base = hex6(scheme.surface_container_low);
    let insensitive_bg = hex6(scheme.surface_container);
    let insensitive_fg = hex6(scheme.on_surface_variant);
    let border = hex6(scheme.outline_variant);
    let headerbar_bg = hex6(scheme.surface_container);
    let card_bg = hex6(scheme.surface_container_high);
    let popover_bg = hex6(scheme.surface_container_high);
    let warning = hex6(scheme.signal_warn);
    let error = hex6(scheme.error);
    let success = hex6(scheme.tertiary);

    format!(
        "{GENERATED_CSS_HEADER}\
@define-color theme_fg_color {fg};\n\
@define-color theme_bg_color {bg};\n\
@define-color theme_base_color {base};\n\
@define-color theme_text_color {fg};\n\
@define-color theme_selected_bg_color {accent_bg};\n\
@define-color theme_selected_fg_color {accent_fg};\n\
@define-color insensitive_bg_color {insensitive_bg};\n\
@define-color insensitive_fg_color {insensitive_fg};\n\
@define-color insensitive_base_color {base};\n\
@define-color theme_unfocused_fg_color {insensitive_fg};\n\
@define-color theme_unfocused_bg_color {bg};\n\
@define-color theme_unfocused_base_color {base};\n\
@define-color theme_unfocused_text_color {insensitive_fg};\n\
@define-color theme_unfocused_selected_bg_color {accent_bg};\n\
@define-color theme_unfocused_selected_fg_color {accent_fg};\n\
@define-color borders {border};\n\
@define-color unfocused_borders {border};\n\
@define-color warning_color {warning};\n\
@define-color error_color {error};\n\
@define-color success_color {success};\n\
@define-color accent_bg_color {accent_bg};\n\
@define-color accent_fg_color {accent_fg};\n\
@define-color accent_color {accent_text};\n\
@define-color window_bg_color {bg};\n\
@define-color window_fg_color {fg};\n\
@define-color view_bg_color {base};\n\
@define-color view_fg_color {fg};\n\
@define-color headerbar_bg_color {headerbar_bg};\n\
@define-color headerbar_fg_color {fg};\n\
@define-color card_bg_color {card_bg};\n\
@define-color card_fg_color {fg};\n\
@define-color popover_bg_color {popover_bg};\n\
@define-color popover_fg_color {fg};\n"
    )
}

/// Our colours, in a file of our own beside the user's `gtk.css`.
const GTK_COLORS: &str = "triton.css";
const GTK_IMPORT: &str = "@import url(\"triton.css\");";
const DMS_IMPORT: &str = "dank-colors.css";

/// Write the colours to `gtk-{3,4}.0/triton.css` under `config_root` and see
/// that each `gtk.css` imports them. Returns the two colour files.
pub fn write_gtk_css(
    config_root: &Path,
    scheme: &Scheme,
    variant: Variant,
) -> Result<(PathBuf, PathBuf), ThemePipelineError> {
    let gtk3 = config_root.join("gtk-3.0");
    let gtk4 = config_root.join("gtk-4.0");
    atomic_write(&gtk3.join(GTK_COLORS), &render_gtk3_css(scheme, variant))?;
    atomic_write(&gtk4.join(GTK_COLORS), &render_gtk4_css(scheme, variant))?;
    ensure_import(&gtk3.join("gtk.css"))?;
    ensure_import(&gtk4.join("gtk.css"))?;
    Ok((gtk3.join(GTK_COLORS), gtk4.join(GTK_COLORS)))
}

/// Add the import to the top of `gtk.css`, where CSS wants it; everything the
/// user wrote stays, and still wins. A line naming our file, even commented
/// out, is left alone.
fn ensure_import(gtk_css: &Path) -> Result<(), ThemePipelineError> {
    let existing = match fs::read_to_string(gtk_css) {
        Ok(css) => css,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(ThemePipelineError::io("read", gtk_css)(err)),
    };
    // dux-shell's colours, imported after ours, would win over them.
    let outranked = existing.find(GTK_COLORS).is_some_and(|ours| {
        existing
            .find(DMS_IMPORT)
            .is_some_and(|theirs| theirs > ours)
    });
    if outranked {
        let kept: String = existing
            .split_inclusive('\n')
            .filter(|line| line.trim() != GTK_IMPORT)
            .collect();
        let at = kept.find(DMS_IMPORT).map_or(0, |at| {
            kept[at..].find('\n').map_or(kept.len(), |end| at + end + 1)
        });
        let (before, after) = kept.split_at(at);
        let newline = if before.ends_with('\n') { "" } else { "\n" };
        return atomic_write(gtk_css, &format!("{before}{newline}{GTK_IMPORT}\n{after}"));
    }
    if existing.contains(GTK_COLORS) {
        return Ok(());
    }
    // A file this shell generated whole, before it had its own.
    let kept = if existing.starts_with(GENERATED_CSS_HEADER) {
        ""
    } else {
        &existing
    };
    atomic_write(gtk_css, &format!("{GTK_IMPORT}\n{kept}"))
}

/// Atomically regenerate GTK3/4 `gtk.css`, the Qt and Ghostty colours, and
/// `<config_root>/niri/triton/theme.kdl`.
pub fn sync_config_files(
    config_root: &Path,
    scheme: &Scheme,
    variant: Variant,
) -> Result<ThemeSyncPaths, ThemePipelineError> {
    sync_config_files_for_bar(
        config_root,
        scheme,
        variant,
        crate::state::BarMode::default(),
    )
}

/// Like [`sync_config_files`], specifying the active [`BarMode`] for
/// `triton/theme.kdl` layer rules.
pub fn sync_config_files_for_bar(
    config_root: &Path,
    scheme: &Scheme,
    variant: Variant,
    bar_mode: crate::state::BarMode,
) -> Result<ThemeSyncPaths, ThemePipelineError> {
    let (gtk3, gtk4) = write_gtk_css(config_root, scheme, variant)?;
    crate::theme::apps::write(config_root, scheme)
        .map_err(|(op, path, source)| ThemePipelineError::Io { op, path, source })?;
    crate::theme::terminal::write(config_root, scheme, variant)
        .map_err(|(op, path, source)| ThemePipelineError::Io { op, path, source })?;
    let niri_theme = owned::write_theme(&config_root.join("niri"), scheme, variant, bar_mode)?;
    Ok(ThemeSyncPaths {
        gtk3,
        gtk4,
        niri_theme,
    })
}

/// Write `content` to a sibling temp file, `fsync` it, and rename it over
/// `dest` so watchers never observe a half-written CSS file.
fn atomic_write(dest: &Path, content: &str) -> Result<(), ThemePipelineError> {
    fs_util::atomic_write(dest, content, "gtk.css")
        .map_err(|(op, path, source)| ThemePipelineError::Io { op, path, source })
}

pub(crate) fn hex6(c: Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        channel_u8(c.r),
        channel_u8(c.g),
        channel_u8(c.b),
    )
}

fn rgba_css(c: Color) -> String {
    format!(
        "rgba({}, {}, {}, {:.2})",
        channel_u8(c.r),
        channel_u8(c.g),
        channel_u8(c.b),
        c.a.clamp(0.0, 1.0),
    )
}

fn sample_opaque_rgb(image: &ImageData) -> Vec<Rgb> {
    let w = image.width;
    let h = image.height;
    if w == 0 || h == 0 || image.rgba.is_empty() {
        return Vec::new();
    }

    let step_x = (w / MAX_QUANTIZE_DIM).max(1) as usize;
    let step_y = (h / MAX_QUANTIZE_DIM).max(1) as usize;
    let width = w as usize;
    let height = h as usize;

    let est_x = width.div_ceil(step_x);
    let est_y = height.div_ceil(step_y);
    let mut out = Vec::with_capacity(est_x.saturating_mul(est_y));

    for y in (0..height).step_by(step_y) {
        let row_start = y * width * 4;
        for x in (0..width).step_by(step_x) {
            let i = row_start + x * 4;
            let Some(px) = image.rgba.get(i..i + 4) else {
                continue;
            };
            if px[3] >= 128 {
                out.push(Rgb::new(px[0], px[1], px[2]));
            }
        }
    }
    out
}

fn rgb_to_color(rgb: Rgb) -> Color {
    Color::from_rgb8(rgb.red, rgb.green, rgb.blue)
}

fn color_to_rgb(c: Color) -> Rgb {
    Rgb::new(channel_u8(c.r), channel_u8(c.g), channel_u8(c.b))
}

fn channel_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_scheme_primary_to_gnome_accent_name() {
        assert_eq!(
            accent_color_name(Color::from_rgb8(0xff, 0xb5, 0x9b)),
            "orange"
        );
        assert_eq!(
            accent_color_name(Color::from_rgb8(0x80, 0xd5, 0xd4)),
            "teal"
        );
        assert_eq!(
            accent_color_name(Color::from_rgb8(0xa8, 0xc7, 0xfa)),
            "blue"
        );
        assert_eq!(
            accent_color_name(Color::from_rgb8(0xa6, 0xd3, 0x99)),
            "green"
        );
        assert_eq!(
            accent_color_name(Color::from_rgb8(0x88, 0x88, 0x88)),
            "slate"
        );
    }
}
