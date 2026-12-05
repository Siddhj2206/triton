//! The niri files rendered from the shell's look: `colors.kdl` from the
//! theme, `layer-rules.kdl` from the materials and `window-rules.kdl`.

use std::fmt::Write as _;

use triton_design::color::{Color, Scheme, Variant, with_alpha};
use triton_design::material::Material;

use super::owned::GENERATED_HEADER;
use crate::state::{BarMode, SurfaceRole};
use crate::surfaces::panel::PanelKind;

/// Render `triton/colors.kdl` from a [`Scheme`]: niri's accent, shadow, and
/// backdrop colors harmonized with the live Material 3 theme.
///
/// Focus ring, border, and tab indicators take `primary`/`outline`/`error`,
/// window shadows take the floating-material shadow color, the insert hint is
/// a translucent `primary`, and the overview backdrop takes `surface`.
pub fn render_colors(scheme: &Scheme) -> String {
    let active = hex8(scheme.primary);
    let inactive = hex8(scheme.outline);
    let urgent = hex8(scheme.error);
    let hint = hex8(with_alpha(scheme.primary, 0.5));
    let shadow = Material::Glass
        .shadow()
        .map_or_else(|| hex8(Color::BLACK), |token| hex8(token.color));
    let backdrop = hex8(scheme.surface);

    format!(
        "{GENERATED_HEADER}\
layout {{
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
    )
}

/// Render `triton/layer-rules.kdl` from [`triton_design::MaterialSpec`] values.
///
/// Each Triton layer-shell namespace gets `xray` from its material's spec
/// (Mica `true`, Glass/Thick `false`) and nothing else. Rule-side
/// `blur` is never emitted: blur regions are submitted per-surface via
/// `ext-background-effect-v1`, which niri follows exactly. A rule's blur would
/// follow the layer surface's rectangle instead, shadow margins included
/// (niri's `docs/wiki/Window-Effects.md`).
///
/// `bar_mode` selects the bar's material: `Pinned` is a Mica strip while
/// `Autohide` is floating Glass islands; `Hidden` leaves the (unmounted) Glass
/// rule in place.
pub fn render_layer_rules(variant: Variant, bar_mode: BarMode) -> String {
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
        (SurfaceRole::Lock.namespace(), Material::Thick),
    ]
    .into_iter()
    .chain(panels);

    let mut out = String::from(GENERATED_HEADER);
    // The wallpaper stays put behind the workspaces, and fills the overview.
    let _ = write!(
        out,
        "layer-rule {{\n    match namespace=\"^{}$\"\n    place-within-backdrop true\n}}\n",
        SurfaceRole::Background.namespace()
    );
    for (namespace, material) in surfaces {
        render_layer_rule(&mut out, namespace, material, variant);
    }
    out
}

/// Render `triton/window-rules.kdl`: blur behind whatever a window leaves
/// see-through (GTK apps' glass), and Settings and the System Monitor
/// floating at their own size. These
/// are defaults: it is an app like any other, so `config.kdl` includes this file
/// first ([`DEFAULTS_LINE`](super::owned::DEFAULTS_LINE)), before the user's window rules, and its shape is
/// left to them.
pub fn render_window_rules() -> String {
    let mut out = format!(
        "{GENERATED_HEADER}window-rule {{\n    draw-border-with-background false\n    \
         background-effect {{\n        blur true\n    }}\n}}\n"
    );
    // Triton's own windows float at their own size.
    let monitor = (
        crate::metric::system_monitor::WIDTH as u32,
        crate::metric::system_monitor::HEIGHT as u32,
    );
    for (app_id, (width, height)) in [
        (crate::settings::APP_ID, crate::settings::SIZE),
        (crate::system_monitor::APP_ID, monitor),
    ] {
        let _ = write!(
            out,
            "window-rule {{\n    match app-id=\"^{}$\"\n    \
             open-floating true\n    default-column-width {{ fixed {width}; }}\n    \
             default-window-height {{ fixed {height}; }}\n}}\n",
            app_id.replace('.', r"\\."),
        );
    }
    out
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
    let xray = if namespace == PanelKind::PowerMenu.namespace()
        || namespace == SurfaceRole::Lock.namespace()
    {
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
