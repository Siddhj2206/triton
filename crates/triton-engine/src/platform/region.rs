//! Wayland regions for rounded shapes.

/// Horizontal rectangles covering a `width` × `height` rounded rect with
/// corner `radii` (`tl, tr, br, bl`) — Wayland regions are unions of
/// rectangles, so a rounded blur or input region is built by banding it. Each
/// band is inset from the sides so it never reaches past the drawn edge.
///
/// `(x, y, width, height)` per band, in the surface's local coordinates.
pub(crate) fn rounded_rect_bands(
    width: u32,
    height: u32,
    radii: [f32; 4],
) -> Vec<(i32, i32, i32, i32)> {
    let w = i32::try_from(width).unwrap_or(i32::MAX);
    let h = i32::try_from(height).unwrap_or(i32::MAX);
    let [tl, tr, br, bl] = radii.map(|r| r.clamp(0.0, w.min(h) as f32 / 2.0));
    let insets = |y| (band_inset(y, h, tl, bl), band_inset(y, h, tr, br));
    let mut bands = Vec::new();
    let mut y = 0;
    while y < h {
        let (left, right) = insets(y);
        let mut bottom = y + 1;
        while bottom < h && insets(bottom) == (left, right) {
            bottom += 1;
        }
        bands.push((left, y, w - left - right, bottom - y));
        y = bottom;
    }
    bands
}

/// How far a pixel row comes in from one side at row `y` of `h`, for that
/// side's corner radii — the quarter circle's x at the row's pixel center,
/// rounded up so the band stays inside the curve.
fn band_inset(y: i32, h: i32, top: f32, bottom: f32) -> i32 {
    let y = y as f32 + 0.5;
    let (r, from_edge) = if y <= h as f32 / 2.0 {
        (top, y)
    } else {
        (bottom, h as f32 - y)
    };
    let d = r - from_edge;
    if d <= 0.0 {
        return 0;
    }
    (r - (r * r - d * d).max(0.0).sqrt()).ceil() as i32
}

#[cfg(test)]
mod tests {
    use super::rounded_rect_bands;

    #[test]
    fn a_tight_corner_stays_tight_in_the_blur_region() {
        let bands = rounded_rect_bands(100, 80, [20.0, 20.0, 4.0, 20.0]);
        let right = |row: i32| {
            let (x, _, w, _) = *bands
                .iter()
                .find(|(_, y, _, h)| (*y..y + h).contains(&row))
                .expect("band");
            100 - x - w
        };
        assert!(right(0) > 10, "{bands:?}");
        assert!(right(79) <= 3, "{bands:?}");
    }
}
