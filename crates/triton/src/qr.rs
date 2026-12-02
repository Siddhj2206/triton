//! QR codes drawn as runs of dark modules: a Wi-Fi network to share.

use qrcode::{Color, QrCode};
use triton_engine::{Element, Rgba, box_, col, row};

/// Modules of white around the code, which readers need to find it.
const QUIET: usize = 2;

/// `text` as a QR code at most `size` px square, dark on white whatever the
/// theme, since that is what cameras read. `None` if it does not fit one.
pub(crate) fn qr<M: 'static>(text: &str, size: f32, radius: f32) -> Option<Element<M>> {
    let code = QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    // Whole pixels per module keep the edges sharp.
    let module = (size / (width + 2 * QUIET) as f32).floor().max(1.0);
    let side = module * (width + 2 * QUIET) as f32;
    let mut grid = col();
    for line in colors.chunks(width) {
        let mut cells = row().h(module).flex_shrink(0.0);
        let mut x = 0;
        while x < width {
            let dark = line[x] == Color::Dark;
            let run = line[x..]
                .iter()
                .take_while(|c| (**c == Color::Dark) == dark)
                .count();
            let fill = if dark { Rgba::BLACK } else { Rgba::TRANSPARENT };
            cells = cells.child(
                box_()
                    .w(module * run as f32)
                    .h(module)
                    .flex_shrink(0.0)
                    .bg(fill),
            );
            x += run;
        }
        grid = grid.child(cells);
    }
    Some(
        box_()
            .size(side, side)
            .rounded(radius)
            .bg(Rgba::WHITE)
            .items_center()
            .justify_center()
            .child(grid),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_fits_in_a_code() {
        let code = qr::<()>("WIFI:T:WPA;S:Neptune;P:correct horse;;", 200.0, 0.0);
        assert!(code.is_some());
    }
}
