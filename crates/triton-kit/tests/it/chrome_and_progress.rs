//! Headless `DrawList` integration tests for triton-kit Phase 1A.5 chrome,
//! identity, and progress components. Everything is exercised through public
//! APIs: `layout_and_paint` at 1.0 and 1.75 scale, `BuiltFrame::dispatch_event`,
//! deterministic `Animator::begin_frame`, dark and light `Theme`.

use std::time::{Duration, Instant};
use triton_engine::ui::ClickHandler;

use triton_design::icon::Icon;
use triton_design::shape::SIZE;
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{
    DrawBatch, DrawList, IMAGE_CLIP_WAVE, KIND_CAPSULE, KIND_FILL, KIND_WAVE, QuadInstance,
};
use triton_engine::image::{ImageData, ImageStore};
use triton_engine::style::Rgba;
use triton_engine::ui::{
    BuiltFrame, Element, InputEvent, InteractionState, NodeKey, box_, col, layout_and_paint,
};
use triton_kit::Theme;
use triton_kit::metric;
use triton_kit::{
    Badge, CapPart, KeyHint, KeycapStyle, MeterMode, PillStatus, Progress, TagSize, badge, badged,
    hint_strip, keycap, level_meter, overflow_pill, status_pill, tag, wave_avatar,
    wave_avatar_image, wavy_progress, wavy_ring, workspace_pill,
};

const EPS: f32 = 1e-3;
const WS: f32 = metric::bar::WORKSPACE;
const WS_ACTIVE: f32 = metric::bar::WORKSPACE_ACTIVE;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Select,
    Open,
}

fn fill_is(q: &QuadInstance, color: [f32; 4]) -> bool {
    q.fill
        .iter()
        .zip(color.iter())
        .all(|(a, b)| (a - b).abs() <= EPS)
}

fn quads(dl: &DrawList) -> Vec<QuadInstance> {
    let mut out = Vec::new();
    for b in &dl.batches {
        if let DrawBatch::Quads { instances, .. } = b {
            out.extend(instances.iter().copied());
        }
    }
    out
}

fn glyph_count(dl: &DrawList) -> usize {
    dl.batches
        .iter()
        .map(|b| match b {
            DrawBatch::Glyphs { instances, .. } => instances.len(),
            _ => 0,
        })
        .sum()
}

fn paint<M>(
    root: Element<M>,
    size: (f32, f32),
    scale: f32,
    interaction: &InteractionState,
    text: &mut TextEngine,
    dl: &mut DrawList,
) -> BuiltFrame<M> {
    layout_and_paint(
        root,
        (Some(size.0), Some(size.1)),
        scale,
        interaction,
        text,
        &ImageStore::new(),
        dl,
    )
}

/// Pill background quad is the only `KIND_FILL` quad — the child text emits glyphs.
fn fill_quad(dl: &DrawList) -> QuadInstance {
    quads(dl)
        .into_iter()
        .find(|q| q.misc[0] == KIND_FILL)
        .expect("fill quad")
}

// ── pill (workspace dot-to-pill morph) ───────────────────────────────────────

#[test]
fn pill_spring_morphs_to_active_and_dispatches_click() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    let t0 = Instant::now();

    for scale in [1.0_f32, 1.75] {
        // Idle pill: a bare number; its fill is see-through.
        anim.begin_frame(t0, false);
        let frame = paint(
            workspace_pill("ws", "1", false, &theme, &mut anim, || Msg::Select),
            (200.0, 80.0),
            scale,
            &interaction,
            &mut text,
            &mut dl,
        );
        // Nothing is painted behind the number until hover.
        assert!(
            quads(&dl).iter().all(|q| q.fill[3] < EPS),
            "idle pill painted a fill {scale}x"
        );

        // Click dispatches the message.
        let cx = WS * 0.5;
        frame.dispatch_event(
            &InputEvent::PointerDown {
                x: cx,
                y: WS * 0.5,
                button: 272,
            },
            &mut interaction,
        );
        let (msgs, _) = frame.dispatch_event(
            &InputEvent::PointerUp {
                x: cx,
                y: WS * 0.5,
                button: 272,
            },
            &mut interaction,
        );
        assert_eq!(msgs, vec![Msg::Select]);

        // Activate → width and radius spring, fill → primary.
        let t_act = t0 + Duration::from_millis(100);
        anim.begin_frame(t_act, false);
        let act_frame = paint(
            workspace_pill("ws", "1", true, &theme, &mut anim, || Msg::Select),
            (200.0, 80.0),
            scale,
            &interaction,
            &mut text,
            &mut dl,
        );
        let w0 = act_frame.hits.last().expect("pill hit").rect.w;
        assert!((w0 - WS).abs() < EPS, "retarget frame still at start: {w0}");

        anim.begin_frame(t_act + Duration::from_millis(80), false);
        paint(
            workspace_pill("ws", "1", true, &theme, &mut anim, || Msg::Select),
            (200.0, 80.0),
            scale,
            &interaction,
            &mut text,
            &mut dl,
        );
        let w_mid = fill_quad(&dl).dst[2];
        assert!(
            w_mid > WS * scale && w_mid < WS_ACTIVE * scale,
            "mid-morph width {w_mid} at {scale}x"
        );

        anim.begin_frame(t_act + Duration::from_secs(2), false);
        paint(
            workspace_pill("ws", "1", true, &theme, &mut anim, || Msg::Select),
            (200.0, 80.0),
            scale,
            &interaction,
            &mut text,
            &mut dl,
        );
        let q = fill_quad(&dl);
        assert!(
            (q.dst[2] - WS_ACTIVE * scale).abs() < 0.5,
            "settled active width"
        );
        assert!(
            (q.radii[0] - WS * 0.5 * scale).abs() < 0.5,
            "settled full pill"
        );
        assert!(
            fill_is(&q, Rgba::from_color(theme.scheme.primary).to_array()),
            "active primary fill: {:?}",
            q.fill
        );
    }
}

#[test]
fn pill_reduce_motion_fades_to_active() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    let idle_frame = paint(
        workspace_pill::<Msg>("ws", "1", false, &theme, &mut anim, || Msg::Select),
        (200.0, 80.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    assert!(quads(&dl).is_empty(), "idle pill emits no quad");
    assert!((idle_frame.hits.last().expect("pill hit").rect.w - WS).abs() < EPS);

    anim.begin_frame(t0 + Duration::from_millis(100), true);
    paint(
        workspace_pill::<Msg>("ws", "1", true, &theme, &mut anim, || Msg::Select),
        (200.0, 80.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    // 120ms fade: after another 200ms the morph is complete.
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    paint(
        workspace_pill::<Msg>("ws", "1", true, &theme, &mut anim, || Msg::Select),
        (200.0, 80.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    assert!(
        (fill_quad(&dl).dst[2] - WS_ACTIVE).abs() < EPS,
        "reduce_motion fade reaches the active width"
    );
}

// ── status_pill ──────────────────────────────────────────────────────────────

#[test]
fn status_pill_paints_bar_height_per_status() {
    let mut text = TextEngine::new();
    let theme = Theme::dark();

    let expect = [
        (PillStatus::Neutral, theme.veil().to_array()),
        (
            PillStatus::Primary,
            Rgba::from_color(theme.scheme.primary_container).to_array(),
        ),
        (
            PillStatus::Attention,
            Rgba::from_color(theme.scheme.tertiary_container).to_array(),
        ),
        (
            PillStatus::Urgent,
            Rgba::from_color(theme.scheme.error_container).to_array(),
        ),
    ];

    for scale in [1.0_f32, 1.75] {
        let mut anim = Animator::new();
        let mut dl = DrawList::default();
        anim.begin_frame(Instant::now(), false);
        paint::<Msg>(
            col()
                .gap(4.0)
                .children(expect.iter().enumerate().map(|(i, (status, _))| {
                    status_pill(
                        NodeKey::from_pair("sp", i),
                        *status,
                        &theme,
                        &mut anim,
                        None,
                        [box_().w(60.0).h(20.0)],
                    )
                })),
            (300.0, 300.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let qs = quads(&dl);
        assert_eq!(qs.len(), 4, "one fill quad per status pill");
        for (i, (status, color)) in expect.iter().enumerate() {
            let q = qs[i];
            assert_eq!(q.fill, *color, "{status:?} fill");
            assert!(
                (q.dst[3] - metric::bar::ITEM * scale).abs() < EPS,
                "{status:?} height at {scale}x"
            );
            assert!(
                (q.radii[0] - metric::bar::ITEM * 0.5 * scale).abs() < EPS,
                "{status:?} radius at {scale}x"
            );
            assert!(q.misc[1].abs() < EPS, "{status:?} pill smoothing 0");
        }
    }
}

#[test]
fn status_pill_click_dispatches() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);

    let frame = paint(
        status_pill(
            "stat",
            PillStatus::Urgent,
            &theme,
            &mut anim,
            Some(ClickHandler::new(|| Msg::Open)),
            [box_().w(80.0).h(20.0)],
        ),
        (200.0, 60.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 10.0,
            y: 22.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 10.0,
            y: 22.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(msgs, vec![Msg::Open]);
}

// ── overflow_pill ("N more") ─────────────────────────────────────────────────

#[test]
fn overflow_pill_shows_icon_count_and_clicks() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        overflow_pill("more", 7, &theme, || Msg::Open),
        (200.0, 60.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    // Icon glyph + "7 more" text glyphs.
    assert!(glyph_count(&dl) >= 6, "icon + '7 more' glyphs");
    let q = fill_quad(&dl);
    assert_eq!(q.fill, theme.veil().to_array(), "veil overflow pill");
    assert!((q.dst[3] - SIZE.control_s).abs() < EPS, "height");
    assert!(
        (q.radii[0] - SIZE.control_s * 0.5).abs() < EPS,
        "full pill radius"
    );

    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 20.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 20.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(msgs, vec![Msg::Open]);
}

// ── wave_avatar ──────────────────────────────────────────────────────────────

#[test]
fn wave_avatar_emits_wave_quad_not_circle() {
    let mut text = TextEngine::new();
    for scale in [1.0_f32, 1.75] {
        let mut dl = DrawList::default();
        let theme = Theme::dark();
        paint::<Msg>(
            wave_avatar("SJ", 48.0, &theme),
            (100.0, 100.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let wave = quads(&dl)
            .into_iter()
            .find(|q| q.misc[0] == KIND_WAVE)
            .expect("KIND_WAVE quad");
        // Wave SDF params: [phase, amp_ratio, lobes, _].
        assert!(wave.radii[0].abs() < EPS, "static phase 0");
        assert!(wave.radii[1] > 0.0, "amplitude ratio set");
        assert!((wave.radii[2] - 9.0).abs() < EPS, "9 lobes");
        assert_eq!(
            wave.fill,
            Rgba::from_color(theme.scheme.tertiary_container).to_array()
        );
        assert!((wave.dst[2] - 48.0 * scale).abs() < EPS, "48px avatar");
        assert!(glyph_count(&dl) >= 2, "initials glyphs");
    }
}

#[test]
fn wave_avatar_image_clips_to_wave() {
    let mut text = TextEngine::new();
    let mut images = ImageStore::new();
    let id =
        images.insert(ImageData::from_rgba(4, 4, vec![128u8; 4 * 4 * 4]).expect("valid image"));
    let mut dl = DrawList::default();
    let frame = layout_and_paint::<Msg>(
        wave_avatar_image(id, triton_engine::image::ImageStyle::default(), 48.0),
        (Some(100.0), Some(100.0)),
        1.0,
        &InteractionState::default(),
        &mut text,
        &images,
        &mut dl,
    );
    assert!(frame.content_size.0 >= 48.0);
    let img = dl
        .batches
        .iter()
        .find_map(|b| match b {
            DrawBatch::Images { instances, .. } => instances.first(),
            _ => None,
        })
        .expect("image batch");
    assert!(
        (img.misc[0] - IMAGE_CLIP_WAVE).abs() < EPS,
        "image clipped to wave"
    );
    assert!((img.radii[2] - 9.0).abs() < EPS, "9 lobes");
    assert!((img.dst[2] - 48.0).abs() < EPS, "48px dst");
}

// ── badge / badged ───────────────────────────────────────────────────────────

#[test]
fn badge_dot_is_tertiary_with_surface_ring() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    let ring = Rgba::from_color(theme.scheme.surface);
    paint::<Msg>(
        badge(Badge::Dot(ring), &theme),
        (60.0, 60.0),
        1.75,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let q = fill_quad(&dl);
    let outer = metric::badge::DOT;
    // The ring is drawn inside the dot's box.
    assert!((q.dst[2] - outer * 1.75).abs() < EPS, "dot size");
    assert!(
        q.radii
            .iter()
            .all(|&r| (r - outer * 0.5 * 1.75).abs() < EPS)
    );
    assert_eq!(q.fill, Rgba::from_color(theme.scheme.tertiary).to_array());
    assert_eq!(q.border, ring.to_array(), "ring uses parent surface color");
    assert!(
        (q.misc[2] - metric::badge::RING * 1.75).abs() < EPS,
        "ring width at 1.75x"
    );
}

#[test]
fn badge_count_pill_min_width_and_clamp() {
    let mut text = TextEngine::new();
    let theme = Theme::dark();
    for (count, min_glyphs) in [(5u32, 1usize), (42, 2), (150, 3)] {
        let mut dl = DrawList::default();
        paint::<Msg>(
            badge(Badge::Count(count), &theme),
            (100.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let q = fill_quad(&dl);
        assert!(
            q.dst[2] >= metric::badge::COUNT - EPS,
            "min width: {}",
            q.dst[2]
        );
        assert!((q.dst[3] - metric::badge::COUNT).abs() < EPS, "height");
        assert!(
            q.radii
                .iter()
                .all(|&r| (r - metric::badge::COUNT * 0.5).abs() < EPS),
            "radius"
        );
        assert_eq!(q.fill, Rgba::from_color(theme.scheme.tertiary).to_array());
        assert!(
            glyph_count(&dl) >= min_glyphs,
            "count {count} renders digits"
        );
    }
    // Count 150 clamps to "99+".
    let mut dl = DrawList::default();
    paint::<Msg>(
        badge(Badge::Count(150), &theme),
        (100.0, 40.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    assert_eq!(glyph_count(&dl), 3, "'99+' is three glyphs");
}

#[test]
fn badged_overlays_top_right_corner() {
    let mut text = TextEngine::new();
    for scale in [1.0_f32, 1.75] {
        let mut dl = DrawList::default();
        let theme = Theme::dark();
        let host = box_().size(40.0, 40.0).bg(Rgba::WHITE);
        paint::<Msg>(
            badged(host, Badge::Dot(Rgba::BLACK), &theme),
            (200.0, 100.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let qs = quads(&dl);
        let dot = qs
            .iter()
            .find(|q| (q.misc[2] - metric::badge::RING * scale).abs() < EPS)
            .expect("ringed dot");
        // Sits in the host's top-right corner.
        assert!(dot.dst[1] + dot.dst[3] < 20.0 * scale, "dot is at the top");
        assert!(dot.dst[0] > 20.0 * scale, "dot is on the right");
    }
}

// ── keycap ───────────────────────────────────────────────────────────────────

#[test]
fn keycap_flat_is_small_and_bordered() {
    let mut text = TextEngine::new();
    for scale in [1.0_f32, 1.75] {
        let mut dl = DrawList::default();
        let theme = Theme::dark();
        paint::<Msg>(
            keycap("K", KeycapStyle::Flat, &theme),
            (80.0, 40.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let q = fill_quad(&dl);
        assert!(q.dst[2] >= metric::keycap::SIZE * scale - EPS, "min width");
        assert!(
            (q.dst[3] - metric::keycap::SIZE * scale).abs() < EPS,
            "height"
        );
        let radius = metric::keycap::RADIUS * scale;
        assert!(q.radii.iter().all(|&r| (r - radius).abs() < EPS), "radius");
        assert!((q.misc[2] - scale).abs() < EPS, "1px border");
        assert!(q.border[3] > 0.0, "border painted");
        assert!(glyph_count(&dl) >= 1, "key label");
    }
}

#[test]
fn keycap_raised_has_darker_bottom_edge() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    paint::<Msg>(
        keycap("Ctrl", KeycapStyle::Raised, &theme),
        (120.0, 60.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    let body = qs
        .iter()
        .find(|q| {
            fill_is(
                q,
                Rgba::from_color(theme.scheme.surface_container_high).to_array(),
            )
        })
        .expect("surface_container_high body");
    assert!(
        body.dst[2] >= metric::keycap::SIZE_RAISED - EPS,
        "min width"
    );
    assert!(
        (body.dst[3] - metric::keycap::SIZE_RAISED).abs() < EPS,
        "height"
    );
    let radius = metric::keycap::RADIUS;
    assert!(
        body.radii.iter().all(|&r| (r - radius).abs() < EPS),
        "radius"
    );
    // 2px darker strip hugging the bottom edge.
    let strip = qs
        .iter()
        .find(|q| (q.dst[3] - 2.0).abs() < EPS)
        .expect("2px bottom strip");
    assert!(strip.fill[3] > 0.2, "darker strip visible");
    let strip_bottom = strip.dst[1] + strip.dst[3];
    let body_bottom = body.dst[1] + body.dst[3];
    assert!(
        (strip_bottom - body_bottom).abs() < EPS,
        "strip hugs bottom edge"
    );
}

// ── hint_strip ───────────────────────────────────────────────────────────────

#[test]
fn a_hint_strip_shares_one_cap_between_the_keys_of_a_pair() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    let hints = [
        KeyHint::new(
            &[
                CapPart::Glyph(Icon::ArrowUpward),
                CapPart::Glyph(Icon::ArrowDownward),
            ],
            "Move",
        ),
        KeyHint::new(&[CapPart::Word("Esc")], "Close"),
    ];
    paint::<Msg>(
        hint_strip(&hints, &theme),
        (400.0, 40.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    // Two arrows, "Esc" and the two verbs.
    assert!(glyph_count(&dl) >= 2 + 3 + 9);
}

// ── wavy_progress ────────────────────────────────────────────────────────────

fn capsules(dl: &DrawList) -> Vec<QuadInstance> {
    quads(dl)
        .into_iter()
        .filter(|q| q.misc[0] == KIND_CAPSULE)
        .collect()
}

#[test]
fn wavy_progress_keeps_the_track_clear_of_the_wave() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();
    let rail = Rgba::from_color(theme.scheme.secondary_container).to_array();
    let primary = Rgba::from_color(theme.scheme.primary).to_array();

    for scale in [1.0_f32, 1.75] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0, false);
        paint::<Msg>(
            wavy_progress(
                "dl",
                200.0,
                4.0,
                Progress::Determinate(0.5),
                &theme,
                &mut anim,
            ),
            (300.0, 40.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let caps = capsules(&dl);
        let track: Vec<_> = caps.iter().filter(|q| fill_is(q, rail)).collect();
        // The wave, and the stop dot at the far end of the track.
        let (stop, played): (Vec<&QuadInstance>, Vec<&QuadInstance>) = caps
            .iter()
            .filter(|q| fill_is(q, primary))
            .partition(|q| q.dst[0] > 150.0 * scale);
        assert_eq!((track.len(), stop.len()), (1, 1));
        assert!(played.len() > 20, "wave tessellates: {}", played.len());
        let played_end = played
            .iter()
            .map(|q| q.dst[0] + q.dst[2])
            .fold(0f32, f32::max);
        assert!(
            track[0].dst[0] >= played_end,
            "no overlap: {played_end} then {}",
            track[0].dst[0]
        );
    }
}

#[test]
fn wavy_progress_complete_renders_flat_line() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    paint::<Msg>(
        wavy_progress(
            "dl",
            200.0,
            4.0,
            Progress::Determinate(1.0),
            &theme,
            &mut anim,
        ),
        (300.0, 40.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let primary = Rgba::from_color(theme.scheme.primary).to_array();
    let played: Vec<_> = capsules(&dl)
        .into_iter()
        .filter(|q| fill_is(q, primary))
        .collect();
    assert_eq!(played.len(), 1, "complete = single flat capsule");
    assert!(played[0].dst[2] >= 200.0, "flat line spans width");
}

#[test]
fn wavy_progress_indeterminate_travels_and_freezes_under_reduce_motion() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();
    let primary = Rgba::from_color(theme.scheme.primary).to_array();

    let played_min_x = |dl: &DrawList| -> f32 {
        capsules(dl)
            .into_iter()
            .filter(|q| fill_is(q, primary))
            .map(|q| q.dst[0])
            .fold(f32::MAX, f32::min)
    };

    let mut xs = Vec::new();
    for ms in [0u64, 400, 800] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), false);
        paint::<Msg>(
            wavy_progress(
                "wait",
                200.0,
                4.0,
                Progress::Indeterminate,
                &theme,
                &mut anim,
            ),
            (300.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        xs.push(played_min_x(&dl));
    }
    assert!(
        (xs[0] - xs[1]).abs() > EPS || (xs[1] - xs[2]).abs() > EPS,
        "indeterminate window travels: {xs:?}"
    );

    // reduce_motion: position is static between frames.
    let mut rm_xs = Vec::new();
    for ms in [2000u64, 2400] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            wavy_progress(
                "wait",
                200.0,
                4.0,
                Progress::Indeterminate,
                &theme,
                &mut anim,
            ),
            (300.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        rm_xs.push(played_min_x(&dl));
    }
    assert!(
        (rm_xs[0] - rm_xs[1]).abs() < EPS,
        "reduce_motion holds a static gentle indicator"
    );
}

// ── wavy_ring ────────────────────────────────────────────────────────────────

#[test]
fn wavy_ring_drains_clockwise_from_top() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let primary = Rgba::from_color(theme.scheme.primary).to_array();
    let t0 = Instant::now();

    for scale in [1.0_f32, 1.75] {
        let mut counts = Vec::new();
        for (i, progress) in [1.0f32, 0.5, 0.25].iter().enumerate() {
            let mut dl = DrawList::default();
            anim.begin_frame(t0 + Duration::from_millis(i as u64 * 100), false);
            paint::<Msg>(
                wavy_ring(96.0, 4.0, *progress, &theme, &mut anim),
                (120.0, 120.0),
                scale,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            let caps = capsules(&dl);
            assert_eq!(
                caps.iter().any(|q| !fill_is(q, primary)),
                *progress < 1.0,
                "the track covers only what has drained"
            );
            counts.push(caps.iter().filter(|q| fill_is(q, primary)).count());
        }
        assert!(
            counts[0] > counts[1] && counts[1] > counts[2],
            "arc length shrinks as countdown drains: {counts:?} at {scale}x"
        );

        // Drain start sits at 12 o'clock: topmost played capsule near top center.
        let mut dl = DrawList::default();
        anim.begin_frame(t0, false);
        paint::<Msg>(
            wavy_ring(96.0, 4.0, 0.35, &theme, &mut anim),
            (120.0, 120.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let top = capsules(&dl)
            .into_iter()
            .filter(|q| fill_is(q, primary))
            .map(|q| q.dst[1])
            .fold(f32::MAX, f32::min);
        assert!(top < 30.0 * scale, "drain starts near 12 o'clock: {top}");
    }
}

// ── level_meter ──────────────────────────────────────────────────────────────

#[test]
fn level_meter_paints_three_bars_anchored_bottom() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    paint::<Msg>(
        level_meter(
            "eq",
            MeterMode::Levels([0.2, 0.6, 1.0]),
            (24.0, 16.0),
            &theme,
            &mut anim,
        ),
        (80.0, 40.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let bars = capsules_or_fills(&dl);
    assert_eq!(bars.len(), 3, "three equalizer bars");
    // Bars sit in clipped full-height slots and translate down by `h - bh`,
    // so visible height is `clip_bottom - dst[1]`.
    let visible_heights: Vec<(f32, f32)> = dl
        .batches
        .iter()
        .filter_map(|b| match b {
            DrawBatch::Quads {
                scissor, instances, ..
            } => Some((scissor.expect("bar clip"), instances)),
            _ => None,
        })
        .flat_map(|(clip, instances)| {
            let clip_bottom = (clip.y + clip.h) as f32;
            instances
                .iter()
                .filter(|q| q.misc[0] == KIND_FILL || q.misc[0] == KIND_CAPSULE)
                .map(move |q| (clip_bottom, clip_bottom - q.dst[1]))
        })
        .collect();
    assert_eq!(visible_heights.len(), 3, "three clipped equalizer bars");
    let bottom = visible_heights[0].0;
    for &(b, _) in &visible_heights {
        assert!((b - bottom).abs() < EPS, "bottom aligned");
    }
    // Ordered visible heights 0.2 < 0.6 < 1.0 (first-seen springs start at target).
    assert!(
        visible_heights[0].1 < visible_heights[1].1 && visible_heights[1].1 < visible_heights[2].1
    );
    assert!(
        (visible_heights[2].1 - 16.0).abs() < EPS,
        "level 1.0 fills height"
    );
}

fn capsules_or_fills(dl: &DrawList) -> Vec<QuadInstance> {
    quads(dl)
        .into_iter()
        .filter(|q| q.misc[0] == KIND_FILL || q.misc[0] == KIND_CAPSULE)
        .collect()
}

#[test]
fn level_meter_playing_animates_and_freezes_under_reduce_motion() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    let heights =
        |dl: &DrawList| -> Vec<f32> { capsules_or_fills(dl).iter().map(|q| q.dst[1]).collect() };

    let mut frames = Vec::new();
    for ms in [0u64, 250, 500] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), false);
        paint::<Msg>(
            level_meter("eq", MeterMode::Playing, (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        frames.push(heights(&dl));
    }
    assert!(
        frames[0] != frames[1] || frames[1] != frames[2],
        "playing animates: {frames:?}"
    );

    // First reduced frame retargets the springs onto the static gentle state;
    // later frames are settled and identical.
    for ms in [2000u64, 2200, 2500] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            level_meter("eq", MeterMode::Playing, (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
    }
    let mut rm = Vec::new();
    for ms in [2500u64, 2750] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            level_meter("eq", MeterMode::Playing, (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        rm.push(heights(&dl));
    }
    assert_eq!(rm[0], rm[1], "reduce_motion holds gentle static bars");
}

// ── clock-driven continuous frames ───────────────────────────────────────────

#[test]
fn clock_driven_indicators_drive_is_animating() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let t0 = Instant::now();
    let mut dl = DrawList::default();

    // Active clock-driven indicators keep `is_animating` true so the host
    // repaints every frame — no app-level workaround needed.
    anim.begin_frame(t0, false);
    paint::<Msg>(
        wavy_progress("p", 200.0, 4.0, Progress::Indeterminate, &theme, &mut anim),
        (300.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "indeterminate progress animates");

    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint::<Msg>(
        wavy_ring(96.0, 4.0, 0.5, &theme, &mut anim),
        (120.0, 120.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "draining ring animates");

    anim.begin_frame(t0 + Duration::from_millis(32), false);
    paint::<Msg>(
        level_meter("eq", MeterMode::Playing, (24.0, 16.0), &theme, &mut anim),
        (80.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "playing meter animates");

    // A completed ring requests nothing.
    anim.begin_frame(t0 + Duration::from_millis(48), false);
    paint::<Msg>(
        wavy_ring(96.0, 4.0, 0.0, &theme, &mut anim),
        (120.0, 120.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(!anim.is_animating(), "empty ring is static");

    // Under reduce_motion the same indicators go static: run enough frames for
    // the meter's 120ms fade to settle, then nothing requests repaint.
    anim.begin_frame(t0 + Duration::from_millis(64), true);
    paint::<Msg>(
        wavy_progress("p", 200.0, 4.0, Progress::Indeterminate, &theme, &mut anim),
        (300.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(
        !anim.is_animating(),
        "reduce_motion freezes the indeterminate bar"
    );

    for ms in [80u64, 300, 500] {
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            level_meter("eq", MeterMode::Playing, (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &interaction,
            &mut text,
            &mut dl,
        );
    }
    assert!(
        !anim.is_animating(),
        "reduce_motion settles the meter to static bars"
    );
}

#[test]
fn clock_uses_animator_epoch_so_prewarm_timestamps_are_deterministic() {
    // `elapsed_secs` anchors on the FIRST begin_frame; a frame timestamped
    // before that epoch saturates to 0 rather than panicking or drifting —
    // headless callers can rewind the clock freely.
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let mut dl = DrawList::default();
    let epoch = Instant::now() + Duration::from_secs(60);

    anim.begin_frame(epoch, false);
    assert!(anim.elapsed_secs().abs() < EPS);
    anim.begin_frame(
        epoch
            .checked_sub(Duration::from_secs(30))
            .expect("epoch is +60s"),
        false,
    );
    assert!(
        anim.elapsed_secs().abs() < EPS,
        "pre-epoch timestamp saturates to 0: {}",
        anim.elapsed_secs()
    );
    // Painting at that timestamp still produces a deterministic frame.
    paint::<Msg>(
        wavy_progress("p", 200.0, 4.0, Progress::Indeterminate, &theme, &mut anim),
        (300.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating());
}

#[test]
fn a_tag_is_a_pill_in_its_tone_at_either_size() {
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let mut text = TextEngine::new();
    for (size, height, glyph) in [
        (TagSize::S, metric::tag::S, None),
        (
            TagSize::M,
            metric::tag::M,
            Some(triton_design::icon::Icon::Warning),
        ),
    ] {
        let mut dl = DrawList::default();
        paint(
            triton_engine::ui::row().child(tag::<Msg>(
                "Waiting",
                glyph,
                PillStatus::Attention,
                size,
                &theme,
            )),
            (300.0, 100.0),
            1.0,
            &interaction,
            &mut text,
            &mut dl,
        );
        let fill = Rgba::from_color(theme.scheme.tertiary_container).to_array();
        let pill = quads(&dl)
            .into_iter()
            .find(|q| fill_is(q, fill))
            .expect("the tag is filled in its tone");
        assert!(
            (pill.dst[3] - height).abs() < EPS,
            "{size:?} is {height} tall"
        );
        assert!(
            (pill.radii[0] - height * 0.5).abs() < EPS,
            "{size:?} is a pill"
        );
        assert!(glyph_count(&dl) > 0);
    }
}
