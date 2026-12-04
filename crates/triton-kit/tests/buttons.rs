//! Headless `DrawList` integration tests for triton-kit Phase 1A.2 button
//! family: `button`, `icon_button`, `chip`, `toggle_tile`, `segmented`, and
//! `power_menu`. Everything is exercised through public APIs:
//! `layout_and_paint` at 1.0 and 1.75 scale, `BuiltFrame::dispatch_event`,
//! deterministic `Animator::begin_frame`, dark and light `Theme`.

use std::time::{Duration, Instant};
use triton_engine::ui::ClickHandler;

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric;
use triton_design::motion::PRESS_SCALE;
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{
    DrawBatch, DrawList, EdgeFade, KIND_FILL, KIND_SHADOW, QuadInstance, ScissorRect,
};
use triton_engine::image::ImageStore;
use triton_engine::style::Rgba;
use triton_engine::ui::{
    BuiltFrame, Element, ElementContent, InputEvent, InteractionState, NodeKey, layout_and_paint,
};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, IconButton, PowerCellTone, PowerItem,
    SegmentedItem, SegmentedStyle, ToggleTile, button, button_width, chip, icon_button, power_menu,
    segmented, toggle_tile,
};

const EPS: f32 = 1e-3;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Click(&'static str),
    Index(usize),
}

fn assert_rgba(actual: [f32; 4], expected: [f32; 4], label: &str) {
    for (i, (&a, &e)) in actual.iter().zip(expected.iter()).enumerate() {
        assert!(
            (a - e).abs() <= EPS,
            "{label}[{i}]: expected {e}, got {a} (full={actual:?})"
        );
    }
}

fn quads(dl: &DrawList) -> Vec<(Option<ScissorRect>, Option<EdgeFade>, QuadInstance)> {
    let mut out = Vec::new();
    for b in &dl.batches {
        if let DrawBatch::Quads {
            scissor,
            edge_fade,
            instances,
        } = b
        {
            out.extend(instances.iter().map(|&q| (*scissor, *edge_fade, q)));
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

fn hit_rect<M>(frame: &BuiltFrame<M>, key: &str) -> triton_engine::style::Rect {
    frame
        .hits
        .iter()
        .find(|h| h.key == Some(NodeKey::named(key)))
        .unwrap_or_else(|| panic!("no hit entry for {key}"))
        .rect
}

fn click<M>(frame: &BuiltFrame<M>, interaction: &mut InteractionState, x: f32, y: f32) -> Vec<M> {
    frame.dispatch_event(&InputEvent::PointerDown { x, y, button: 272 }, interaction);
    frame
        .dispatch_event(&InputEvent::PointerUp { x, y, button: 272 }, interaction)
        .0
}

fn text_font(el: &Element<Msg>) -> &triton_engine::style::FontSpec {
    match &el.content {
        ElementContent::Text { font, .. } => font,
        other => panic!("expected text content, got {other:?}"),
    }
}

// ── button: tones, sizes, click, disabled ────────────────────────────────────

fn plain_button(tone: ButtonTone, size: ButtonSize, theme: &Theme) -> Element<Msg> {
    button(
        theme,
        &InteractionState::default(),
        &mut Animator::new(),
        Button {
            key: "b".into(),
            label: "Go".into(),
            tone,
            size,
            on_click: Some(ClickHandler::new(|| Msg::Click("b"))),
            ..Default::default()
        },
    )
}

#[test]
fn button_sizes_match_control_tokens() {
    let mut text = TextEngine::new();
    let theme = Theme::dark();
    for (size, h) in [
        (ButtonSize::S, SIZE.control_s),
        (ButtonSize::M, SIZE.control_m),
        (ButtonSize::L, SIZE.control_l),
        (ButtonSize::Xl, SIZE.control_xl),
    ] {
        for scale in [1.0_f32, 1.75] {
            let mut dl = DrawList::default();
            let frame = paint(
                plain_button(ButtonTone::Filled, size, &theme),
                (200.0, 100.0),
                scale,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            let q = quads(&dl)[0].2;
            assert!(
                (q.dst[3] - h * scale).abs() < EPS,
                "{size:?} height at {scale}x: {}",
                q.dst[3]
            );
            // Rest radius = pill (h/2), corners are clamped to that.
            assert!(
                (q.radii[0] - h * 0.5 * scale).abs() < 0.5,
                "{size:?} rest radius: {}",
                q.radii[0]
            );
            assert!(frame.hits.iter().any(|e| e.key == Some("b".into())));
        }
    }
}

#[test]
fn button_tones_paint_expected_fills() {
    let mut text = TextEngine::new();
    for theme in [Theme::dark(), Theme::light()] {
        let s = &theme.scheme;
        let cases: [(ButtonTone, Option<Rgba>); 6] = [
            (ButtonTone::Filled, Some(Rgba::from_color(s.primary))),
            (
                ButtonTone::Tonal,
                Some(Rgba::from_color(s.secondary_container)),
            ),
            (ButtonTone::Outlined, None),
            (ButtonTone::Text, None),
            (ButtonTone::Veil, Some(theme.veil())),
            (
                ButtonTone::Destructive,
                Some(Rgba::from_color(s.error_container)),
            ),
        ];
        for (tone, fill) in cases {
            let mut dl = DrawList::default();
            paint(
                plain_button(tone, ButtonSize::M, &theme),
                (200.0, 100.0),
                1.0,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            let q = quads(&dl)[0].2;
            match fill {
                Some(c) => assert_rgba(q.fill, c.to_array(), &format!("{tone:?} fill")),
                None => assert!(
                    q.fill[3] < EPS,
                    "{tone:?} should have transparent fill, got {:?}",
                    q.fill
                ),
            }
            if tone == ButtonTone::Outlined {
                assert!((q.misc[2] - 1.0).abs() < EPS, "outlined 1px border");
                assert_rgba(
                    q.border,
                    Rgba::from_color(s.outline).to_array(),
                    "outlined border",
                );
            }
            if tone == ButtonTone::Destructive {
                let glyphs_ok = dl.batches.iter().any(|b| match b {
                    DrawBatch::Glyphs { instances, .. } => instances.iter().all(|g| {
                        g.color
                            .iter()
                            .zip(Rgba::from_color(s.on_error_container).to_array())
                            .all(|(a, e)| (a - e).abs() <= EPS)
                    }),
                    _ => false,
                });
                assert!(glyphs_ok, "destructive label uses on_error_container");
            }
        }
    }
}

#[test]
fn button_click_dispatches_and_disabled_suppresses() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        plain_button(ButtonTone::Filled, ButtonSize::M, &theme),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let r = hit_rect(&frame, "b");
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    assert_eq!(
        click(&frame, &mut interaction, cx, cy),
        vec![Msg::Click("b")]
    );

    // Disabled: no handler → no press, no click; container on_surface@.12,
    // content on_surface@.38.
    let mut dl = DrawList::default();
    let frame = paint(
        button(
            &theme,
            &interaction,
            &mut Animator::new(),
            Button {
                key: "dis".into(),
                label: "Nope".into(),
                disabled: true,
                on_click: Some(ClickHandler::new(|| Msg::Click("dis"))),
                ..Default::default()
            },
        ),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    // A disabled button is inert: it paints but owns no interactive hit entry.
    assert!(
        !frame.hits.iter().any(|h| h.key == Some("dis".into())),
        "disabled button should not be hit-testable"
    );
    let q0 = quads(&dl)[0].2;
    assert!(
        click(&frame, &mut interaction, q0.dst[0] + 2.0, q0.dst[1] + 2.0).is_empty(),
        "disabled button must not emit"
    );
    let q = quads(&dl)[0].2;
    assert_rgba(
        q.fill,
        Rgba::from_color(theme.scheme.on_surface)
            .with_alpha(STATE_LAYER.disabled_container)
            .to_array(),
        "disabled container",
    );
    let glyph_alpha = dl
        .batches
        .iter()
        .find_map(|b| match b {
            DrawBatch::Glyphs { instances, .. } => instances.first().map(|g| g.color[3]),
            _ => None,
        })
        .expect("label glyphs");
    assert!(
        (glyph_alpha - STATE_LAYER.disabled_content).abs() < EPS,
        "disabled content alpha: {glyph_alpha}"
    );
}

/// Rest radius of a default (M) button: a full pill.
const REST_R: f32 = SIZE.control_m * 0.5;
/// Corner radius of a toggled M icon button.
const TOGGLED_R: f32 = 10.0;

// ── button: press scale ──────────────────────────────────────────────────────

#[test]
fn a_pressed_button_shrinks_at_once_and_lets_go() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();

    let mut frame = |interaction: &InteractionState, dl: &mut DrawList| {
        anim.begin_frame(Instant::now(), false);
        let el = button(
            &theme,
            interaction,
            &mut anim,
            Button {
                key: "press".into(),
                label: "Hold".into(),
                on_click: Some(ClickHandler::new(|| Msg::Click("press"))),
                ..Default::default()
            },
        );
        paint(el, (200.0, 100.0), 1.0, interaction, &mut text, dl)
    };

    let first = frame(&interaction, &mut dl);
    let rest = quads(&dl)[0].2.dst;
    let r = hit_rect(&first, "press");
    first.dispatch_event(
        &InputEvent::PointerDown {
            x: r.x + r.w * 0.5,
            y: r.y + r.h * 0.5,
            button: 272,
        },
        &mut interaction,
    );
    frame(&interaction, &mut dl);
    let held = quads(&dl)[0].2.dst;
    assert!(
        (held[2] - rest[2] * PRESS_SCALE).abs() < 0.1,
        "{held:?} from {rest:?}"
    );

    frame(&InteractionState::default(), &mut dl);
    assert_eq!(quads(&dl)[0].2.dst, rest);
}

#[test]
fn button_hover_and_press_apply_state_layers() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();
    let bg = Rgba::from_color(theme.scheme.primary);
    let fg = Rgba::from_color(theme.scheme.on_primary);

    let build = |interaction: &InteractionState, anim: &mut Animator| {
        button(
            &theme,
            interaction,
            anim,
            Button {
                key: "hp".into(),
                label: "Hi".into(),
                on_click: Some(ClickHandler::new(|| Msg::Click("hp"))),
                ..Default::default()
            },
        )
    };

    anim.begin_frame(t0, false);
    let frame = paint(
        build(&interaction, &mut anim),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let r = hit_rect(&frame, "hp");
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);

    // Hover → fg at 8% over the primary fill.
    frame.dispatch_event(&InputEvent::PointerMove { x: cx, y: cy }, &mut interaction);
    paint(
        build(&interaction, &mut anim),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert_rgba(
        quads(&dl)[0].2.fill,
        tint(bg, fg, STATE_LAYER.hover),
        "hover state layer",
    );

    // Press → fg at 10%.
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: cx,
            y: cy,
            button: 272,
        },
        &mut interaction,
    );
    paint(
        build(&interaction, &mut anim),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert_rgba(
        quads(&dl)[0].2.fill,
        tint(bg, fg, STATE_LAYER.press),
        "press state layer",
    );
}

/// `ink` laid over an opaque `fill` at `opacity`, worked out by hand.
fn tint(fill: Rgba, ink: Rgba, opacity: f32) -> [f32; 4] {
    let m = |f: f32, i: f32| f * (1.0 - opacity) + i * opacity;
    [m(fill.r, ink.r), m(fill.g, ink.g), m(fill.b, ink.b), 1.0]
}

#[test]
fn hovering_a_transparent_icon_button_shows_its_ink_not_a_shadow() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let ink = Rgba::from_color(theme.scheme.on_surface_variant);

    anim.begin_frame(Instant::now(), false);
    let frame = paint(
        icon_btn(false, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let r = hit_rect(&frame, "ib");
    frame.dispatch_event(
        &InputEvent::PointerMove {
            x: r.x + r.w * 0.5,
            y: r.y + r.h * 0.5,
        },
        &mut interaction,
    );
    paint(
        icon_btn(false, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert_rgba(
        quads(&dl)[0].2.fill,
        [ink.r, ink.g, ink.b, STATE_LAYER.hover],
        "hover over a transparent fill",
    );
}

// ── icon_button: circle↔squircle morph, glyph style swap, disabled ──────────

fn icon_btn(toggled: bool, interaction: &InteractionState, anim: &mut Animator) -> Element<Msg> {
    icon_button(
        &Theme::dark(),
        interaction,
        anim,
        IconButton {
            key: "ib".into(),
            icon: Icon::Settings,
            toggled,
            on_click: Some(ClickHandler::new(|| Msg::Click("ib"))),
            ..Default::default()
        },
    )
}

#[test]
fn icon_button_springs_circle_to_squircle_and_swaps_glyph_style() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let theme = Theme::dark();
    let t0 = Instant::now();

    // At rest: full circle, smoothing 0, transparent veil-free standard
    // icon button, glyph in the Outlined family.
    anim.begin_frame(t0, false);
    let el = icon_btn(false, &interaction, &mut anim);
    assert_eq!(
        text_font(&el.children[0]).family,
        IconStyle::Outlined.family(SIZE.icon_m)
    );
    paint(el, (100.0, 100.0), 1.0, &interaction, &mut text, &mut dl);
    let q = quads(&dl)[0].2;
    assert!(
        (q.radii[0] - REST_R).abs() < EPS,
        "rest circle: {}",
        q.radii[0]
    );
    assert!(q.misc[1].abs() < EPS, "rest smoothing 0: {}", q.misc[1]);
    assert!(q.fill[3] < EPS, "standard icon button is transparent");

    // Toggle on → retarget; mid-flight radius between circle and squircle.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(80), false);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let mid = quads(&dl)[0].2;
    assert!(
        mid.radii[0] < REST_R && mid.radii[0] > TOGGLED_R,
        "radius morphing: {}",
        mid.radii[0]
    );
    assert!(
        mid.misc[1] > 0.0 && mid.misc[1] < CORNER_SMOOTHING,
        "smoothing morphing: {}",
        mid.misc[1]
    );

    // Settled: squircle at smoothing 0.6, primary fill, Filled glyph.
    anim.begin_frame(t0 + Duration::from_millis(1200), false);
    let el = icon_btn(true, &interaction, &mut anim);
    assert_eq!(
        text_font(&el.children[0]).family,
        IconStyle::Filled.family(SIZE.icon_m)
    );
    paint(el, (100.0, 100.0), 1.0, &interaction, &mut text, &mut dl);
    let done = quads(&dl)[0].2;
    assert!(
        (done.radii[0] - TOGGLED_R).abs() < 0.3,
        "toggled squircle: {}",
        done.radii[0]
    );
    assert!(
        (done.misc[1] - CORNER_SMOOTHING).abs() < EPS,
        "toggled smoothing 0.6: {}",
        done.misc[1]
    );
    assert_rgba(
        done.fill,
        Rgba::from_color(theme.scheme.primary).to_array(),
        "toggled primary fill",
    );
}

#[test]
fn icon_button_toggle_morph_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    paint(
        icon_btn(false, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let q = quads(&dl)[0].2;
    assert!(
        (q.radii[0] - TOGGLED_R).abs() < EPS,
        "reduce_motion lands toggled: {}",
        q.radii[0]
    );
    assert!((q.misc[1] - CORNER_SMOOTHING).abs() < EPS);
}

#[test]
fn icon_button_disabled_suppresses_click() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        icon_button(
            &theme,
            &interaction,
            &mut Animator::new(),
            IconButton {
                key: "ibd".into(),
                icon: Icon::Lock,
                disabled: true,
                on_click: Some(ClickHandler::new(|| Msg::Click("ibd"))),
                ..Default::default()
            },
        ),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(!frame.hits.iter().any(|h| h.key == Some("ibd".into())));

    // Default tone is Text → transparent container, on_surface@.38 glyph only.
    let glyph_alpha = dl
        .batches
        .iter()
        .find_map(|b| match b {
            DrawBatch::Glyphs { instances, .. } => instances.first().map(|g| g.color[3]),
            _ => None,
        })
        .expect("icon glyph");
    assert!((glyph_alpha - STATE_LAYER.disabled_content).abs() < EPS);
}

// ── chip: filter selection, status kinds, dismiss affordance ─────────────────

#[test]
fn icon_button_disabled_outlined_keeps_hairline_border() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let interaction = InteractionState::default();
    let theme = Theme::dark();

    paint(
        icon_button(
            &theme,
            &interaction,
            &mut Animator::new(),
            IconButton {
                key: "ibo".into(),
                icon: Icon::Lock,
                tone: ButtonTone::Outlined,
                disabled: true,
                on_click: Some(ClickHandler::new(|| Msg::Click("ibo"))),
                ..Default::default()
            },
        ),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let q = quads(&dl)[0].2;
    // Disabled Outlined keeps the 1px hairline at `on_surface`/`disabled_container`.
    assert!((q.misc[2] - 1.0).abs() < EPS, "1px border width");
    assert_rgba(
        q.border,
        Rgba::from_color(theme.scheme.on_surface)
            .with_alpha(STATE_LAYER.disabled_container)
            .to_array(),
        "disabled outlined border",
    );
}

// ── chip: filter selection, status kinds, dismiss affordance ─────────────────

#[test]
fn chip_filter_outlines_at_rest_and_fills_when_selected() {
    let mut text = TextEngine::new();
    for theme in [Theme::dark(), Theme::light()] {
        for scale in [1.0_f32, 1.75] {
            // Unselected: transparent + 1px `outline` hairline, chip radius and height.
            let mut dl = DrawList::default();
            paint(
                chip(
                    &theme,
                    Chip {
                        key: "c".into(),
                        label: "Filter".into(),
                        on_click: Some(ClickHandler::new(|| Msg::Click("c"))),
                        ..Default::default()
                    },
                ),
                (160.0, 80.0),
                scale,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            let q = quads(&dl)[0].2;
            assert!(
                (q.dst[3] - metric::chip::HEIGHT * scale).abs() < EPS,
                "chip height"
            );
            assert!(q.fill[3] < EPS, "unselected chip is transparent");
            assert!((q.misc[2] - scale).abs() < EPS, "1px outline border");
            assert_rgba(
                q.border,
                Rgba::from_color(theme.scheme.outline).to_array(),
                "chip hairline",
            );
            for r in q.radii {
                assert!(
                    (r - metric::chip::RADIUS * scale).abs() < EPS,
                    "chip r10: {r}"
                );
            }

            // Selected: secondary_container fill, hairline gone, check leads.
            let mut dl = DrawList::default();
            let el = chip::<Msg>(
                &theme,
                Chip {
                    key: "c".into(),
                    label: "Filter".into(),
                    selected: true,
                    on_click: Some(ClickHandler::new(|| Msg::Click("c"))),
                    ..Default::default()
                },
            );
            assert_eq!(
                text_font(&el.children[0]).family,
                IconStyle::Outlined.family(SIZE.icon_m)
            );
            paint(
                el,
                (160.0, 80.0),
                scale,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            let q = quads(&dl)[0].2;
            assert_rgba(
                q.fill,
                Rgba::from_color(theme.scheme.secondary_container).to_array(),
                "selected chip fill",
            );
            assert!(q.misc[2].abs() < EPS, "selected chip drops hairline");
            // Leading check + label → at least two glyph runs' worth of glyphs.
            assert!(glyph_count(&dl) >= 2, "check + label glyphs");
        }
    }
}

#[test]
fn chip_status_kinds_paint_container_fills() {
    let mut text = TextEngine::new();
    let theme = Theme::dark();
    let s = &theme.scheme;
    for (kind, expected) in [
        (ChipKind::StatusNeutral, s.surface_container_high),
        (ChipKind::StatusWarm, s.tertiary_container),
        (ChipKind::StatusError, s.error_container),
    ] {
        let mut dl = DrawList::default();
        let frame = paint(
            chip::<Msg>(
                &theme,
                Chip {
                    key: "st".into(),
                    label: "Status".into(),
                    kind,
                    ..Default::default()
                },
            ),
            (160.0, 80.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let q = quads(&dl)[0].2;
        assert_rgba(
            q.fill,
            Rgba::from_color(expected).to_array(),
            &format!("{kind:?} fill"),
        );
        assert!(q.misc[2].abs() < EPS, "status chip has no hairline");
        // Status chips are read-only — no interactive hit entry.
        assert!(!frame.hits.iter().any(|h| h.key == Some("st".into())));
    }
}

#[test]
fn chip_click_and_dismiss_are_separate_hit_areas() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        chip(
            &theme,
            Chip {
                key: "in".into(),
                label: "Tag".into(),
                on_click: Some(ClickHandler::new(|| Msg::Click("chip"))),
                on_dismiss: Some(ClickHandler::new(|| Msg::Click("dismiss"))),
                ..Default::default()
            },
        ),
        (200.0, 80.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let body = hit_rect(&frame, "in");
    let dismiss = frame
        .hits
        .iter()
        .find(|h| h.key.is_some() && h.key != Some("in".into()))
        .expect("dismiss hit area")
        .rect;

    assert_eq!(
        click(
            &frame,
            &mut interaction,
            body.x + body.w * 0.4,
            body.y + body.h * 0.5
        ),
        vec![Msg::Click("chip")],
        "chip body click"
    );
    assert_eq!(
        click(
            &frame,
            &mut interaction,
            dismiss.x + dismiss.w * 0.5,
            dismiss.y + dismiss.h * 0.5
        ),
        vec![Msg::Click("dismiss")],
        "trailing close click"
    );
}

// ── toggle_tile: r36↔r20 veil↔primary morph, sub-page chevron ────────────────

fn tile(on: bool, anim: &mut Animator) -> Element<Msg> {
    toggle_tile(
        &Theme::dark(),
        anim,
        ToggleTile {
            key: "tile".into(),
            icon: Icon::Wifi,
            title: "Wi-Fi".into(),
            subtitle: Some("Neptuno-5G".into()),
            on,
            on_click: Some(ClickHandler::new(|| Msg::Click("tile"))),
            on_sub_page: Some(ClickHandler::new(|| Msg::Click("chevron"))),
        },
    )
}

#[test]
fn toggle_tile_springs_veil_pill_to_primary_squircle() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let theme = Theme::dark();
    let t0 = Instant::now();

    // Off: a veil pill with on_surface content.
    anim.begin_frame(t0, false);
    paint(
        tile(false, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let q = quads(&dl)[0].2;
    assert!((q.dst[3] - metric::tile::HEIGHT).abs() < EPS, "tile height");
    assert!(
        (q.radii[0] - metric::tile::HEIGHT * 0.5).abs() < EPS,
        "off pill: {}",
        q.radii[0]
    );
    assert_rgba(q.fill, theme.veil().to_array(), "off veil fill");

    // Toggle on → corners + fill spring on SPATIAL.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(120), false);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let mid = quads(&dl)[0].2;
    assert!(
        mid.radii[0] < metric::tile::HEIGHT * 0.5 && mid.radii[0] > metric::tile::ON_RADIUS,
        "corner morph mid-flight: {}",
        mid.radii[0]
    );

    // Settled: primary squircle.
    anim.begin_frame(t0 + Duration::from_millis(1500), false);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let done = quads(&dl)[0].2;
    assert!(
        (done.radii[0] - metric::tile::ON_RADIUS).abs() < 0.3,
        "on radius: {}",
        done.radii[0]
    );
    assert_rgba(
        done.fill,
        Rgba::from_color(theme.scheme.primary).to_array(),
        "on primary fill",
    );
}

#[test]
fn toggle_tile_body_and_chevron_are_separate_hit_areas() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();

    anim.begin_frame(Instant::now(), false);
    let frame = paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let body = hit_rect(&frame, "tile");
    let chevron = frame
        .hits
        .iter()
        .find(|h| h.key.is_some() && h.key != Some("tile".into()))
        .expect("chevron hit area")
        .rect;

    assert_eq!(
        click(
            &frame,
            &mut interaction,
            body.x + 20.0,
            body.y + body.h * 0.5
        ),
        vec![Msg::Click("tile")],
        "tile body toggles"
    );
    assert_eq!(
        click(
            &frame,
            &mut interaction,
            chevron.x + chevron.w * 0.5,
            chevron.y + chevron.h * 0.5
        ),
        vec![Msg::Click("chevron")],
        "chevron opens sub-page"
    );
}

#[test]
fn toggle_tile_morph_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let theme = Theme::dark();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    paint(
        tile(false, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let q = quads(&dl)[0].2;
    assert!(
        (q.radii[0] - metric::tile::ON_RADIUS).abs() < EPS,
        "reduce_motion lands on the on radius: {}",
        q.radii[0]
    );
    assert_rgba(
        q.fill,
        Rgba::from_color(theme.scheme.primary).to_array(),
        "reduce_motion primary fill",
    );
}

// ── segmented: connected corners, selection fill, styles, clicks ─────────────

fn seg(style: SegmentedStyle, selected: Option<usize>, theme: &Theme) -> Element<Msg> {
    segmented(
        "seg",
        style,
        selected,
        theme,
        (0..3)
            .map(|i| SegmentedItem {
                icon: Some(Icon::Settings),
                label: Some(format!("S{i}")),
                on_click: Some(ClickHandler::new(move || Msg::Index(i))),
            })
            .collect(),
    )
}

#[test]
fn segmented_cells_get_connected_corners_and_selection_fill() {
    let mut text = TextEngine::new();
    let theme = Theme::dark();
    for scale in [1.0_f32, 1.75] {
        let mut dl = DrawList::default();
        paint(
            seg(SegmentedStyle::Standard, Some(1), &theme),
            (400.0, 100.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let cells: Vec<_> = quads(&dl)
            .into_iter()
            .map(|q| q.2)
            .filter(|q| {
                q.misc[0] == KIND_FILL && q.dst[3] >= metric::segmented::HEIGHT * scale - EPS
            })
            .collect();
        assert_eq!(cells.len(), 3, "three cell quads");
        let inner = RADII.connected_inner * scale;
        let end = RADII.connected_end * scale;
        let expect = [
            [end, inner, inner, end],
            [inner; 4],
            [inner, end, end, inner],
        ];
        for (i, q) in cells.iter().enumerate() {
            for c in 0..4 {
                assert!(
                    (q.radii[c] - expect[i][c]).abs() < EPS,
                    "cell {i} corner {c}: {} vs {}",
                    q.radii[c],
                    expect[i][c]
                );
            }
        }
        // Selected cell 1 = primary; rest = surface_container_high.
        assert_rgba(
            cells[1].fill,
            Rgba::from_color(theme.scheme.primary).to_array(),
            "selected cell",
        );
        assert_rgba(
            cells[0].fill,
            Rgba::from_color(theme.scheme.surface_container_high).to_array(),
            "unselected cell",
        );
        // Cells separated by the join gap.
        assert!(
            (cells[0].dst[3] - metric::segmented::HEIGHT * scale).abs() < EPS,
            "cell height"
        );
        let gap = cells[1].dst[0] - (cells[0].dst[0] + cells[0].dst[2]);
        assert!(
            (gap - metric::segmented::GAP * scale).abs() < EPS,
            "join gap: {gap}"
        );
        // flex:1 — all cells share the width within pixel snapping.
        assert!(
            (cells[0].dst[2] - cells[1].dst[2]).abs() <= 2.0,
            "cell widths {:?}",
            cells.iter().map(|c| c.dst[2]).collect::<Vec<_>>()
        );
    }
}

#[test]
fn segmented_clicks_emit_per_cell_message() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        seg(SegmentedStyle::Standard, None, &theme),
        (400.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cells: Vec<_> = frame
        .hits
        .iter()
        .filter(|h| h.key.is_some() && h.key != Some("seg".into()))
        .collect();
    assert_eq!(cells.len(), 3, "three interactive cells");
    for (i, cell) in cells.iter().enumerate() {
        assert_eq!(
            click(
                &frame,
                &mut interaction,
                cell.rect.x + cell.rect.w * 0.5,
                cell.rect.y + cell.rect.h * 0.5,
            ),
            vec![Msg::Index(i)],
            "cell {i} click"
        );
    }
}

#[test]
fn segmented_large_and_veil_styles() {
    let mut text = TextEngine::new();
    let theme = Theme::dark();

    // Large: taller cells, full-pill ends.
    let mut dl = DrawList::default();
    paint(
        seg(SegmentedStyle::Large, Some(0), &theme),
        (400.0, 100.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let cells: Vec<_> = quads(&dl)
        .into_iter()
        .map(|q| q.2)
        .filter(|q| q.misc[0] == KIND_FILL && q.dst[3] >= metric::segmented::HEIGHT - EPS)
        .collect();
    assert!(
        (cells[0].dst[3] - metric::segmented::HEIGHT_LARGE).abs() < EPS,
        "large height"
    );
    assert!(
        (cells[0].radii[0] - metric::segmented::HEIGHT_LARGE * 0.5).abs() < EPS
            && (cells[0].radii[3] - metric::segmented::HEIGHT_LARGE * 0.5).abs() < EPS,
        "large end radius"
    );

    // Veil: unselected cells take the veil fill, selected stays primary.
    let mut dl = DrawList::default();
    paint(
        seg(SegmentedStyle::Veil, Some(2), &theme),
        (400.0, 100.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let cells: Vec<_> = quads(&dl)
        .into_iter()
        .map(|q| q.2)
        .filter(|q| q.misc[0] == KIND_FILL && q.dst[3] >= metric::segmented::HEIGHT - EPS)
        .collect();
    assert_rgba(cells[0].fill, theme.veil().to_array(), "veil cell");
    assert_rgba(
        cells[2].fill,
        Rgba::from_color(theme.scheme.primary).to_array(),
        "selected over veil",
    );
}

#[test]
fn segmented_large_veil_combines_large_metrics_and_veil_fill() {
    let mut text = TextEngine::new();
    for theme in [Theme::dark(), Theme::light()] {
        let mut dl = DrawList::default();
        paint(
            seg(SegmentedStyle::LargeVeil, Some(1), &theme),
            (400.0, 100.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let cells: Vec<_> = quads(&dl)
            .into_iter()
            .map(|q| q.2)
            .filter(|q| q.misc[0] == KIND_FILL && q.dst[3] >= metric::segmented::HEIGHT - EPS)
            .collect();
        assert_eq!(cells.len(), 3, "three LargeVeil cells");
        // Large metrics: taller cells, full-pill ends.
        assert!(
            (cells[0].dst[3] - metric::segmented::HEIGHT_LARGE).abs() < EPS,
            "LargeVeil height"
        );
        assert!(
            (cells[0].radii[0] - metric::segmented::HEIGHT_LARGE * 0.5).abs() < EPS
                && (cells[0].radii[3] - metric::segmented::HEIGHT_LARGE * 0.5).abs() < EPS,
            "LargeVeil end radius"
        );
        assert!(
            (cells[2].radii[1] - metric::segmented::HEIGHT_LARGE * 0.5).abs() < EPS
                && (cells[2].radii[2] - metric::segmented::HEIGHT_LARGE * 0.5).abs() < EPS,
            "LargeVeil last-cell end radius"
        );
        // Veil fill on unselected cells; selection still primary.
        assert_rgba(cells[0].fill, theme.veil().to_array(), "LargeVeil cell");
        assert_rgba(
            cells[1].fill,
            Rgba::from_color(theme.scheme.primary).to_array(),
            "LargeVeil selected",
        );
    }
}

// ── power_menu: expanding cell morph, compact corners, clicks ────────────────

const CELL: f32 = metric::power::CELL;
const EXPANDED: f32 = metric::power::EXPANDED;
const INNER: f32 = metric::power::INNER;
const END: f32 = CELL * 0.5;

fn power(focused: usize, anim: &mut Animator) -> Element<Msg> {
    power_menu(
        "pm",
        focused,
        &Theme::dark(),
        anim,
        vec![
            PowerItem {
                icon: Icon::Lock,
                label: "Lock".into(),
                hint: None,
                tone: PowerCellTone::Primary,
                on_click: Some(ClickHandler::new(|| Msg::Index(0))),
                on_hold: None,
                held: 0.0,
            },
            PowerItem {
                icon: Icon::Bedtime,
                label: "Sleep".into(),
                hint: None,
                tone: PowerCellTone::Secondary,
                on_click: Some(ClickHandler::new(|| Msg::Index(1))),
                on_hold: None,
                held: 0.0,
            },
            PowerItem {
                icon: Icon::PowerSettingsNew,
                label: "Shut down".into(),
                hint: Some("Press Enter".into()),
                tone: PowerCellTone::Tertiary,
                on_click: Some(ClickHandler::new(|| Msg::Index(2))),
                on_hold: None,
                held: 0.0,
            },
        ],
    )
}

/// Fill quads for the three cells, in paint order.
fn power_cells(dl: &DrawList) -> Vec<QuadInstance> {
    quads(dl)
        .into_iter()
        .map(|q| q.2)
        .filter(|q| q.misc[0] == KIND_FILL && q.dst[3] >= metric::power::CELL - 1.0)
        .collect()
}

/// Assert all three compact square cells with connected corners.
fn assert_compact_cells(cells: &[QuadInstance]) {
    assert_eq!(cells.len(), 3, "three cell quads");
    for (i, q) in cells.iter().enumerate() {
        assert!((q.dst[2] - CELL).abs() < EPS && (q.dst[3] - CELL).abs() < EPS);
        let exp = match i {
            0 => [END, INNER, INNER, END],
            2 => [INNER, END, END, INNER],
            _ => [INNER; 4],
        };
        for (c, (&r, &e)) in q.radii.iter().zip(exp.iter()).enumerate() {
            assert!((r - e).abs() < EPS, "cell {i} corner {c}: {r} vs {e}");
        }
    }
}

#[test]
fn power_menu_focused_cell_expands_into_labeled_pill() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let theme = Theme::dark();
    let t0 = Instant::now();

    // No focus: all three cells are compact with connected corners.
    anim.begin_frame(t0, false);
    paint(
        power(usize::MAX, &mut anim),
        (600.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cells = power_cells(&dl);
    assert_compact_cells(&cells);
    // Secondary cell fill + no floating shadow anywhere at rest.
    assert_rgba(
        cells[1].fill,
        Rgba::from_color(theme.scheme.secondary_container).to_array(),
        "secondary cell",
    );
    assert!(
        !quads(&dl).iter().any(|q| q.2.misc[0] == KIND_SHADOW),
        "no shadow on compact cells"
    );

    // Focus cell 2 → width + radii spring toward the expanded pill.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint(
        power(2, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(120), false);
    paint(
        power(2, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let mid = power_cells(&dl);
    assert!(
        mid[2].dst[2] > CELL && mid[2].dst[2] < EXPANDED,
        "expanding mid-flight: {}",
        mid[2].dst[2]
    );
    assert!(
        mid[0].dst[2] < CELL + 1.0 && mid[1].dst[2] < CELL + 1.0,
        "siblings stay compact"
    );

    // Settled: expanded pill (all corners ≈ h/2) with tertiary fill, shadow,
    // and the expanded label+hint glyphs visible.
    anim.begin_frame(t0 + Duration::from_millis(1500), false);
    paint(
        power(2, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let done = power_cells(&dl);
    assert!(
        (done[2].dst[2] - EXPANDED).abs() < 1.0,
        "expanded width: {}",
        done[2].dst[2]
    );
    for (c, &r) in done[2].radii.iter().enumerate() {
        assert!((r - END).abs() < 0.5, "expanded pill corner {c}: {r}");
    }
    assert_rgba(
        done[2].fill,
        Rgba::from_color(theme.scheme.tertiary).to_array(),
        "expanded tertiary fill",
    );
    assert!(
        quads(&dl).iter().any(|q| q.2.misc[0] == KIND_SHADOW),
        "expanded cell floats with a shadow"
    );
    assert!(
        glyph_count(&dl) >= 4,
        "icon + caption + title + hint glyphs"
    );
}

#[test]
fn power_menu_clicks_emit_per_cell_message() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();

    anim.begin_frame(Instant::now(), false);
    let frame = paint(
        power(1, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cells: Vec<_> = frame
        .hits
        .iter()
        .filter(|h| h.key.is_some() && h.key != Some("pm".into()))
        .collect();
    assert_eq!(cells.len(), 3);
    for (i, cell) in cells.iter().enumerate() {
        assert_eq!(
            click(
                &frame,
                &mut interaction,
                cell.rect.x + cell.rect.w * 0.5,
                cell.rect.y + cell.rect.h * 0.5,
            ),
            vec![Msg::Index(i)],
            "cell {i} click"
        );
    }
}

#[test]
fn power_menu_expansion_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    paint(
        power(usize::MAX, &mut anim),
        (600.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    paint(
        power(0, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    paint(
        power(0, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cells = power_cells(&dl);
    assert!(
        (cells[0].dst[2] - EXPANDED).abs() < EPS,
        "reduce_motion expands immediately: {}",
        cells[0].dst[2]
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "button built without a key")]
fn a_button_without_a_key_is_caught() {
    let mut anim = Animator::new();
    let _: Element<Msg> = button(
        &Theme::dark(),
        &InteractionState::default(),
        &mut anim,
        Button {
            label: "Shared".into(),
            ..Default::default()
        },
    );
}

#[test]
fn button_width_is_the_width_the_button_takes() {
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let mut text = TextEngine::new();
    for (size, tone, lead, trail) in [
        (ButtonSize::S, ButtonTone::Filled, None, None),
        (ButtonSize::M, ButtonTone::Tonal, Some(Icon::Add), None),
        (
            ButtonSize::L,
            ButtonTone::Text,
            Some(Icon::Add),
            Some(Icon::ChevronRight),
        ),
    ] {
        let spec = || Button::<()> {
            key: NodeKey::named("b"),
            label: "Power saver".to_owned(),
            lead_icon: lead,
            trail_icon: trail,
            tone,
            size,
            on_click: Some(ClickHandler::new(|| ())),
            ..Button::default()
        };
        let expected = button_width(&mut text, &spec());
        let mut anim = Animator::new();
        anim.begin_frame(Instant::now(), false);
        let mut dl = DrawList::default();
        let frame = paint(
            triton_engine::ui::row().child(button(&theme, &interaction, &mut anim, spec())),
            (600.0, 200.0),
            1.0,
            &interaction,
            &mut text,
            &mut dl,
        );
        let laid = hit_rect(&frame, "b").w;
        assert!(
            (laid - expected).abs() <= 1.0,
            "{size:?} {tone:?}: laid out {laid}, button_width {expected}"
        );
    }
}
