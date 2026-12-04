//! A live history drawn as a filled line, for the system monitor.

use triton_design::metric::chart as m;
use triton_engine::{Element, LineJoin, Path, Rgba, box_, path};

/// The newest of `values` (each 0 to 1) at the right edge, `slots` apart
/// across the width it is given (it fills it), `height` tall: a line in
/// `color` over a faint fill of it. Fewer values than slots start part of
/// the way in.
pub fn area_chart<M>(values: &[f32], slots: usize, height: f32, color: Rgba) -> Element<M> {
    let frame = box_().w_full().h(height).flex_shrink(0.0);
    chart_lines(frame, values, slots, height, color, m::FILL)
}

/// [`area_chart`]s drawn in order, the last on top, filling a box rounded
/// by `radius` and tinted with the last colour. Lines under the last fill
/// fainter so it stays clear.
pub fn chart_card<M>(
    values: &[&[f32]],
    colors: &[Rgba],
    slots: usize,
    height: f32,
    radius: f32,
) -> Element<M> {
    let top = colors.last().copied().unwrap_or(Rgba::TRANSPARENT);
    let mut card = box_()
        .w_full()
        .h(height)
        .flex_shrink(0.0)
        .rounded(radius)
        .bg(top.with_alpha(top.a * m::TINT))
        .clip();
    let last = values.len().min(colors.len()).saturating_sub(1);
    for (i, (values, &color)) in values.iter().zip(colors).enumerate() {
        let fill = if i == last { m::FILL } else { m::FILL_UNDER };
        card = card.child(chart_lines(
            filling(box_()),
            values,
            slots,
            height,
            color,
            fill,
        ));
    }
    card
}

/// `el` laid over the whole of its parent.
fn filling<M>(el: Element<M>) -> Element<M> {
    el.absolute().inset_xy(0.0, 0.0).w_full().h_full()
}

/// The lines are drawn on a canvas one unit per slot wide and `height` px
/// tall, stretched across whatever width the chart gets.
fn chart_lines<M>(
    frame: Element<M>,
    values: &[f32],
    slots: usize,
    height: f32,
    color: Rgba,
    fill: f32,
) -> Element<M> {
    let slots = slots.max(2);
    let shown = &values[values.len().saturating_sub(slots)..];
    if shown.len() < 2 {
        return frame;
    }
    let width = (slots - 1) as f32;
    let x0 = width - (shown.len() - 1) as f32;
    // The line keeps half its width inside the frame.
    let inset = 1.0;
    let y = |v: f32| inset + (height - 2.0 * inset) * (1.0 - v.clamp(0.0, 1.0));
    let mut line = Path::new().move_to(x0, y(shown[0]));
    for (i, &v) in shown.iter().enumerate().skip(1) {
        line = line.line_to(x0 + i as f32, y(v));
    }
    let mut area = Path::new().move_to(x0, height);
    for (i, &v) in shown.iter().enumerate() {
        area = area.line_to(x0 + i as f32, y(v));
    }
    let area = area.line_to(width, height).close();
    let layer = |p: Path| filling(path::<M>(p).stretch(width, height));
    frame
        .child(layer(area).fill(color.with_alpha(color.a * fill)))
        .child(
            layer(line)
                .stroke(m::STROKE, color)
                .stroke_join(LineJoin::Round),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_is_its_size_whatever_it_holds() {
        let empty: Element<()> = area_chart(&[], 30, 40.0, Rgba::WHITE);
        let full: Element<()> = area_chart(&[0.2; 90], 30, 40.0, Rgba::WHITE);
        let card: Element<()> = chart_card(
            &[&[0.1, 0.5], &[]],
            &[Rgba::WHITE, Rgba::WHITE],
            30,
            40.0,
            8.0,
        );
        drop((empty, full, card));
    }
}
