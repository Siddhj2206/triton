//! Headless integration tests for Taffy layout, `DrawList` / `QuadInstance`
//! emission, clipping/scissoring, subtree transforms, hit-testing, and
//! compositor blur/input region collection.
//!
//! Runs without Wayland, EGL, or a GLES3 context.

use triton_design::shape::Point;
use triton_design::wave::{wavy_line, wavy_ring};
use triton_engine::TextEngine;
use triton_engine::draw::DamageRect;
use triton_engine::draw::{
    DrawBatch, DrawList, EdgeFade, IMAGE_CLIP_ROUNDED, IMAGE_CLIP_WAVE, ImageInstance,
    KIND_CAPSULE, KIND_FILL, KIND_SHADOW, KIND_WAVE, QuadInstance, RoundClip, ScissorRect,
};
use triton_engine::image::{ImageData, ImageFit, ImageId, ImageStore, ImageStyle};
use triton_engine::style::{DropShadow, Edges, FontSpec, Rgba, SubtreeTransform};
use triton_engine::ui::{
    Element, InputEvent, InteractionState, Key, Modifiers, NodeKey, ScrollbarStyle, box_, col,
    image, layout_and_paint, polyline, row, text,
};

const EPS: f32 = 1e-3;

fn assert_approx(actual: f32, expected: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= EPS,
        "{label}: expected {expected}, got {actual}"
    );
}

fn assert_rect_approx(actual: [f32; 4], expected: [f32; 4], label: &str) {
    for i in 0..4 {
        assert!(
            (actual[i] - expected[i]).abs() <= EPS,
            "{label}[{i}]: expected {}, got {} (full actual={actual:?}, expected={expected:?})",
            expected[i],
            actual[i]
        );
    }
}

fn collect_quads(draw_list: &DrawList) -> Vec<(Option<ScissorRect>, QuadInstance)> {
    let mut out = Vec::new();
    for batch in &draw_list.batches {
        if let DrawBatch::Quads {
            scissor, instances, ..
        } = batch
        {
            for &q in instances {
                out.push((*scissor, q));
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Msg {
    Click(&'static str),
}

// ── 1. Row/Col Taffy layout coordinates and physical-scale conversion ────────

#[test]
fn row_and_col_layout_scales_from_logical_to_physical_pixels() {
    let build_tree = || -> Element<()> {
        col()
            .w(240.0)
            .h(120.0)
            .p(10.0)
            .gap(8.0)
            .child(
                row()
                    .w(220.0)
                    .h(40.0)
                    .gap(12.0)
                    .child(
                        box_()
                            .w(60.0)
                            .h(40.0)
                            .bg(Rgba::from_rgba(1.0, 0.0, 0.0, 1.0)),
                    )
                    .child(
                        box_()
                            .w(80.0)
                            .h(40.0)
                            .bg(Rgba::from_rgba(0.0, 1.0, 0.0, 1.0)),
                    ),
            )
            .child(
                box_()
                    .w(220.0)
                    .h(50.0)
                    .bg(Rgba::from_rgba(0.0, 0.0, 1.0, 1.0)),
            )
    };

    // Expected logical rectangles:
    //   child 0 (row item 0): x=10, y=10, w=60, h=40
    //   child 1 (row item 1): x=10+60+12=82, y=10, w=80, h=40
    //   child 2 (col item 1): x=10, y=10+40+8=58, w=220, h=50
    let expected_logical = [
        [10.0, 10.0, 60.0, 40.0],
        [82.0, 10.0, 80.0, 40.0],
        [10.0, 58.0, 220.0, 50.0],
    ];

    for scale in [1.0_f32, 1.75_f32] {
        let mut text = TextEngine::new();
        let mut draw_list = DrawList::default();
        let interaction = InteractionState::default();

        let frame = layout_and_paint(
            build_tree(),
            (Some(240.0), Some(120.0)),
            scale,
            &interaction,
            &mut text,
            &ImageStore::new(),
            &mut draw_list,
        );

        assert_approx(frame.content_size.0, 240.0, "content_size.w");
        assert_approx(frame.content_size.1, 120.0, "content_size.h");

        let quads = collect_quads(&draw_list);
        assert_eq!(quads.len(), 3, "three filled leaf quads at scale {scale}");

        for (i, &(_, quad)) in quads.iter().enumerate() {
            let exp = expected_logical[i].map(|v| v * scale);
            assert_rect_approx(quad.dst, exp, &format!("quad[{i}] at scale {scale}"));
            assert_approx(quad.misc[0], KIND_FILL, "quad kind");
            assert_approx(quad.misc[3], 1.0, "quad opacity");
        }
    }
}

// ── 2. DropShadow quad emission (kind 2) and bounding expansion ──────────────

#[test]
fn drop_shadow_emits_kind_2_quad_with_expanded_bounds_before_fill() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let shadow = DropShadow {
        offset_x: 4.0,
        offset_y: 8.0,
        blur: 12.0,
        spread: 2.0,
        color: Rgba::from_rgba(0.0, 0.0, 0.0, 0.35),
    };
    let scale = 1.5_f32;

    let root: Element<()> = col().w(200.0).h(200.0).p(30.0).child(
        box_()
            .w(100.0)
            .h(60.0)
            .rounded(10.0)
            .bg(Rgba::WHITE)
            .shadow(shadow),
    );

    layout_and_paint(
        root,
        (Some(200.0), Some(200.0)),
        scale,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    assert_eq!(quads.len(), 2, "shadow quad followed by fill quad");

    let (shadow_sc, shadow_q) = quads[0];
    let (fill_sc, fill_q) = quads[1];
    assert_eq!(shadow_sc, None);
    assert_eq!(fill_sc, None);

    // Shadow quad must be emitted behind fill with KIND_SHADOW (2.0).
    assert_approx(shadow_q.misc[0], KIND_SHADOW, "shadow kind");
    assert_approx(shadow_q.misc[2], shadow.blur * scale, "shadow blur px");
    assert_approx(shadow_q.misc[3], 1.0, "shadow opacity");
    assert_approx(shadow_q.fill[3], 0.35, "shadow alpha");

    // Bounding expansion: pad = blur * 2 = 24.0; spread = 2.0.
    // Logical box is (30, 30, 100, 60).
    // sx = 30 + 4 - 2 - 24 = 8; sy = 30 + 8 - 2 - 24 = 12;
    // sw = 100 + (2 + 24) * 2 = 152; sh = 60 + (2 + 24) * 2 = 112.
    assert_rect_approx(
        shadow_q.dst,
        [8.0 * scale, 12.0 * scale, 152.0 * scale, 112.0 * scale],
        "shadow expanded dst",
    );
    // Radii expand by spread and scale to physical px: (10 + 2) * 1.5 = 18.
    assert_rect_approx(shadow_q.radii, [18.0; 4], "shadow expanded radii");

    // Fill quad sits on top at the exact unexpanded box.
    assert_approx(fill_q.misc[0], KIND_FILL, "fill kind");
    assert_rect_approx(
        fill_q.dst,
        [30.0 * scale, 30.0 * scale, 100.0 * scale, 60.0 * scale],
        "fill dst",
    );
}

// ── 3. SubtreeTransform (translate + scale + opacity) propagation ────────────

#[test]
fn subtree_transform_propagates_translate_scale_and_opacity_to_children() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let parent_tf = SubtreeTransform {
        translate_x: 10.0,
        translate_y: -4.0,
        scale: 0.5,
        opacity: 0.8,
        ..SubtreeTransform::IDENTITY
    };
    let child_tf = SubtreeTransform {
        translate_x: 6.0,
        translate_y: 2.0,
        scale: 1.0,
        opacity: 0.5,
        ..SubtreeTransform::IDENTITY
    };

    // Parent is (0, 0, 100, 80), center = (50, 40).
    // Parent composed about (50, 40):
    //   s = 0.5, tx = 50*(1-0.5) + 10 = 35, ty = 40*(1-0.5) - 4 = 16, opacity = 0.8
    // Parent screen_rect = (35, 16, 50, 40).
    // Child local rect (with padding 10) = (10, 10, 40, 20).
    // Child composed inside parent (child.scale = 1.0):
    //   s = 0.5, tx = 35 + 0.5*6 = 38, ty = 16 + 0.5*2 = 17, opacity = 0.8*0.5 = 0.4
    // Child screen_rect = (38 + 10*0.5, 17 + 10*0.5, 40*0.5, 20*0.5) = (43, 22, 20, 10).
    let root: Element<()> = col()
        .w(100.0)
        .h(80.0)
        .p(10.0)
        .bg(Rgba::WHITE)
        .rounded(8.0)
        .transform(parent_tf)
        .child(
            box_()
                .w(40.0)
                .h(20.0)
                .bg(Rgba::BLACK)
                .rounded(4.0)
                .transform(child_tf),
        );

    let scale = 2.0_f32;
    layout_and_paint(
        root,
        (Some(100.0), Some(80.0)),
        scale,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    assert_eq!(quads.len(), 2, "parent + child quads");

    let (_, parent_q) = quads[0];
    let (_, child_q) = quads[1];

    assert_rect_approx(
        parent_q.dst,
        [35.0 * scale, 16.0 * scale, 50.0 * scale, 40.0 * scale],
        "parent transformed dst",
    );
    assert_approx(parent_q.misc[3], 0.8, "parent opacity");
    // Radii scale by scale * tf.scale = 2.0 * 0.5 = 1.0.
    assert_rect_approx(parent_q.radii, [8.0; 4], "parent scaled radii");

    assert_rect_approx(
        child_q.dst,
        [43.0 * scale, 22.0 * scale, 20.0 * scale, 10.0 * scale],
        "child transformed dst",
    );
    assert_approx(child_q.misc[3], 0.4, "child compounded opacity");
    assert_rect_approx(child_q.radii, [4.0; 4], "child scaled radii");
}

#[test]
fn zero_opacity_subtree_culls_parent_and_children() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let root: Element<()> = col()
        .w(100.0)
        .h(100.0)
        .bg(Rgba::WHITE)
        .opacity(0.0)
        .child(box_().w(50.0).h(50.0).bg(Rgba::BLACK));

    let frame = layout_and_paint(
        root,
        (Some(100.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    assert_eq!(draw_list.quad_count(), 0);
    assert_eq!(frame.blur_rects, Vec::new());
    assert_eq!(frame.input_rects, Vec::new());
}

// ── 4. Clipping / ScrollArea scissor rect emission ───────────────────────────

#[test]
fn scroll_area_emits_scissor_rect_and_offsets_children_by_scroll() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();
    let scroller_key = NodeKey::named("list");
    interaction.set_scroll_offset(scroller_key, 25.0);

    let scale = 1.5_f32;
    let root: Element<()> = col().w(200.0).h(140.0).p(20.0).child(
        col()
            .id(scroller_key)
            .w(160.0)
            .h(100.0)
            .scroll_y()
            .bg(Rgba::from_rgba(0.1, 0.1, 0.1, 1.0))
            .children((0..4).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE))),
    );

    layout_and_paint(
        root,
        (Some(200.0), Some(140.0)),
        scale,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    // 1 background quad for scroll_area (unclipped) + 4 child quads + 1 scrollbar thumb quad.
    assert_eq!(quads.len(), 6);

    // Container background itself is outside its own clip.
    assert_eq!(quads[0].0, None);

    // Expected scissor for scroll_area logical rect (20, 20, 160, 100) at 1.5x:
    // physical (30, 30, 240, 150).
    let expected_scissor = ScissorRect {
        x: 30,
        y: 30,
        w: 240,
        h: 150,
    };

    for (idx, &(scissor, quad)) in quads[1..5].iter().enumerate() {
        assert_eq!(scissor, Some(expected_scissor), "child {idx} scissor");
        // Child logical y = 20 - 25 (scroll) + idx * 40
        let expected_y = (20.0 - 25.0 + idx as f32 * 40.0) * scale;
        assert_approx(quad.dst[1], expected_y, &format!("child {idx} scrolled y"));
    }

    // Overflowing scroll area also emits a scrollbar thumb clipped to the same scissor.
    assert_eq!(
        quads[5].0,
        Some(expected_scissor),
        "scrollbar thumb scissor"
    );
}

#[test]
fn nested_clip_intersects_parent_and_child_scissors() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let root: Element<()> = col().w(200.0).h(200.0).p(10.0).clip().child(
        col()
            .w(100.0)
            .h(100.0)
            .absolute()
            .inset_xy(150.0, 50.0)
            .clip()
            .child(box_().w(80.0).h(80.0).bg(Rgba::WHITE)),
    );

    layout_and_paint(
        root,
        (Some(200.0), Some(200.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    assert_eq!(quads.len(), 1);
    // Outer clip: (0, 0, 200, 200). Inner clip: (150, 50, 100, 100).
    // Intersection: (150, 50, 50, 100).
    assert_eq!(
        quads[0].0,
        Some(ScissorRect {
            x: 150,
            y: 50,
            w: 50,
            h: 100,
        })
    );
}

// ── 5. Hit-testing: hover, press, click, leave, and visual state fills ───────

#[test]
fn hit_testing_hover_press_state_transitions_and_state_fills() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();

    let idle_col = Rgba::from_rgba(0.2, 0.2, 0.2, 1.0);
    let hover_col = Rgba::from_rgba(0.4, 0.4, 0.4, 1.0);
    let press_col = Rgba::from_rgba(0.8, 0.2, 0.2, 1.0);
    let btn_key = NodeKey::named("action");

    let build = || -> Element<Msg> {
        col().w(200.0).h(100.0).p(20.0).child(
            box_()
                .id(btn_key)
                .w(100.0)
                .h(40.0)
                .bg(idle_col)
                .hover_bg(hover_col)
                .press_bg(press_col)
                .on_click(|| Msg::Click("action")),
        )
    };

    // Initial idle render.
    let frame = layout_and_paint(
        build(),
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );
    assert_eq!(collect_quads(&draw_list)[0].1.fill, idle_col.to_array());
    assert!(!interaction.is_hovered(btn_key));
    assert!(!interaction.is_pressed(btn_key));

    // Move inside button (rect is 20..120, 20..60) -> hovered.
    let (msgs, dirty) = frame.dispatch_event(
        &InputEvent::PointerMove { x: 50.0, y: 35.0 },
        &mut interaction,
    );
    assert!(msgs.is_empty() && dirty);
    assert!(interaction.is_hovered(btn_key));
    assert!(!interaction.is_pressed(btn_key));

    // Repaint reflects hover_bg.
    let frame = layout_and_paint(
        build(),
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );
    assert_eq!(collect_quads(&draw_list)[0].1.fill, hover_col.to_array());

    // Press inside button -> pressed, no click emitted yet.
    let (msgs, dirty) = frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 50.0,
            y: 35.0,
            button: 272,
        },
        &mut interaction,
    );
    assert!(msgs.is_empty() && dirty);
    assert!(interaction.is_pressed(btn_key));

    // Repaint reflects press_bg.
    let frame = layout_and_paint(
        build(),
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );
    assert_eq!(collect_quads(&draw_list)[0].1.fill, press_col.to_array());

    // Release outside button -> clears pressed, does NOT trigger click.
    let (msgs, dirty) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 180.0,
            y: 90.0,
            button: 272,
        },
        &mut interaction,
    );
    assert!(msgs.is_empty() && dirty);
    assert!(!interaction.is_pressed(btn_key));

    // Press and release inside button -> triggers click.
    let _ = frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 50.0,
            y: 35.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, dirty) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 50.0,
            y: 35.0,
            button: 272,
        },
        &mut interaction,
    );
    assert!(dirty);
    assert_eq!(msgs, vec![Msg::Click("action")]);
    assert!(!interaction.is_pressed(btn_key));

    // PointerLeave clears hover.
    let (msgs, dirty) = frame.dispatch_event(&InputEvent::PointerLeave, &mut interaction);
    assert!(msgs.is_empty() && dirty);
    assert!(!interaction.is_hovered(btn_key));
    assert_eq!(interaction.pointer_pos, None);
}

// ── 6. blur_rects and input_rects collection for Glass / Thick / Solid ───────

// ── 7. DropShadow cutout flag and gutter() calculation ───────────────────────

#[test]
fn drop_shadow_cutout_flag_and_gutter_margins() {
    let shadow = DropShadow {
        offset_x: 2.0,
        offset_y: 8.0,
        blur: 14.0,
        spread: 1.0,
        color: Rgba::from_rgba(0.0, 0.0, 0.0, 0.35),
    };

    // Gutter covers blur*2 + spread plus directional offsets, never negative.
    let g = shadow.gutter();
    // pad = 14*2 + 1 = 29; top = 29-8 = 21, right = 29+2 = 31, bottom = 29+8 = 37, left = 29-2 = 27
    assert_approx(g.top, 21.0, "gutter top");
    assert_approx(g.right, 31.0, "gutter right");
    assert_approx(g.bottom, 37.0, "gutter bottom");
    assert_approx(g.left, 27.0, "gutter left");
    assert!(g.top >= 0.0 && g.right >= 0.0 && g.bottom >= 0.0 && g.left >= 0.0);

    // Extreme offset clamps opposite side to 0.0 rather than going negative.
    let extreme = DropShadow {
        offset_x: 100.0,
        offset_y: -100.0,
        blur: 4.0,
        spread: 0.0,
        color: Rgba::from_rgba(0.0, 0.0, 0.0, 0.5),
    };
    let eg = extreme.gutter();
    assert_approx(eg.left, 0.0, "extreme gutter left clamped");
    assert_approx(eg.bottom, 0.0, "extreme gutter bottom clamped");
    assert!(eg.right >= 108.0 && eg.top >= 108.0);

    // Translucent fill (a < 0.99) enables interior shadow cutout (border[3] == 1.0);
    // opaque fill (a == 1.0) disables cutout (border[3] == 0.0).
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let root: Element<()> = row()
        .w(300.0)
        .h(120.0)
        .p(20.0)
        .gap(20.0)
        .child(
            box_()
                .w(80.0)
                .h(60.0)
                .rounded(12.0)
                .bg(Rgba::from_rgba(0.2, 0.2, 0.2, 0.72))
                .shadow(shadow),
        )
        .child(
            box_()
                .w(80.0)
                .h(60.0)
                .rounded(12.0)
                .bg(Rgba::from_rgba(0.2, 0.2, 0.2, 1.0))
                .shadow(shadow),
        );

    layout_and_paint(
        root,
        (Some(300.0), Some(120.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let shadow_quads: Vec<QuadInstance> = collect_quads(&draw_list)
        .into_iter()
        .map(|(_, q)| q)
        .filter(|q| (q.misc[0] - KIND_SHADOW).abs() < EPS)
        .collect();
    assert_eq!(shadow_quads.len(), 2, "two shadow quads emitted");
    assert_approx(
        shadow_quads[0].border[3],
        1.0,
        "translucent fill enables cutout",
    );
    assert_approx(
        shadow_quads[1].border[3],
        0.0,
        "opaque fill disables cutout",
    );
}

// ── 8. Wave element emits KIND_WAVE quad ─────────────────────────────────────

#[test]
fn wave_element_emits_kind_wave_quad() {
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let root: Element<()> = row()
        .w(200.0)
        .h(100.0)
        .gap(16.0)
        .child(box_().w(48.0).h(48.0).bg(Rgba::WHITE).wave())
        .child(
            box_()
                .w(48.0)
                .h(48.0)
                .bg(Rgba::from_rgba(0.2, 0.5, 1.0, 1.0))
                .wave_animated(1.25, 0.04),
        );

    layout_and_paint(
        root,
        (Some(200.0), Some(100.0)),
        2.0,
        &interaction,
        &mut text_engine,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    assert_eq!(quads.len(), 2, "two wave quads emitted");

    let (_, default_wave) = quads[0];
    assert_approx(default_wave.misc[0], KIND_WAVE, "default wave kind");
    assert_rect_approx(
        default_wave.radii,
        [0.0, 0.075, 9.0, 0.0],
        "default wave params",
    );

    let (_, anim_wave) = quads[1];
    assert_approx(anim_wave.misc[0], KIND_WAVE, "animated wave kind");
    assert_rect_approx(
        anim_wave.radii,
        [1.25, 0.04, 9.0, 0.0],
        "animated wave params",
    );
}

// ── 8b. A rounded clip clips its children to its corners ─────────────────────

#[test]
fn a_rounded_clip_masks_its_children_to_the_corners() {
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();
    let scale = 2.0_f32;
    let root: Element<()> = col().w(200.0).h(100.0).p(10.0).child(
        box_()
            .w(120.0)
            .h(40.0)
            .rounded(8.0)
            .clip()
            .child(box_().w(120.0).h(40.0).bg(Rgba::WHITE)),
    );
    layout_and_paint(
        root,
        (Some(200.0), Some(100.0)),
        scale,
        &interaction,
        &mut text_engine,
        &ImageStore::new(),
        &mut draw_list,
    );
    let round = draw_list.batches.iter().find_map(|batch| match batch {
        DrawBatch::Quads {
            edge_fade: Some(fade),
            ..
        } => Some(fade.round),
        _ => None,
    });
    assert_eq!(
        round,
        Some(RoundClip {
            rect: [20.0, 20.0, 240.0, 80.0],
            radii: [16.0; 4],
        })
    );
}

// ── 9. EdgeFade propagates to child quads and glyphs ─────────────────────────

#[test]
fn edge_fade_propagates_to_child_quads_and_glyphs() {
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let scale = 1.5_f32;
    let fade_edges = Edges {
        top: 6.0,
        right: 12.0,
        bottom: 8.0,
        left: 10.0,
    };

    let root: Element<()> = col().w(240.0).h(120.0).p(20.0).child(
        col()
            .w(200.0)
            .h(80.0)
            .bg(Rgba::from_rgba(0.1, 0.1, 0.1, 1.0))
            .edge_fade(fade_edges)
            .child(box_().w(100.0).h(20.0).bg(Rgba::WHITE))
            .child(text("Hello", FontSpec::ui(14.0), Rgba::WHITE)),
    );

    layout_and_paint(
        root,
        (Some(240.0), Some(120.0)),
        scale,
        &interaction,
        &mut text_engine,
        &ImageStore::new(),
        &mut draw_list,
    );

    let expected_fade = EdgeFade {
        rect: [20.0 * scale, 20.0 * scale, 200.0 * scale, 80.0 * scale],
        widths: [
            fade_edges.left * scale,
            fade_edges.right * scale,
            fade_edges.top * scale,
            fade_edges.bottom * scale,
        ],
        round: RoundClip::default(),
    };

    let mut quad_batches = Vec::new();
    let mut glyph_batches = Vec::new();
    for batch in &draw_list.batches {
        match batch {
            DrawBatch::Quads {
                edge_fade,
                instances,
                ..
            } => quad_batches.push((*edge_fade, instances.len())),
            DrawBatch::Glyphs {
                edge_fade,
                instances,
                ..
            } => glyph_batches.push((*edge_fade, instances.len())),
            DrawBatch::Images { .. } => {}
        }
    }

    // First quad batch is the parent container itself (no edge_fade),
    // second quad batch is the child box (with expected_fade).
    assert_eq!(
        quad_batches.len(),
        2,
        "parent and child should be in separate quad batches"
    );
    assert_eq!(quad_batches[0], (None, 1));
    assert_eq!(quad_batches[1], (Some(expected_fade), 1));

    // Glyph batch for the child text inherits the same edge_fade.
    assert_eq!(glyph_batches.len(), 1, "one faded glyph batch");
    assert_eq!(glyph_batches[0].0, Some(expected_fade));
    assert!(glyph_batches[0].1 > 0, "glyphs emitted for 'Hello'");
}

// ── 10. Image elements: fits, clips, crossfade, fx, and z-order ──────────────

fn image_store_with(w: u32, h: u32) -> (ImageStore, ImageId) {
    let mut store = ImageStore::new();
    let data =
        ImageData::from_rgba(w, h, vec![255; (w * h * 4) as usize]).expect("valid image data");
    let id = store.insert(data);
    (store, id)
}

type ImageDraw = (
    Option<ScissorRect>,
    Option<EdgeFade>,
    ImageId,
    Option<ImageId>,
    ImageInstance,
);

fn collect_images(draw_list: &DrawList) -> Vec<ImageDraw> {
    let mut out = Vec::new();
    for batch in &draw_list.batches {
        if let DrawBatch::Images {
            image_id,
            crossfade_to,
            scissor,
            edge_fade,
            instances,
            ..
        } = batch
        {
            for &inst in instances {
                out.push((*scissor, *edge_fade, *image_id, *crossfade_to, inst));
            }
        }
    }
    out
}

#[test]
fn image_cover_contain_and_fill_emit_correct_dst_and_uv() {
    let scale = 1.5_f32;
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let (mut store, cover_id) = image_store_with(200, 100);
    let contain_id =
        store.insert(ImageData::from_rgba(200, 100, vec![255; 200 * 100 * 4]).expect("img"));
    let fill_id = store.insert(ImageData::from_rgba(64, 64, vec![255; 64 * 64 * 4]).expect("img"));

    let style = |fit| ImageStyle {
        fit,
        ..ImageStyle::default()
    };
    let root: Element<()> = col()
        .w(100.0)
        .h(300.0)
        .child(image(cover_id, style(ImageFit::Cover)).w(100.0).h(100.0))
        .child(
            image(contain_id, style(ImageFit::Contain))
                .w(100.0)
                .h(100.0),
        )
        .child(image(fill_id, style(ImageFit::Fill)).w(100.0).h(100.0));

    layout_and_paint(
        root,
        (Some(100.0), Some(300.0)),
        scale,
        &interaction,
        &mut text_engine,
        &store,
        &mut draw_list,
    );

    let images = collect_images(&draw_list);
    assert_eq!(images.len(), 3, "one image instance per element");
    assert_eq!(draw_list.image_count(), 3);

    // Cover: 200x100 into 100x100 -> src_aspect 2 > dst_aspect 1: crop x by 50%.
    let (_, _, id0, _, cover) = images[0];
    assert_eq!(id0, cover_id);
    assert_rect_approx(cover.dst, [0.0, 0.0, 150.0, 150.0], "cover dst");
    assert_rect_approx(cover.uv0, [0.25, 0.0, 0.5, 1.0], "cover uv0");

    // Contain: letterbox 100x50 centered vertically inside y=100..200 slot.
    let (_, _, id1, _, contain) = images[1];
    assert_eq!(id1, contain_id);
    assert_rect_approx(
        contain.dst,
        [0.0, (100.0 + 25.0) * scale, 150.0, 75.0],
        "contain letterboxed dst",
    );
    assert_rect_approx(contain.uv0, [0.0, 0.0, 1.0, 1.0], "contain uv0");

    // Fill: full dst, full UVs.
    let (_, _, id2, _, fill) = images[2];
    assert_eq!(id2, fill_id);
    assert_rect_approx(fill.dst, [0.0, 300.0, 150.0, 150.0], "fill dst");
    assert_rect_approx(fill.uv0, [0.0, 0.0, 1.0, 1.0], "fill uv0");
}

#[test]
fn image_rounded_wave_and_border_clips_without_spurious_quads() {
    let scale = 1.5_f32;
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let (mut store, id_round) = image_store_with(64, 64);
    let id_wave = store.insert(ImageData::from_rgba(64, 64, vec![255; 64 * 64 * 4]).expect("img"));
    let id_anim = store.insert(ImageData::from_rgba(64, 64, vec![255; 64 * 64 * 4]).expect("img"));
    let id_border =
        store.insert(ImageData::from_rgba(64, 64, vec![255; 64 * 64 * 4]).expect("img"));

    let root: Element<()> = row()
        .w(280.0)
        .h(60.0)
        .gap(10.0)
        .child(
            image(id_round, ImageStyle::default())
                .w(60.0)
                .h(60.0)
                .rounded(12.0)
                .smoothing(0.6),
        )
        .child(image(id_wave, ImageStyle::default()).w(60.0).h(60.0).wave())
        .child(
            image(id_anim, ImageStyle::default())
                .w(60.0)
                .h(60.0)
                .wave_animated(1.25, 0.04),
        )
        .child(
            image(id_border, ImageStyle::default())
                .w(60.0)
                .h(60.0)
                .wave()
                .border(2.0, Rgba::WHITE),
        );

    layout_and_paint(
        root,
        (Some(280.0), Some(60.0)),
        scale,
        &interaction,
        &mut text_engine,
        &store,
        &mut draw_list,
    );

    // Image elements own their clip/border inside the textured pass: no
    // KIND_WAVE or border quads may be emitted over/under the images.
    assert_eq!(draw_list.quad_count(), 0, "no shape quads for pure images");

    let images = collect_images(&draw_list);
    assert_eq!(images.len(), 4);

    let (_, _, _, _, rounded) = images[0];
    assert_approx(rounded.misc[0], IMAGE_CLIP_ROUNDED, "rounded clip mode");
    assert_rect_approx(
        rounded.radii,
        [12.0 * scale; 4],
        "rounded radii in buffer px",
    );
    assert_approx(rounded.misc[1], 0.6, "smoothing");

    let (_, _, _, _, wave) = images[1];
    assert_approx(wave.misc[0], IMAGE_CLIP_WAVE, "wave clip mode");
    assert_rect_approx(wave.radii, [0.0, 0.075, 9.0, 0.0], "default wave params");

    let (_, _, _, _, anim) = images[2];
    assert_approx(anim.misc[0], IMAGE_CLIP_WAVE, "animated wave clip mode");
    assert_rect_approx(anim.radii, [1.25, 0.04, 9.0, 0.0], "animated wave params");

    let (_, _, _, _, bordered) = images[3];
    assert_approx(bordered.misc[0], IMAGE_CLIP_WAVE, "bordered wave clip mode");
    assert_approx(
        bordered.misc[2],
        2.0 * scale,
        "border width carried by the image instance",
    );
    assert_eq!(bordered.border, Rgba::WHITE.to_array(), "border color");
}

#[test]
fn image_crossfade_uses_independent_uvs_per_source_aspect() {
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    // Wide source A (2:1) crossfading into tall source B (1:4).
    let (mut store, id_a) = image_store_with(400, 200);
    let id_b = store.insert(ImageData::from_rgba(100, 400, vec![255; 100 * 400 * 4]).expect("img"));

    let style = ImageStyle {
        fit: ImageFit::Cover,
        crossfade_to: Some(id_b),
        crossfade_t: 0.5,
        ..ImageStyle::default()
    };
    let root: Element<()> = col()
        .w(100.0)
        .h(100.0)
        .child(image(id_a, style).w(100.0).h(100.0));

    layout_and_paint(
        root,
        (Some(100.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text_engine,
        &store,
        &mut draw_list,
    );

    let images = collect_images(&draw_list);
    assert_eq!(images.len(), 1);
    let (_, _, id, crossfade_to, inst) = images[0];
    assert_eq!(id, id_a);
    assert_eq!(crossfade_to, Some(id_b));
    // Source A 400x200 into 100x100: crop x -> [0.25, 0, 0.5, 1].
    assert_rect_approx(inst.uv0, [0.25, 0.0, 0.5, 1.0], "crossfade uv0");
    // Source B 100x400 into 100x100: src_aspect 0.25 -> vh 0.25, v0 0.375.
    assert_rect_approx(inst.uv1, [0.0, 0.375, 1.0, 0.25], "crossfade uv1");
    assert_approx(inst.fx[0], 0.5, "crossfade_t");

    // Non-zero crossfade_t with crossfade_to: None must clamp to 0.0 so no
    // ghost blend happens against a missing second texture.
    let mut dl_none = DrawList::default();
    let stale_style = ImageStyle {
        fit: ImageFit::Cover,
        crossfade_to: None,
        crossfade_t: 0.75,
        ..ImageStyle::default()
    };
    layout_and_paint(
        col()
            .w(100.0)
            .h(100.0)
            .child(image::<()>(id_a, stale_style).w(100.0).h(100.0)),
        (Some(100.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text_engine,
        &store,
        &mut dl_none,
    );
    let imgs_none = collect_images(&dl_none);
    assert_eq!(imgs_none.len(), 1);
    assert_approx(imgs_none[0].4.fx[0], 0.0, "gated crossfade_t");
}

#[test]
fn image_fx_opacity_transform_scissor_and_edge_fade_propagate() {
    let scale = 2.0_f32;
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let (store, id) = image_store_with(64, 64);
    let tf = SubtreeTransform {
        translate_x: 8.0,
        translate_y: 4.0,
        scale: 0.5,
        opacity: 0.6,
        ..SubtreeTransform::IDENTITY
    };
    let fade_edges = Edges {
        top: 5.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    let style = ImageStyle {
        blur: 0.5,
        desaturate: 0.25,
        opacity: 0.5,
        ..ImageStyle::default()
    };

    let root: Element<()> = col()
        .w(200.0)
        .h(100.0)
        .clip()
        .edge_fade(fade_edges)
        .child(box_().transform(tf).child(image(id, style).w(50.0).h(50.0)));

    layout_and_paint(
        root,
        (Some(200.0), Some(100.0)),
        scale,
        &interaction,
        &mut text_engine,
        &store,
        &mut draw_list,
    );

    let images = collect_images(&draw_list);
    assert_eq!(images.len(), 1);
    let (scissor, edge_fade, _, _, inst) = images[0];

    // Clip on the parent produces a physical scissor for the image batch.
    assert_eq!(
        scissor,
        Some(ScissorRect {
            x: 0,
            y: 0,
            w: 400,
            h: 200,
        })
    );
    // Parent edge_fade flows onto the image batch, scaled to buffer px.
    assert_eq!(
        edge_fade,
        Some(EdgeFade {
            rect: [0.0, 0.0, 400.0, 200.0],
            widths: [0.0, 0.0, 10.0, 0.0],
            round: RoundClip::default(),
        })
    );
    // Blur/desaturate pass through; opacity composes style * subtree tf.
    assert_approx(inst.fx[1], 0.5, "blur");
    assert_approx(inst.fx[2], 0.25, "desaturate");
    assert_approx(inst.misc[3], 0.3, "style.opacity * tf.opacity");

    // box_ stretches to the column's 200px width, so its center is (100,25)
    // and tf composes about that: tx = 8 + 100*(1-0.5) = 58, ty = 4 + 25*0.5
    // = 16.5. The 50x50 image sits at its left edge at buffer scale 2:
    //   dst = (58*2, 16.5*2, 50*0.5*2, 50*0.5*2) = (116, 33, 50, 50)
    assert_rect_approx(inst.dst, [116.0, 33.0, 50.0, 50.0], "transformed dst");
}

#[test]
fn image_batches_preserve_z_order_with_quads_and_glyphs() {
    let mut text_engine = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let (store, id) = image_store_with(64, 64);

    let root: Element<()> = col()
        .w(100.0)
        .h(400.0)
        .child(box_().w(100.0).h(100.0).bg(Rgba::WHITE))
        .child(image(id, ImageStyle::default()).w(100.0).h(100.0))
        .child(
            text("Hi", FontSpec::ui(14.0), Rgba::WHITE)
                .w(100.0)
                .h(100.0),
        )
        .child(box_().w(100.0).h(100.0).bg(Rgba::BLACK));

    layout_and_paint(
        root,
        (Some(100.0), Some(400.0)),
        1.0,
        &interaction,
        &mut text_engine,
        &store,
        &mut draw_list,
    );

    let kinds: Vec<&'static str> = draw_list
        .batches
        .iter()
        .map(|b| match b {
            DrawBatch::Quads { .. } => "quads",
            DrawBatch::Images { .. } => "images",
            DrawBatch::Glyphs { .. } => "glyphs",
        })
        .collect();
    assert_eq!(
        kinds,
        vec!["quads", "images", "glyphs", "quads"],
        "quad -> image -> glyph -> quad z-order preserved"
    );
}

// ── 12. `DrawList::diff_bounds` for buffer-age partial damage ────────────────

fn quad_at(x: f32, y: f32, w: f32, h: f32) -> QuadInstance {
    QuadInstance {
        dst: [x, y, w, h],
        ..QuadInstance::default()
    }
}

#[test]
fn diff_bounds_identical_frames_return_none() {
    let mut a = DrawList::default();
    a.push_quad(None, quad_at(10.0, 10.0, 20.0, 20.0));
    let b = a.clone();
    assert_eq!(a.diff_bounds(&b), None);
    assert_eq!(DrawList::default().diff_bounds(&DrawList::default()), None);
}

#[test]
fn diff_bounds_changed_quad_returns_padded_rect() {
    let mut a = DrawList::default();
    a.push_quad(None, quad_at(10.0, 10.0, 20.0, 20.0));
    a.push_quad(None, quad_at(60.0, 60.0, 10.0, 10.0));

    let mut b = a.clone();
    // Change only the second instance's fill color.
    let DrawBatch::Quads { instances, .. } = &mut b.batches[0] else {
        panic!("quads");
    };
    instances[1].fill = [1.0, 0.0, 0.0, 1.0];

    // Second quad at (60,60,10,10) padded 2px -> (58,58,14,14).
    assert_eq!(
        b.diff_bounds(&a),
        Some(DamageRect {
            x: 58,
            y: 58,
            w: 14,
            h: 14,
        })
    );
}

#[test]
fn diff_bounds_moved_or_removed_quad_unions_old_and_new() {
    let mut a = DrawList::default();
    a.push_quad(None, quad_at(10.0, 10.0, 20.0, 20.0));
    let mut b = DrawList::default();
    b.push_quad(None, quad_at(40.0, 10.0, 20.0, 20.0));

    // Moved: union of (8,8,24,24) and (38,8,24,24) -> (8,8,54,24).
    assert_eq!(
        b.diff_bounds(&a),
        Some(DamageRect {
            x: 8,
            y: 8,
            w: 54,
            h: 24,
        })
    );

    // Removed instance: only the old rect is dirty.
    let c = {
        let mut c = DrawList::default();
        c.push_quad(None, quad_at(10.0, 10.0, 20.0, 20.0));
        c
    };
    let mut two = DrawList::default();
    two.push_quad(None, quad_at(10.0, 10.0, 20.0, 20.0));
    two.push_quad(None, quad_at(40.0, 10.0, 20.0, 20.0));
    assert_eq!(
        c.diff_bounds(&two),
        Some(DamageRect {
            x: 38,
            y: 8,
            w: 24,
            h: 24,
        })
    );
}

// ── 15. ScrollbarStyle: custom thumb geometry/color, hidden thumb ────────────

fn styled_scroll_tree() -> Element<()> {
    col().w(200.0).h(140.0).p(20.0).child(
        col()
            .id("list")
            .w(160.0)
            .h(100.0)
            .scroll_y()
            .bg(Rgba::from_rgba(0.1, 0.1, 0.1, 1.0))
            .scrollbar_style(ScrollbarStyle {
                width: 10.0,
                margin: 4.0,
                track_inset: 8.0,
                min_thumb: 24.0,
                color: Rgba::from_rgba(1.0, 0.0, 0.0, 0.75),
            })
            .children((0..4).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE))),
    )
}

#[test]
fn scroll_area_uses_custom_scrollbar_style_for_thumb() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();
    let scale = 1.0_f32;

    layout_and_paint(
        styled_scroll_tree(),
        (Some(200.0), Some(140.0)),
        scale,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    // bg + 3 visible children (row 3 at y=120..160 is culled outside h=100) + 1 thumb = 5
    assert_eq!(quads.len(), 5);
    let thumb = quads[4].1;

    // Scroll rect (20,20,160,100): thumb_x = 20 + 160 - (10 + 4) = 166.
    assert_rect_approx(
        thumb.dst,
        [166.0, thumb.dst[1], 10.0, thumb.dst[3]],
        "thumb dst",
    );
    assert_eq!(thumb.fill, [1.0, 0.0, 0.0, 0.75]);
    // Pill radii = width / 2.
    assert_rect_approx(thumb.radii, [5.0; 4], "thumb radii");

    // Track: h=100, content=160 → thumb_h = (100/160) * (100 - 16) = 52.5.
    assert_approx(thumb.dst[3], 52.5, "thumb length from track_inset");
    assert_approx(thumb.dst[1], 28.0, "thumb y = rect.y + track_inset");
}

#[test]
fn scroll_area_default_scrollbar_matches_legacy_geometry() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    layout_and_paint(
        col::<()>().w(200.0).h(140.0).p(20.0).child(
            col()
                .id("list")
                .w(160.0)
                .h(100.0)
                .scroll_y()
                .bg(Rgba::from_rgba(0.1, 0.1, 0.1, 1.0))
                .children((0..4).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE))),
        ),
        (Some(200.0), Some(140.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    // bg + 3 visible children (row 3 culled) + 1 thumb = 5
    assert_eq!(quads.len(), 5);
    let thumb = quads[4].1;
    // Legacy: w 3.5, margin 2 → x = 20 + 160 - 5.5 = 174.5; alpha 0.24.
    assert_approx(thumb.dst[2], 3.5, "default thumb width");
    assert_approx(thumb.dst[0], 174.5, "default thumb x");
    assert_approx(thumb.fill[3], 0.24, "default thumb alpha");
}

#[test]
fn scroll_area_hides_thumb_when_scrollbar_width_is_zero() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    layout_and_paint(
        col::<()>().w(200.0).h(140.0).p(20.0).child(
            col()
                .id("list")
                .w(160.0)
                .h(100.0)
                .scroll_y()
                .bg(Rgba::from_rgba(0.1, 0.1, 0.1, 1.0))
                .scrollbar_style(ScrollbarStyle {
                    width: 0.0,
                    ..ScrollbarStyle::default()
                })
                .children((0..4).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE))),
        ),
        (Some(200.0), Some(140.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // bg + 3 visible children (row 3 culled), no thumb.
    assert_eq!(collect_quads(&draw_list).len(), 4);
}

// ── 16. child_opt inside a scroll container keeps intrinsic height ────────────

#[test]
fn scroll_area_child_opt_does_not_shrink_child() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();

    let root: Element<()> = col()
        .id("scroller")
        .w(100.0)
        .h(30.0)
        .scroll_y()
        .child_opt(Some(box_().w(100.0).h(40.0).bg(Rgba::WHITE)));

    layout_and_paint(
        root,
        (Some(100.0), Some(30.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    let quads = collect_quads(&draw_list);
    // The 40px child must not be flex-shrunk into the 30px viewport.
    assert!(
        quads
            .iter()
            .any(|(_, q)| { (q.dst[3] - 40.0).abs() < 1e-3 }),
        "child_opt child should keep its 40px height inside a scroll container"
    );
}

// ── 17. scroll_hovered: pointer-over tracking for scroll containers ───────────

#[test]
fn scroll_hovered_tracks_pointer_over_scrollable_and_children() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();
    let scroller = NodeKey::named("scroller");

    let root: Element<Msg> = col().w(200.0).h(140.0).child(
        col()
            .id(scroller)
            .w(200.0)
            .h(100.0)
            .scroll_y()
            .child(box_().w(200.0).h(60.0))
            .child(
                box_()
                    .id("row")
                    .w(200.0)
                    .h(60.0)
                    .on_click(|| Msg::Click("row")),
            ),
    );

    let frame = layout_and_paint(
        root,
        (Some(200.0), Some(140.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // Over the plain (non-interactive) child region: scroll container is hovered.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 50.0, y: 30.0 },
        &mut interaction,
    );
    assert!(interaction.is_scroll_hovered(scroller));
    assert_eq!(interaction.hovered, None);

    // Over the interactive child: row is hovered AND the scroll viewport counts.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 50.0, y: 90.0 },
        &mut interaction,
    );
    assert!(interaction.is_scroll_hovered(scroller));
    assert_eq!(interaction.hovered, Some(NodeKey::named("row")));

    // Outside the scroll viewport entirely.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 50.0, y: 130.0 },
        &mut interaction,
    );
    assert!(!interaction.is_scroll_hovered(scroller));

    // Re-hover then leave: state clears.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 50.0, y: 30.0 },
        &mut interaction,
    );
    assert!(interaction.is_scroll_hovered(scroller));
    frame.dispatch_event(&InputEvent::PointerLeave, &mut interaction);
    assert!(!interaction.is_scroll_hovered(scroller));
}

// ── 18. input_opaque: modal hit-blocking for elements painted on top ──────────

#[test]
fn input_opaque_blocks_click_and_scroll_to_elements_beneath() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();
    let scroller = NodeKey::named("scroller");

    // A button and a scroll area sit beneath an opaque modal card.
    let root: Element<Msg> = col().w(200.0).h(200.0).child(
        box_().w(200.0).h(200.0).children([
            col()
                .w(200.0)
                .h(200.0)
                .child(
                    box_()
                        .id("under-btn")
                        .absolute()
                        .inset_xy(10.0, 10.0)
                        .w(80.0)
                        .h(40.0)
                        .on_click(|| Msg::Click("under")),
                )
                .child(
                    col()
                        .id(scroller)
                        .absolute()
                        .inset_xy(10.0, 60.0)
                        .w(80.0)
                        .h(60.0)
                        .scroll_y()
                        .children((0..4).map(|_| box_().w(80.0).h(40.0).bg(Rgba::WHITE))),
                ),
            box_()
                .id("modal-card")
                .absolute()
                .inset_xy(0.0, 0.0)
                .w(200.0)
                .h(200.0)
                .bg(Rgba::from_rgba(0.2, 0.2, 0.2, 0.9))
                .input_opaque(),
        ]),
    );

    let frame = layout_and_paint(
        root,
        (Some(200.0), Some(200.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // Click through the modal card onto the hidden button: swallowed.
    let (m_down, _) = frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 30.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(m_down, Vec::<Msg>::new());
    assert_eq!(interaction.pressed, Some(NodeKey::named("modal-card")));
    let (m_up, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 30.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(
        m_up,
        Vec::<Msg>::new(),
        "opaque card must swallow the click"
    );

    // Wheel over the modal card must not scroll the covered scroll area.
    let (m_scroll, _) = frame.dispatch_event(
        &InputEvent::Scroll {
            x: 30.0,
            y: 80.0,
            delta_y: 50.0,
        },
        &mut interaction,
    );
    assert_eq!(m_scroll, Vec::<Msg>::new());
    assert_eq!(interaction.scroll_offset(scroller), 0.0);

    // The covered button is also not hoverable.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 30.0, y: 20.0 },
        &mut interaction,
    );
    assert_eq!(interaction.hovered, Some(NodeKey::named("modal-card")));
}

#[test]
fn input_opaque_does_not_block_elements_painted_after_it() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();

    let root: Element<Msg> = col().w(200.0).h(200.0).child(
        box_().w(200.0).h(200.0).children([
            box_()
                .id("modal-card")
                .absolute()
                .inset_xy(0.0, 0.0)
                .w(200.0)
                .h(200.0)
                .bg(Rgba::from_rgba(0.2, 0.2, 0.2, 0.9))
                .input_opaque(),
            box_()
                .id("on-top-btn")
                .absolute()
                .inset_xy(50.0, 50.0)
                .w(80.0)
                .h(40.0)
                .on_click(|| Msg::Click("top")),
        ]),
    );

    let frame = layout_and_paint(
        root,
        (Some(200.0), Some(200.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 60.0,
            y: 60.0,
            button: 272,
        },
        &mut interaction,
    );
    let (m, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 60.0,
            y: 60.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(m, vec![Msg::Click("top")]);
}

#[test]
fn polyline_emits_capsule_quads_for_wavy_line_ring_and_single_point() {
    let mut text = TextEngine::new();
    let interaction = InteractionState::default();
    let images = ImageStore::new();

    for scale in [1.0_f32, 1.75_f32] {
        let mut draw_list = DrawList::default();
        let line_pts = wavy_line(Point::new(0.0, 8.0), 30.0, 3.0, 40.0, 0.25);
        let ring_pts = wavy_ring(Point::new(20.0, 20.0), 34.0, 0.75, 0.0);
        let expected_segs = (line_pts.len() - 1) + (ring_pts.len() - 1) + 1;

        let root: Element<()> = col()
            .w(120.0)
            .h(100.0)
            .child(
                polyline(line_pts, 4.0, Rgba::from_rgba(0.4, 0.6, 1.0, 1.0))
                    .w(60.0)
                    .h(16.0),
            )
            .child(
                polyline(ring_pts, 3.0, Rgba::from_rgba(1.0, 0.5, 0.2, 1.0))
                    .w(40.0)
                    .h(40.0),
            )
            .child(
                polyline(vec![Point::new(5.0, 5.0)], 6.0, Rgba::WHITE)
                    .w(10.0)
                    .h(10.0),
            )
            .child(polyline(Vec::new(), 4.0, Rgba::WHITE).w(10.0).h(10.0));

        layout_and_paint(
            root,
            (Some(120.0), Some(100.0)),
            scale,
            &interaction,
            &mut text,
            &images,
            &mut draw_list,
        );

        let capsules: Vec<QuadInstance> = collect_quads(&draw_list)
            .into_iter()
            .map(|(_, q)| q)
            .filter(|q| (q.misc[0] - KIND_CAPSULE).abs() < EPS)
            .collect();
        assert_eq!(
            capsules.len(),
            expected_segs,
            "scale {scale}: capsule count should match segments + single dot"
        );
        // First segment comes from wavy_line with stroke width 4.0 -> radius 2.0 * scale.
        assert_approx(capsules[0].misc[2], 2.0 * scale, "line capsule radius");
        // Last capsule is the single-point dot with stroke width 6.0 -> radius 3.0 * scale.
        let dot = capsules[capsules.len() - 1];
        assert_approx(dot.misc[2], 3.0 * scale, "dot capsule radius");
        assert_approx(dot.radii[0], dot.radii[2], "dot a.x == b.x");
        assert_approx(dot.radii[1], dot.radii[3], "dot a.y == b.y");
    }
}

#[test]
fn hoverable_tracks_ancestor_hover_over_interactive_children_and_respects_input_opaque() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();

    let card_key = NodeKey::named("toast-card");
    let btn_key = NodeKey::named("dismiss-btn");
    let modal_key = NodeKey::named("modal");

    let root: Element<Msg> = box_().w(240.0).h(120.0).children([
        row().id(card_key).w(200.0).h(80.0).hoverable().child(
            box_()
                .id(btn_key)
                .w(40.0)
                .h(40.0)
                .on_click(|| Msg::Click("dismiss")),
        ),
        box_()
            .id(modal_key)
            .absolute()
            .inset_xy(120.0, 0.0)
            .w(120.0)
            .h(120.0)
            .input_opaque(),
    ]);

    let frame = layout_and_paint(
        root,
        (Some(240.0), Some(120.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // Hovering child button keeps parent card in hovered_keys.
    let (_, dirty) = frame.dispatch_event(
        &InputEvent::PointerMove { x: 20.0, y: 20.0 },
        &mut interaction,
    );
    assert!(dirty);
    assert!(interaction.is_hovered(btn_key));
    assert!(interaction.is_hovered_within(btn_key));
    assert!(interaction.is_hovered_within(card_key));

    // Hovering empty area of card still marks card hovered_within.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 80.0, y: 20.0 },
        &mut interaction,
    );
    assert!(!interaction.is_hovered(btn_key));
    assert!(interaction.is_hovered_within(card_key));

    // Moving onto the opaque modal covering the right half of card shields card.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 150.0, y: 20.0 },
        &mut interaction,
    );
    assert!(interaction.is_hovered_within(modal_key));
    assert!(!interaction.is_hovered_within(card_key));

    // PointerLeave clears hovered_keys.
    frame.dispatch_event(&InputEvent::PointerLeave, &mut interaction);
    assert!(!interaction.is_hovered_within(modal_key));
    assert_eq!(interaction.hovered_keys, Vec::<NodeKey>::new());
}

#[test]
fn scrollbar_thumb_drag_updates_scroll_offset_outside_bounds() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();

    let scroller = NodeKey::named("scroller");
    let root: Element<Msg> = col()
        .id(scroller)
        .w(200.0)
        .h(100.0)
        .scroll_y()
        .scrollbar_style(ScrollbarStyle {
            width: 8.0,
            margin: 4.0,
            track_inset: 8.0,
            min_thumb: 20.0,
            color: Rgba::WHITE,
        })
        .children((0..10).map(|i| {
            box_()
                .id(NodeKey::from_pair("item", i))
                .w(200.0)
                .h(40.0)
                .on_click(|| Msg::Click("item"))
        }));

    let frame = layout_and_paint(
        root,
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // Grab the scrollbar near the top-right edge (thumb starts at y=8).
    let (m_down, dirty_down) = frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 194.0,
            y: 14.0,
            button: 272,
        },
        &mut interaction,
    );
    assert!(dirty_down);
    assert_eq!(m_down, Vec::<Msg>::new());
    assert!(interaction.is_scrollbar_dragging(scroller));

    // Drag down and outside horizontally; scroll_offset advances toward max (300).
    let (m_move, dirty_move) = frame.dispatch_event(
        &InputEvent::PointerMove { x: 260.0, y: 92.0 },
        &mut interaction,
    );
    assert!(dirty_move);
    assert_eq!(m_move, Vec::<Msg>::new());
    assert!(
        interaction.scroll_offset(scroller) > 250.0,
        "expected drag near bottom of track to scroll near max, got {}",
        interaction.scroll_offset(scroller)
    );

    // Releasing stops scrollbar drag without clicking underlying items.
    let (m_up, dirty_up) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 194.0,
            y: 92.0,
            button: 272,
        },
        &mut interaction,
    );
    assert!(dirty_up);
    assert_eq!(m_up, Vec::<Msg>::new());
    assert!(!interaction.is_scrollbar_dragging(scroller));
}

#[test]
fn keydown_syncs_caps_lock_to_interaction_state() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();

    let frame = layout_and_paint(
        box_::<()>().w(100.0).h(40.0),
        (Some(100.0), Some(40.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    assert!(!interaction.caps_lock());
    let (_, dirty) = frame.dispatch_event(
        &InputEvent::KeyDown {
            key: Key::Char('A'),
            utf8: Some("A".to_string()),
            modifiers: Modifiers {
                caps_lock: true,
                ..Modifiers::default()
            },
        },
        &mut interaction,
    );
    assert!(dirty);
    assert!(interaction.caps_lock());

    let (_, dirty_off) = frame.dispatch_event(
        &InputEvent::KeyDown {
            key: Key::Char('a'),
            utf8: Some("a".to_string()),
            modifiers: Modifiers {
                caps_lock: false,
                ..Modifiers::default()
            },
        },
        &mut interaction,
    );
    assert!(dirty_off);
    assert!(!interaction.caps_lock());
}

#[test]
fn keydown_carries_super_to_the_handler_and_interaction_state() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();
    let frame = layout_and_paint(
        box_::<bool>()
            .w(100.0)
            .h(40.0)
            .on_surface_key(|ev| match ev {
                InputEvent::KeyDown { modifiers, .. } => Some(modifiers.logo),
                _ => None,
            }),
        (Some(100.0), Some(40.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::KeyDown {
            key: Key::Char('l'),
            utf8: Some("l".to_string()),
            modifiers: Modifiers {
                logo: true,
                ..Modifiers::default()
            },
        },
        &mut interaction,
    );
    assert_eq!(msgs, vec![true]);
    assert!(interaction.modifiers.logo);
}

#[test]
fn input_opaque_descendant_inside_scroll_area_still_scrolls() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();

    let scroller = NodeKey::named("scroller");
    let card = NodeKey::named("opaque-card");
    let root: Element<()> = col()
        .id(scroller)
        .w(200.0)
        .h(100.0)
        .scroll_y()
        .children((0..5).map(|i| {
            box_()
                .id(if i == 0 {
                    card
                } else {
                    NodeKey::from_pair("card", i)
                })
                .w(200.0)
                .h(60.0)
                .input_opaque()
        }));

    let frame = layout_and_paint(
        root,
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // Hovering an input_opaque child inside the scroll area still marks scroll_hovered.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 50.0, y: 30.0 },
        &mut interaction,
    );
    assert!(interaction.is_scroll_hovered(scroller));

    // Wheel scrolling over the input_opaque child scrolls the enclosing container.
    let (_, dirty) = frame.dispatch_event(
        &InputEvent::Scroll {
            x: 50.0,
            y: 30.0,
            delta_y: 40.0,
        },
        &mut interaction,
    );
    assert!(dirty);
    assert_approx(interaction.scroll_offset(scroller), 40.0, "scroll offset");
}

#[test]
fn new_pixels_under_the_same_image_id_damage_only_where_it_is_drawn() {
    let mut text_engine = TextEngine::new();
    let interaction = InteractionState::default();
    let (mut store, id) = image_store_with(8, 8);
    let view = || {
        triton_engine::ui::col()
            .size(200.0, 200.0)
            .bg(Rgba::from_rgba(0.1, 0.1, 0.1, 1.0))
            .child(image::<()>(id, ImageStyle::default()).size(20.0, 20.0))
    };
    let mut before = DrawList::default();
    let _ = layout_and_paint(
        view(),
        (Some(200.0), Some(200.0)),
        1.0,
        &interaction,
        &mut text_engine,
        &store,
        &mut before,
    );
    let mut same = DrawList::default();
    let _ = layout_and_paint(
        view(),
        (Some(200.0), Some(200.0)),
        1.0,
        &interaction,
        &mut text_engine,
        &store,
        &mut same,
    );
    assert_eq!(same.diff_bounds(&before), None, "nothing changed");

    let pixels = ImageData::from_rgba(8, 8, vec![0; 8 * 8 * 4]).expect("valid image data");
    assert!(store.update(id, pixels));
    let mut after = DrawList::default();
    let _ = layout_and_paint(
        view(),
        (Some(200.0), Some(200.0)),
        1.0,
        &interaction,
        &mut text_engine,
        &store,
        &mut after,
    );
    let damage = after.diff_bounds(&before).expect("the image is damaged");
    assert!(
        damage.w <= 30 && damage.h <= 30,
        "only the image's 20 px square (and its fringe): {damage:?}"
    );
}

#[test]
fn diff_bounds_sees_a_rounded_clip_change() {
    let fade = |radius: f32| EdgeFade {
        rect: [0.0, 0.0, 100.0, 100.0],
        widths: [0.0; 4],
        round: RoundClip {
            rect: [0.0, 0.0, 100.0, 100.0],
            radii: [radius; 4],
        },
    };
    let mut a = DrawList::default();
    a.push_quad_faded(None, Some(fade(8.0)), quad_at(10.0, 10.0, 20.0, 20.0));
    let mut b = DrawList::default();
    b.push_quad_faded(None, Some(fade(16.0)), quad_at(10.0, 10.0, 20.0, 20.0));
    assert!(
        b.diff_bounds(&a).is_some(),
        "only the clip's corners changed"
    );
    assert_eq!(a.diff_bounds(&a.clone()), None);
}

#[test]
fn a_cleared_draw_list_refills_to_the_same_frame() {
    let fill = |dl: &mut DrawList| {
        dl.push_quad(None, quad_at(10.0, 10.0, 20.0, 20.0));
        let sc = Some(ScissorRect {
            x: 0,
            y: 0,
            w: 50,
            h: 50,
        });
        dl.push_quad(sc, quad_at(5.0, 5.0, 5.0, 5.0));
        dl.push_quad(None, quad_at(40.0, 40.0, 5.0, 5.0));
    };
    let mut reference = DrawList::default();
    fill(&mut reference);
    let mut reused = DrawList::default();
    for _ in 0..3 {
        reused.clear();
        assert!(reused.batches.is_empty());
        fill(&mut reused);
        assert_eq!(reused.batches.len(), 3);
        assert_eq!(reused.quad_count(), 3);
        assert_eq!(reused.diff_bounds(&reference), None);
    }
}

#[test]
fn a_clear_box_draws_nothing_but_still_takes_clicks() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();
    let row_key = NodeKey::named("row");
    let build = || -> Element<Msg> {
        col().w(200.0).h(100.0).child(
            box_()
                .id(row_key)
                .w(100.0)
                .h(40.0)
                .bg(Rgba::TRANSPARENT)
                .hover_bg(Rgba::WHITE)
                .on_click(|| Msg::Click("row")),
        )
    };

    let frame = layout_and_paint(
        build(),
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );
    assert_eq!(draw_list.quad_count(), 0, "a clear box emits no quad");

    let (_, dirty) = frame.dispatch_event(
        &InputEvent::PointerMove { x: 50.0, y: 20.0 },
        &mut interaction,
    );
    assert!(dirty);
    assert!(interaction.is_hovered(row_key));
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 50.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 50.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(msgs, vec![Msg::Click("row")]);

    // Hovered, its fill has alpha and draws.
    layout_and_paint(
        build(),
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );
    assert_eq!(draw_list.quad_count(), 1);

    // A clear box with a visible border still draws.
    layout_and_paint(
        box_::<()>()
            .w(100.0)
            .h(40.0)
            .bg(Rgba::TRANSPARENT)
            .border(1.0, Rgba::WHITE),
        (Some(200.0), Some(100.0)),
        1.0,
        &InteractionState::default(),
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );
    assert_eq!(draw_list.quad_count(), 1);
}

#[test]
fn scroll_offset_clamps_when_content_shrinks() {
    let mut text = TextEngine::new();
    let images = ImageStore::new();
    let mut draw_list = DrawList::default();
    let mut interaction = InteractionState::default();
    let list_key = NodeKey::named("shrink-list");
    let row_key = NodeKey::named("row-0");

    // Start scrolled far down and right in a large list.
    interaction.set_scroll_offset(list_key, 400.0);
    interaction.set_scroll_offset_x(list_key, 300.0);

    // Content shrinks to a single 40x40 item inside a 200x100 viewport (max_scroll = 0).
    let tree = col::<()>()
        .id(list_key)
        .w(200.0)
        .h(100.0)
        .scroll_y()
        .scroll_x()
        .child(box_().id(row_key).w(40.0).h(40.0).bg(Rgba::WHITE));

    let frame = layout_and_paint(
        tree,
        (Some(200.0), Some(100.0)),
        1.0,
        &interaction,
        &mut text,
        &images,
        &mut draw_list,
    );
    let node = frame.node_by_key(row_key).expect("row node present");
    assert_approx(node.rect.x, 0.0, "row must be painted at clamped x=0");
    assert_approx(node.rect.y, 0.0, "row must be painted at clamped y=0");
    assert!(frame.commit_scroll(&mut interaction));
    assert_approx(
        interaction.scroll_offset(list_key),
        0.0,
        "persisted vertical scroll clamped to 0",
    );
    assert_approx(
        interaction.scroll_offset_x(list_key),
        0.0,
        "persisted horizontal scroll clamped to 0",
    );
}
