//! A label in the corner of each screen while the Displays page is up, so the
//! arrangement can be matched to the screens (GNOME's `osdMonitorLabeler`).

use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, Rgba, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceMargin, SurfaceSize,
    SurfaceSpec, box_, row, text,
};
use triton_kit::Theme;

use crate::displays::Display;
use crate::shell::ShellMessage;
use crate::state::SurfaceRole;

/// Room from the screen's corner.
const INSET: i32 = 24;

/// The number a screen goes by, the same here and in the arrangement.
pub fn number(displays: &[Display], name: &str) -> Option<usize> {
    displays
        .iter()
        .position(|d| d.name == name)
        .map(|at| at + 1)
}

pub fn surface_spec(output: &str) -> SurfaceSpec {
    SurfaceSpec {
        namespace: SurfaceRole::DisplayLabel.namespace().to_owned(),
        layer: SurfaceLayer::Overlay,
        anchor: SurfaceAnchor::TOP | SurfaceAnchor::LEFT,
        margin: SurfaceMargin {
            top: INSET,
            left: INSET,
            ..SurfaceMargin::default()
        },
        keyboard: SurfaceKeyboard::None,
        exclusive_zone: -1,
        sizing: SurfaceSize::FitContent {
            max_w: Some(480),
            max_h: Some(120),
        },
        shaped_input: true,
        output: Some(output.to_owned()),
        ..SurfaceSpec::default()
    }
}

pub fn view(number: usize, display: &Display, theme: &Theme) -> Element<ShellMessage> {
    let s = &theme.scheme;
    let disc = box_()
        .size(40.0, 40.0)
        .pill(40.0)
        .items_center()
        .justify_center()
        .bg(Rgba::from_color(s.primary))
        .child(text(number.to_string(), TypeStyle::TITLE_M, s.on_primary));
    row()
        .gap(12.0)
        .p(Edges {
            right: 20.0,
            ..Edges::all(8.0)
        })
        .items_center()
        .pill(56.0)
        .bg(Rgba::from_color(s.primary_container))
        .input_transparent()
        .child(disc)
        .child(text(
            display.title(),
            TypeStyle::TITLE_M,
            s.on_primary_container,
        ))
}
