//! The niri theme file (`triton/theme.kdl`): colors from the theme, layer rules
//! from the materials, and `recent-windows { off; }`.

use std::fmt::Write as _;

use triton_design::color::{Color, Scheme, Variant, with_alpha};
use triton_design::material::Material;

use super::owned::GENERATED_HEADER;
use crate::state::{BarMode, SurfaceRole};
use crate::surfaces::panel::PanelKind;

/// Render `triton/theme.kdl` from a [`Scheme`], [`Variant`], and [`BarMode`].
pub fn render_theme(scheme: &Scheme, variant: Variant, bar_mode: BarMode) -> String {
    let mut out = String::from(GENERATED_HEADER);
    render_colors_body(&mut out, scheme);
    render_layer_rules_body(&mut out, variant, bar_mode);
    // Alt+Tab is Triton's switcher, not niri's.
    out.push_str("recent-windows {\n    off\n}\n");
    out
}

/// Render `triton/colors.kdl` body from a [`Scheme`]: niri's accent, shadow, and
/// backdrop colors harmonized with the live Material 3 theme.
pub fn render_colors(scheme: &Scheme) -> String {
    let mut out = String::from(GENERATED_HEADER);
    render_colors_body(&mut out, scheme);
    out
}

fn render_colors_body(out: &mut String, scheme: &Scheme) {
    let active = hex8(scheme.primary);
    let inactive = hex8(scheme.outline);
    let urgent = hex8(scheme.error);
    let hint = hex8(with_alpha(scheme.primary, 0.5));
    let shadow = Material::Glass
        .shadow()
        .map_or_else(|| hex8(Color::BLACK), |token| hex8(token.color));
    let backdrop = hex8(scheme.surface);

    let _ = write!(
        out,
        "layout {{
    background-color \"transparent\"
    focus-ring {{
        active-color \"{active}\"
        inactive-color \"{inactive}\"
        urgent-color \"{urgent}\"
    }}
    border {{
        active-color \"{active}\"
        inactive-color \"{inactive}\"
        urgent-color \"{urgent}\"
    }}
    tab-indicator {{
        active-color \"{active}\"
        inactive-color \"{inactive}\"
        urgent-color \"{urgent}\"
    }}
    shadow {{
        color \"{shadow}\"
    }}
    insert-hint {{
        color \"{hint}\"
    }}
}}
overview {{
    backdrop-color \"{backdrop}\"
    workspace-shadow {{
        off
    }}
}}
"
    );
}

/// Render `triton/layer-rules.kdl` from [`triton_design::MaterialSpec`] values.
pub fn render_layer_rules(variant: Variant, bar_mode: BarMode) -> String {
    let mut out = String::from(GENERATED_HEADER);
    render_layer_rules_body(&mut out, variant, bar_mode);
    out
}

fn render_layer_rules_body(out: &mut String, variant: Variant, bar_mode: BarMode) {
    let bar_material = match bar_mode {
        BarMode::Pinned => Material::Mica,
        BarMode::Autohide | BarMode::Hidden => Material::Glass,
    };
    let panels = PanelKind::ALL
        .into_iter()
        .filter(|kind| !kind.hangs())
        .map(|kind| (kind.namespace(), kind.material()));
    let surfaces = [
        (SurfaceRole::Bar.namespace(), bar_material),
        (SurfaceRole::Osd.namespace(), Material::Glass),
        (SurfaceRole::Preview.namespace(), Material::Glass),
        (SurfaceRole::Switcher.namespace(), Material::Thick),
        (SurfaceRole::Popout.namespace(), Material::Glass),
    ]
    .into_iter()
    .chain(panels);

    // The wallpaper stays put behind the workspaces, and fills the overview.
    let _ = write!(
        out,
        "layer-rule {{\n    match namespace=\"^{}$\"\n    place-within-backdrop true\n}}\n",
        SurfaceRole::Background.namespace()
    );
    for (namespace, material) in surfaces {
        render_layer_rule(out, namespace, material, variant);
    }
}

/// Render one `layer-rule` block for a namespace styled with `material`.
///
/// No `shadow` or `geometry-corner-radius`: niri draws those around the whole
/// layer surface, which is larger than anything Triton paints on it, and every
/// surface already draws its own shadows.
fn render_layer_rule(out: &mut String, namespace: &str, material: Material, variant: Variant) {
    out.push_str("layer-rule {\n");
    let _ = writeln!(out, "    match namespace=\"^{namespace}$\"");
    // Full-screen scrims cover the screen: what blurs behind them is what was
    // there, not niri's default of the wallpaper alone.
    let xray = if namespace == PanelKind::PowerMenu.namespace() {
        Some(false)
    } else {
        material.spec(variant).and_then(|spec| spec.xray)
    };
    if let Some(xray) = xray {
        out.push_str("    background-effect {\n");
        let _ = writeln!(out, "        xray {xray}");
        out.push_str("    }\n");
    }
    out.push_str("}\n");
}

/// Format a [`Color`] as an 8-digit RGBA hex literal (`#rrggbbaa`), matching
/// the form niri accepts in `*-color` properties.
fn hex8(color: Color) -> String {
    fn channel(v: f32) -> u8 {
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    }
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a)
    )
}
