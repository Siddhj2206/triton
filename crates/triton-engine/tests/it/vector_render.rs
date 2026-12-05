//! GPU checks for rotation, gradients and vector paths through the real
//! shaders (headless EGL). Each test also writes a PNG under
//! `target/vector-render/` for eyeballing.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use triton_engine::{
    Element, FontSpec, Gradient, HeadlessRenderer, HeadlessSession, InputEvent, LineCap, LineJoin,
    Path, Rgba, SubtreeTransform, box_, col, path, row, text,
};

const RED: Rgba = Rgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: Rgba = Rgba::new(0.0, 0.0, 1.0, 1.0);
const GREEN: Rgba = Rgba::new(0.0, 1.0, 0.0, 1.0);

struct Shot {
    w: u32,
    rgba: Vec<u8>,
}

impl Shot {
    fn px(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.w + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

fn shoot<M>(name: &str, session: &mut HeadlessSession<M>) -> Shot {
    let mut renderer = HeadlessRenderer::new().expect("headless EGL/GLES3 must initialize");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vector-render");
    std::fs::create_dir_all(&dir).expect("png dir");
    renderer
        .snap_png(session, dir.join(format!("{name}.png")))
        .expect("png");
    let (w, _, rgba) = renderer.render_rgba(session).expect("render");
    Shot { w, rgba }
}

#[test]
fn rotated_box_is_a_diamond_and_hit_tests_exactly() {
    let mut s = HeadlessSession::<&'static str>::new((100.0, 100.0), 1.0);
    s.render(|_| {
        box_()
            .size(100.0, 100.0)
            .items_center()
            .justify_center()
            .child(
                box_()
                    .id("card")
                    .size(50.0, 50.0)
                    .bg(RED)
                    .on_click(|| "tap")
                    .transform(SubtreeTransform::rotation(FRAC_PI_4)),
            )
    });
    let shot = shoot("rotated_box", &mut s);
    // Center filled; the unrotated corner (27, 27) is now outside the diamond;
    // the diamond tip straight above center (50, 18) is inside.
    assert_eq!(shot.px(50, 50), [255, 0, 0, 255]);
    assert_eq!(shot.px(27, 27)[3], 0, "unrotated corner must be empty");
    assert!(shot.px(50, 18)[3] > 200, "rotated tip must be painted");

    // Hit testing follows the rotation: the old corner misses, the tip hits.
    let click = |s: &mut HeadlessSession<&'static str>, x: f32, y: f32| {
        s.dispatch(&InputEvent::PointerMove { x, y });
        s.dispatch(&InputEvent::PointerDown {
            x,
            y,
            button: 0x110,
        });
        s.dispatch(&InputEvent::PointerUp {
            x,
            y,
            button: 0x110,
        })
    };
    assert_eq!(click(&mut s, 27.0, 27.0), Vec::<&str>::new());
    assert_eq!(click(&mut s, 50.0, 18.0), vec!["tap"]);
}

#[test]
fn rotation_carries_children_and_text() {
    let mut s = HeadlessSession::<()>::new((120.0, 120.0), 1.0);
    s.render(|_| {
        box_()
            .size(120.0, 120.0)
            .items_center()
            .justify_center()
            .child(
                col()
                    .size(80.0, 40.0)
                    .bg(BLUE)
                    .transform(SubtreeTransform::rotation(FRAC_PI_2))
                    .child(box_().size(20.0, 40.0).bg(GREEN))
                    .child(text("x", FontSpec::ui(10.0), Rgba::WHITE)),
            )
    });
    let shot = shoot("rotated_children", &mut s);
    // Rotated 90° clockwise about (60, 60): the green child (left 20 px of
    // the 80×40 card) ends up at the top of the now-vertical 40×80 card.
    assert_eq!(shot.px(60, 28), [0, 255, 0, 255], "child rotated to top");
    assert_eq!(shot.px(60, 80), [0, 0, 255, 255], "card body below");
    assert_eq!(shot.px(30, 60)[3], 0, "old horizontal extent is empty");
}

#[test]
fn linear_and_radial_gradient_backgrounds() {
    let mut s = HeadlessSession::<()>::new((200.0, 100.0), 1.0);
    s.render(|_| {
        row()
            .child(
                box_()
                    .size(100.0, 100.0)
                    .bg_gradient(Gradient::linear(0.0).colors([RED, BLUE])),
            )
            .child(
                box_()
                    .size(100.0, 100.0)
                    .fill(Gradient::radial().colors([Rgba::WHITE, Rgba::new(1.0, 1.0, 1.0, 0.0)])),
            )
    });
    let shot = shoot("gradients", &mut s);
    let l = shot.px(2, 50);
    let r = shot.px(97, 50);
    let m = shot.px(50, 50);
    assert!(l[0] > 240 && l[2] < 15, "left edge red: {l:?}");
    assert!(r[2] > 240 && r[0] < 15, "right edge blue: {r:?}");
    assert!(
        (110..145).contains(&m[0]) && (110..145).contains(&m[2]),
        "midpoint mix: {m:?}"
    );
    // Radial: opaque center, transparent at the inscribed edge and corners.
    assert!(shot.px(150, 50)[3] > 245);
    assert!(shot.px(150, 2)[3] < 15);
    assert_eq!(shot.px(199, 0)[3], 0);
}

#[test]
fn path_fill_stroke_trim_and_view_box() {
    let mut s = HeadlessSession::<()>::new((240.0, 80.0), 2.0);
    s.render(|_| {
        row()
            .gap(0.0)
            // Filled circle; the element is sized to the geometry's extent
            // from the origin (70×70).
            .child(path::<()>(Path::circle(40.0, 40.0, 30.0)).fill(RED))
            // Half-trimmed ring stroke with round caps.
            .child(
                path(Path::arc(40.0, 40.0, 30.0, -FRAC_PI_2, 2.0 * PI))
                    .view_box(80.0, 80.0)
                    .stroke(8.0, BLUE)
                    .stroke_cap(LineCap::Round)
                    .trim(0.0, 0.5),
            )
            // A 24×24 SVG check scaled up to 80×80 with a gradient fill.
            .child(
                path(Path::svg("M9 16.2 4.8 12l-1.4 1.4L9 19 21 7l-1.4-1.4z"))
                    .view_box(24.0, 24.0)
                    .size(80.0, 80.0)
                    .fill(Gradient::linear(0.0).colors([GREEN, BLUE])),
            )
    });
    let frame_nodes = &s.frame().nodes;
    assert!(
        frame_nodes
            .iter()
            .any(|n| matches!(n.kind, triton_engine::NodeKind::Path))
    );
    let shot = shoot("paths", &mut s);
    // Circle: center filled, corner empty (buffer px = 2× logical).
    assert_eq!(shot.px(80, 80), [255, 0, 0, 255]);
    assert_eq!(shot.px(4, 4)[3], 0);
    // Ring (starts at x = 70) trimmed to the right half: its right side
    // (local x = 70) is painted, its left side (local x = 10) is empty.
    assert!(shot.px(2 * (70 + 70), 2 * 40)[3] > 200, "right half drawn");
    assert_eq!(shot.px(2 * (70 + 10), 2 * 40)[3], 0, "left half trimmed");
    // Check mark (starts at x = 150): the long stroke passes through
    // (15, 11.6) in 24-unit space (band y 10.2..13 at x = 15).
    let (cx, cy) = (
        2.0 * (150.0 + 15.0 * 80.0 / 24.0),
        2.0 * (11.6 * 80.0 / 24.0),
    );
    let p = shot.px(cx as u32, cy as u32);
    assert!(p[3] > 200, "check stroke painted: {p:?}");
    assert!(
        p[1] < 200 && p[2] > 40,
        "gradient tinted toward blue on the right: {p:?}"
    );
}

#[test]
fn dashed_and_joined_strokes_and_rotated_path() {
    let mut s = HeadlessSession::<()>::new((200.0, 100.0), 1.0);
    s.render(|_| {
        row()
            .child(
                path::<()>(Path::new().move_to(0.0, 50.0).line_to(100.0, 50.0))
                    .size(100.0, 100.0)
                    .stroke(10.0, RED)
                    .dash(&[20.0, 20.0], 0.0),
            )
            .child(
                path(Path::star(50.0, 50.0, 5, 40.0, 18.0))
                    .size(100.0, 100.0)
                    .stroke(4.0, BLUE)
                    .stroke_join(LineJoin::Round)
                    .transform(SubtreeTransform::rotation(PI / 5.0)),
            )
    });
    let shot = shoot("dash_star", &mut s);
    assert_eq!(shot.px(10, 50), [255, 0, 0, 255], "first dash");
    assert_eq!(shot.px(30, 50)[3], 0, "first gap");
    assert_eq!(shot.px(50, 50), [255, 0, 0, 255], "second dash");
    // A 5-point star rotated by 36° points its top tip straight down: the
    // former tip position (150, 10) is now empty, (150, 90) painted.
    assert_eq!(shot.px(150, 12)[3], 0, "rotated away from the top");
    assert!(shot.px(150, 89)[3] > 100, "tip now at the bottom");
}

#[test]
fn moving_a_path_reuses_its_cached_mask() {
    let mut s = HeadlessSession::<()>::new((200.0, 100.0), 1.0);
    let view = |dx: f32| {
        move |_: &mut triton_engine::ViewContext<'_>| -> Element<()> {
            box_().size(200.0, 100.0).child(
                path(Path::star(30.0, 30.0, 6, 28.0, 12.0))
                    .fill(RED)
                    .transform(SubtreeTransform::translation(dx, 0.0)),
            )
        }
    };
    s.render(view(0.0));
    let before = s.text().mask_glyph_count();
    for i in 1..20 {
        // Whole-pixel moves keep the subpixel phase and hit the cache.
        s.render(view(i as f32 * 3.0));
    }
    assert_eq!(s.text().mask_glyph_count(), before);
}

/// GLSL is assembled from shared snippets at runtime (`gpu/shaders.rs`), so
/// nothing checks it at compile time; this fails with the driver's compile /
/// link log if any program is broken.
#[test]
fn all_shader_programs_compile_and_link() {
    if let Err(e) = HeadlessRenderer::new() {
        panic!("shader programs failed to build: {e}");
    }
}

#[test]
fn a_cut_leaves_a_clear_gap_around_the_other_shape() {
    let mut s = HeadlessSession::<()>::new((100.0, 100.0), 1.0);
    s.render(|_| {
        // A red square with a circle and a gap of 5 taken out of its middle.
        path::<()>(Path::rect(0.0, 0.0, 80.0, 80.0))
            .fill(RED)
            .cut(Path::circle(40.0, 40.0, 10.0), 5.0)
    });
    let shot = shoot("cut", &mut s);
    assert_eq!(shot.px(40, 40)[3], 0, "the shape itself is gone");
    assert_eq!(shot.px(52, 40)[3], 0, "and the gap around it");
    assert_eq!(shot.px(60, 40), [255, 0, 0, 255], "the rest is whole");
}

#[test]
fn a_stretched_path_fills_its_box_and_keeps_its_stroke() {
    // A 10 × 10 canvas: a filled left half and a horizontal line across
    // the middle, stretched into a 200 × 40 box.
    let mut s = HeadlessSession::<()>::new((200.0, 40.0), 1.0);
    s.render(|_| {
        box_()
            .w_full()
            .h(40.0)
            .child(
                path::<()>(Path::rect(0.0, 0.0, 5.0, 10.0))
                    .stretch(10.0, 10.0)
                    .absolute()
                    .inset_xy(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .fill(RED),
            )
            .child(
                path::<()>(Path::new().move_to(0.0, 5.0).line_to(10.0, 5.0))
                    .stretch(10.0, 10.0)
                    .absolute()
                    .inset_xy(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .stroke(4.0, BLUE),
            )
    });
    let shot = shoot("stretch", &mut s);
    assert_eq!(shot.px(95, 5), [255, 0, 0, 255], "fill reaches x = 100");
    assert_eq!(shot.px(105, 5)[3], 0, "and stops there");
    assert_eq!(shot.px(195, 20), [0, 0, 255, 255], "line spans the width");
    // 4 px wide whatever the stretch: 2 px either side of y = 20.
    assert_eq!(shot.px(150, 17)[3], 0, "stroke keeps its width");
}

#[test]
fn text_and_path_masks_draw_from_their_own_atlases() {
    use triton_engine::draw::{AtlasKind, DrawBatch};

    let mut s = HeadlessSession::<()>::new((160.0, 40.0), 1.0);
    s.render(|_| {
        row()
            .gap(0.0)
            .child(path::<()>(Path::circle(20.0, 20.0, 16.0)).fill(RED))
            .child(text("Triton", FontSpec::ui(16.0), Rgba::WHITE))
    });
    let kinds: Vec<AtlasKind> = s
        .draw_list()
        .batches
        .iter()
        .filter_map(|b| match b {
            DrawBatch::Glyphs { atlas, .. } => Some(*atlas),
            _ => None,
        })
        .collect();
    assert!(
        kinds.contains(&AtlasKind::Path),
        "the circle is a path mask"
    );
    assert!(kinds.contains(&AtlasKind::Text), "the label is text");
    assert_eq!(s.text().path_mask_count(), 1);
    assert!(s.text().mask_glyph_count() > 0);

    let shot = shoot("text_and_path_atlases", &mut s);
    // Circle center reads the path atlas: solid red.
    assert_eq!(shot.px(20, 20), [255, 0, 0, 255]);
    // The label reads the text atlas: some of its pixels are lit.
    let lit = (40..160)
        .flat_map(|x| (0..40).map(move |y| (x, y)))
        .filter(|&(x, y)| shot.px(x, y)[3] > 128)
        .count();
    assert!(lit > 20, "label drawn: {lit} lit px");
}
