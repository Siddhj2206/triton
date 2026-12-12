//! Headless `DrawList` integration tests for triton-kit Phase 1A.1 surface
//! primitives. Everything is exercised through public APIs: `layout_and_paint`
//! at 1.0 and 1.75 scale, `BuiltFrame::dispatch_event`, deterministic
//! `Animator::begin_frame`, dark and light `Theme`.

use std::time::{Duration, Instant};
use triton_engine::ui::ClickHandler;

use triton_design::color::STATE_LAYER;
use triton_design::material::{Material, ShadowToken};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{
    DrawBatch, DrawList, EdgeFade, KIND_FILL, KIND_SHADOW, KIND_TOP_HIGHLIGHT, QuadInstance,
    ScissorRect,
};
use triton_engine::image::ImageStore;
use triton_engine::style::{Edges, Rect, Rgba};
use triton_engine::ui::{
    BuiltFrame, Element, InputEvent, InteractionState, NodeKey, box_, col, layout_and_paint, row,
};
use triton_kit::metric;
use triton_kit::{
    DialogCard, ListFill, Orientation, ScrollAreaOptions, ScrollExtent, SectionStyle, card,
    dialog_card, divider, empty_state, island, list_group, list_row, list_row_text, loading_state,
    panel, scrim, scroll_area, section, shadow_gutter,
};
use triton_kit::{MaterialExt, Theme};
use triton_kit::{NavItem, WindowSidebar, nav_item, window_sidebar};
use triton_kit::{SortDir, TableColumn, TableDensity, table_header, table_row};

const EPS: f32 = 1e-3;
const THUMB: f32 = metric::scrollbar::WIDTH;
const THUMB_ACTIVE: f32 = metric::scrollbar::WIDTH_ACTIVE;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Dismiss,
    Action(&'static str),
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

// ── panel: materials, highlight, shadow, blur regions ─────────────────────────

#[test]
fn panel_reports_blur_for_translucent_materials_only() {
    let mut text = TextEngine::new();
    for (mat, blurs) in [
        (Material::Solid, 0usize),
        (Material::Mica, 1),
        (Material::Glass, 1),
        (Material::Thick, 1),
    ] {
        for scale in [1.0_f32, 1.75] {
            let mut dl = DrawList::default();
            let frame = paint(
                panel::<Msg>(mat, 20.0, &Theme::dark()).w(120.0).h(80.0),
                (120.0, 80.0),
                scale,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            assert_eq!(frame.blur_rects.len(), blurs, "{mat:?} at {scale}x");
        }
    }
}

#[test]
fn panel_paints_highlight_shadow_and_border_per_material() {
    let mut text = TextEngine::new();
    for theme in [Theme::dark(), Theme::light()] {
        let mut dl = DrawList::default();
        paint::<Msg>(
            col().w(300.0).h(300.0).children([
                panel(Material::Solid, 12.0, &theme).w(100.0).h(40.0),
                panel(Material::Glass, 12.0, &theme).w(100.0).h(40.0),
                panel(Material::Thick, 12.0, &theme).w(100.0).h(40.0),
            ]),
            (300.0, 300.0),
            1.75,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let qs = quads(&dl);
        let fills: Vec<_> = qs
            .iter()
            .filter(|q| q.2.misc[0] == KIND_FILL || q.2.misc[0] == KIND_TOP_HIGHLIGHT)
            .collect();
        assert_eq!(fills.len(), 3);
        // Solid → plain fill; Glass & Thick → top-highlight kind + hairline border.
        assert_eq!(fills[0].2.misc[0], KIND_FILL);
        assert_eq!(fills[1].2.misc[0], KIND_TOP_HIGHLIGHT);
        assert_eq!(fills[2].2.misc[0], KIND_TOP_HIGHLIGHT);
        assert!(
            (fills[1].2.misc[2] - 1.75).abs() < EPS,
            "1px border at 1.75x"
        );
        // Shadows only on floating materials (Glass, Thick).
        let shadows: Vec<_> = qs.iter().filter(|q| q.2.misc[0] == KIND_SHADOW).collect();
        assert_eq!(shadows.len(), 2);
        // Translucent fills request the interior cutout; FLOATING blur 40 vs FLOATING_LARGE 80.
        assert!((shadows[0].2.border[3] - 1.0).abs() < EPS);
        assert!((shadows[0].2.misc[2] - 40.0 * 1.75).abs() < 0.5);
        assert!((shadows[1].2.misc[2] - 80.0 * 1.75).abs() < 0.5);
    }
}

#[test]
fn panel_smoothing_matches_material_float_state() {
    // Floating materials (Glass, Thick) stay circular to match niri's window
    // corners; grounded materials (Solid, Mica) keep CORNER_SMOOTHING.
    let mut text = TextEngine::new();
    for (mat, smoothing) in [
        (Material::Solid, CORNER_SMOOTHING),
        (Material::Mica, CORNER_SMOOTHING),
        (Material::Glass, 0.0),
        (Material::Thick, 0.0),
    ] {
        let mut dl = DrawList::default();
        paint::<Msg>(
            panel(mat, 16.0, &Theme::dark()).w(80.0).h(50.0),
            (80.0, 50.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let body = quads(&dl)
            .into_iter()
            .map(|q| q.2)
            .find(|q| q.misc[0] == KIND_FILL || q.misc[0] == KIND_TOP_HIGHLIGHT)
            .expect("panel body quad");
        assert!(
            (body.misc[1] - smoothing).abs() < EPS,
            "{mat:?} smoothing {} (expected {smoothing})",
            body.misc[1]
        );
    }
}

#[test]
fn material_fill_matches_theme_tints() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    paint::<Msg>(
        col().children([
            panel(Material::Solid, 0.0, &theme).w(10.0).h(10.0),
            panel(Material::Glass, 0.0, &theme).w(10.0).h(10.0),
        ]),
        (100.0, 100.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    let solid = theme.material_fill(Material::Solid).to_array();
    let glass = theme.material_fill(Material::Glass).to_array();
    assert_rgba(qs[0].2.fill, solid, "solid fill");
    assert_eq!(qs[1].2.misc[0], KIND_SHADOW, "Glass shadow before fill");
    assert_rgba(qs[2].2.fill, glass, "glass fill");
}

// ── island + shadow_gutter ────────────────────────────────────────────────────

#[test]
fn island_is_glass_pill_with_floating_shadow_and_gutter() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let frame = paint::<Msg>(
        shadow_gutter(island(&Theme::dark()).child(box_().w(80.0).h(30.0))),
        (400.0, 200.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    // gutter: FLOATING blur40 → pad 80; y offset 16 → top 64, bottom 96.
    let g = ShadowToken::FLOATING.gutter();
    let h = SIZE.bar_height + g.top + g.bottom;
    assert!(
        (frame.content_size.1 - h).abs() < EPS,
        "island+gutter height"
    );
    assert_eq!(frame.blur_rects.len(), 1, "island reports Glass blur");
    let qs = quads(&dl);
    let island_fill = qs
        .iter()
        .find(|q| q.2.misc[0] == KIND_TOP_HIGHLIGHT)
        .expect("island quad");
    // Pill: radii clamp to h/2, smoothing 0.
    assert!((island_fill.2.radii[0] - SIZE.bar_height * 0.5).abs() < EPS);
    assert!(
        (island_fill.2.misc[1] - 0.0).abs() < EPS,
        "pill smoothing 0"
    );
}

// ── card ──────────────────────────────────────────────────────────────────────

#[test]
fn card_uses_container_low_radius_and_padding() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    paint::<Msg>(
        card(&theme).child(box_().w(30.0).h(20.0).bg(Rgba::WHITE)),
        (300.0, 200.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    let card_q = qs[0].2;
    assert_eq!(card_q.fill, theme.scheme.surface_container_low.to_array());
    assert!((card_q.radii[0] - metric::card::RADIUS).abs() < EPS);
    // Child sits inside the card padding.
    let pad = metric::card::PAD;
    assert!((qs[1].2.dst[0] - pad).abs() < EPS && (qs[1].2.dst[1] - pad).abs() < EPS);
}

// ── scrim + dialog ────────────────────────────────────────────────────────────

#[test]
fn scrim_covers_surface_at_45_percent_and_captures_input() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let frame = paint::<Msg>(
        scrim(),
        (300.0, 200.0),
        1.75,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    assert_rgba(qs[0].2.fill, [0.0, 0.0, 0.0, 0.45], "scrim");
    assert_eq!(qs[0].2.dst, [0.0, 0.0, 525.0, 350.0]);
    assert_eq!(frame.input_rects.len(), 1, "scrim captures all input");
}

fn action_button(
    key: &str,
    label: &str,
    tone: triton_kit::ButtonTone,
    tag: &'static str,
) -> Element<Msg> {
    triton_kit::button(
        &Theme::dark(),
        triton_engine::WidgetContext {
            interaction: &InteractionState::default(),
            anim: &mut Animator::new(),
        },
        triton_kit::Button {
            key: key.into(),
            label: label.into(),
            tone,
            on_click: Some(ClickHandler::new(move || Msg::Action(tag))),
            ..Default::default()
        },
    )
}

#[test]
fn scrim_blocks_clicks_scrolls_and_hover_below() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    // A clickable button and a scrollable column sit *below* the scrim.
    let below = triton_kit::button(
        &theme,
        triton_engine::WidgetContext {
            interaction: &interaction,
            anim: &mut anim,
        },
        triton_kit::Button {
            key: "below".into(),
            label: "Below".into(),
            on_click: Some(ClickHandler::new(|| Msg::Action("below"))),
            ..Default::default()
        },
    );
    let scroller = scroll_area::<Msg>(
        triton_kit::ScrollArea {
            key: ("sa-below").into(),
            extent: ScrollExtent::Fixed(120.0),
            options: ScrollAreaOptions::default(),
        },
        &theme,
        triton_engine::WidgetContext {
            interaction: &interaction,
            anim: &mut anim,
        },
        (0..8).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
    );
    anim.begin_frame(t0, false);
    let frame = paint(
        box_().w_full().h_full().children([
            col().children([below, scroller]),
            scrim().absolute().inset_all(0.0),
        ]),
        (300.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    // Hover: the covered button key is invisible to hover queries.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 40.0, y: 30.0 },
        &mut interaction,
    );
    assert!(
        !interaction.hovered_keys.contains(&NodeKey::named("below")),
        "hover must not reach through the scrim: {:?}",
        interaction.hovered_keys
    );
    // Click: press+release on the scrim never fires the button below.
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 40.0,
            y: 30.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 40.0,
            y: 30.0,
            button: 272,
        },
        &mut interaction,
    );
    assert!(msgs.is_empty(), "scrim swallows clicks: {msgs:?}");
    // Wheel: the scroll container below receives nothing.
    frame.dispatch_event(
        &InputEvent::Scroll {
            x: 40.0,
            y: 80.0,
            delta_y: 60.0,
        },
        &mut interaction,
    );
    assert!(
        interaction.scroll_offset(NodeKey::named("sa-below")).abs() < EPS,
        "wheel must not scroll content behind the scrim"
    );
}

#[test]
fn dialog_card_is_an_opaque_thick_card_with_its_actions_on_the_right() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        box_()
            .w_full()
            .h_full()
            .on_click(|| Msg::Dismiss)
            .child(dialog_card(
                &theme,
                DialogCard {
                    key: "delete".into(),
                    icon: Some(triton_design::icon::Icon::Delete),
                    title: "Delete items?".into(),
                    body: Some("They can be restored for 30 days.".into()),
                    actions: vec![
                        action_button("cancel", "Cancel", triton_kit::ButtonTone::Text, "cancel"),
                        action_button(
                            "del",
                            "Delete",
                            triton_kit::ButtonTone::Destructive,
                            "delete",
                        ),
                    ],
                    ..Default::default()
                },
            )),
        (600.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    let qs = quads(&dl);
    assert_eq!(frame.blur_rects.len(), 1, "Thick card blur region");
    let card_rect = frame.blur_rects[0].rect;
    assert!((card_rect.w - metric::dialog::WIDTH).abs() < EPS);
    assert!(qs.iter().any(|q| q.2.misc[0] == KIND_TOP_HIGHLIGHT));
    assert!(glyph_count(&dl) > 0, "title/body/action glyphs");
    // No scrim of its own: the host brings it.
    assert!(!qs.iter().any(|q| {
        q.2.fill
            .iter()
            .zip([0.0, 0.0, 0.0, 0.45])
            .all(|(a, e)| (a - e).abs() < EPS)
    }));

    // Dead card area never reaches what lies behind; outside it does.
    let click = |x: f32, y: f32, interaction: &mut InteractionState| {
        frame.dispatch_event(&InputEvent::PointerDown { x, y, button: 272 }, interaction);
        frame
            .dispatch_event(&InputEvent::PointerUp { x, y, button: 272 }, interaction)
            .0
    };
    assert!(click(card_rect.x + 4.0, card_rect.y + 4.0, &mut interaction).is_empty());
    assert_eq!(
        click(card_rect.x + card_rect.w + 10.0, 5.0, &mut interaction),
        vec![Msg::Dismiss]
    );
}

#[test]
fn destructive_button_tone_uses_error_container() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    paint::<Msg>(
        triton_kit::button(
            &theme,
            triton_engine::WidgetContext {
                interaction: &InteractionState::default(),
                anim: &mut Animator::new(),
            },
            triton_kit::Button {
                key: "d".into(),
                label: "X".into(),
                tone: triton_kit::ButtonTone::Destructive,
                on_click: Some(ClickHandler::new(|| Msg::Dismiss)),
                ..Default::default()
            },
        ),
        (200.0, 100.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    assert_eq!(qs[0].2.fill, theme.scheme.error_container.to_array());
}

// ── divider ──────────────────────────────────────────────────────────────────

#[test]
fn divider_is_1px_glass_hairline() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    paint::<Msg>(
        col().w(200.0).h(50.0).children([
            divider(Orientation::Horizontal, &theme),
            divider(Orientation::Vertical, &theme).h(20.0),
        ]),
        (200.0, 50.0),
        1.75,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    assert_eq!(qs[0].2.fill, qs[1].2.fill);
    assert!((qs[0].2.dst[3] - 1.75).abs() < EPS, "1px @1.75x");
    assert!((qs[0].2.dst[2] - 350.0).abs() < EPS, "w_full");
    assert_eq!(
        qs[1].2.fill,
        theme
            .scheme
            .on_surface
            .with_alpha(STATE_LAYER.disabled_container)
            .to_array(),
        "on-glass dark hairline"
    );
    assert!((qs[1].2.dst[2] - 1.75).abs() < EPS);
}

// ── empty_state ───────────────────────────────────────────────────────────────

#[test]
fn empty_state_centers_title_subtitle_in_on_surface_variant() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    paint::<Msg>(
        col().w(400.0).h(200.0).child(empty_state(
            Some(triton_design::icon::Icon::Search),
            "No results",
            Some("Try a different query"),
            &theme,
        )),
        (400.0, 200.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    assert!(glyph_count(&dl) >= 3, "icon + two text runs");
    // Glyph extents should be roughly centered horizontally in the 400px box.
    let mut min_x = f32::MAX;
    let mut max_x = 0f32;
    for b in &dl.batches {
        if let DrawBatch::Glyphs { instances, .. } = b {
            for g in instances {
                min_x = min_x.min(g.dst[0]);
                max_x = max_x.max(g.dst[0] + g.dst[2]);
            }
        }
    }
    let center = min_x.midpoint(max_x);
    assert!(
        (center - 200.0).abs() < 60.0,
        "content roughly centered, got {center}"
    );
}

// ── list_group / list_row ─────────────────────────────────────────────────────

#[test]
fn list_group_assigns_outer_inner_and_single_corners() {
    let mut text = TextEngine::new();
    let theme = Theme::dark();
    let build = |n: usize| -> Element<Msg> {
        col().w(300.0).child(list_group(
            ListFill::Container,
            &theme,
            (0..n).map(|i| {
                list_row(
                    triton_kit::ListRow {
                        key: Some(NodeKey::from_pair("row", i)),
                        selected: false,
                        on_click: None,
                        below: None,
                    },
                    &theme,
                    [list_row_text("Title", Some("Sub"), false, &theme)],
                )
            }),
        ))
    };
    for scale in [1.0_f32, 1.75] {
        let mut dl = DrawList::default();
        paint(
            build(3),
            (300.0, 400.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let row_quads: Vec<_> = quads(&dl)
            .into_iter()
            .map(|q| q.2)
            .filter(|q| q.misc[0] == KIND_FILL)
            .collect();
        assert_eq!(row_quads.len(), 3);
        let (outer, inner) = (RADII.list_outer, RADII.list_inner);
        let expect = [
            [outer, outer, inner, inner],
            [inner; 4],
            [inner, inner, outer, outer],
        ];
        for (i, q) in row_quads.iter().enumerate() {
            for c in 0..4 {
                assert!(
                    (q.radii[c] - expect[i][c] * scale).abs() < EPS,
                    "row {i} corner {c}"
                );
            }
            assert_eq!(q.fill, theme.scheme.surface_container.to_array());
        }
    }
    // Single-item group → all outer.
    let mut dl = DrawList::default();
    paint(
        build(1),
        (300.0, 100.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let q = quads(&dl)[0].2;
    assert!(q.radii.iter().all(|&r| (r - RADII.list_outer).abs() < EPS));
}

#[test]
fn list_group_veil_and_selected_fill() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    paint::<Msg>(
        col().w(300.0).child(list_group(
            ListFill::Veil,
            &theme,
            [
                list_row(
                    triton_kit::ListRow {
                        key: Some(("a").into()),
                        selected: true,
                        on_click: None,
                        below: None,
                    },
                    &theme,
                    [list_row_text("Sel", None, true, &theme)],
                ),
                list_row(
                    triton_kit::ListRow {
                        key: Some(("b").into()),
                        selected: false,
                        on_click: None,
                        below: None,
                    },
                    &theme,
                    [list_row_text("Row", None, false, &theme)],
                ),
            ],
        )),
        (300.0, 200.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    assert_eq!(
        qs[0].2.fill,
        theme.scheme.secondary_container.to_array(),
        "selected wins over Veil"
    );
    assert_rgba(qs[1].2.fill, theme.veil().to_array(), "Veil row fill");
}

// ── scroll_area ───────────────────────────────────────────────────────────────

fn scroll_frame(
    interaction: &InteractionState,
    anim: &mut Animator,
    theme: &Theme,
    text: &mut TextEngine,
    dl: &mut DrawList,
) -> BuiltFrame<Msg> {
    paint(
        scroll_area::<Msg>(
            triton_kit::ScrollArea {
                key: ("sa").into(),
                extent: ScrollExtent::Fixed(100.0),
                options: ScrollAreaOptions {
                    gap: 0.0,
                    padding: Edges::ZERO,
                    edge_fade: Some(Edges::xy(0.0, 12.0)),
                    ..ScrollAreaOptions::default()
                },
            },
            theme,
            triton_engine::WidgetContext { interaction, anim },
            (0..8).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
        ),
        (160.0, 100.0),
        1.0,
        interaction,
        text,
        dl,
    )
}

#[test]
fn a_filling_scroll_area_takes_what_its_column_has_left() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let list = |extent| {
        scroll_area::<Msg>(
            triton_kit::ScrollArea {
                key: ("sa").into(),
                extent,
                options: ScrollAreaOptions::default(),
            },
            &theme,
            triton_engine::WidgetContext {
                interaction: &interaction,
                anim: &mut Animator::new(),
            },
            (0..20).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
        )
    };
    // 300 tall: a 50 header, the list, a 70 footer.
    let column = col()
        .h(300.0)
        .w(160.0)
        .child(box_().h(50.0).w_full())
        .child(list(ScrollExtent::Fill))
        .child(box_().id(NodeKey::named("footer")).h(70.0).w_full());
    paint(
        column,
        (160.0, 300.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    assert!(
        qs.iter().any(|q| q.0
            == Some(ScissorRect {
                x: 0,
                y: 50,
                w: 160,
                h: 180
            })),
        "the list is clipped to the 180 between header and footer"
    );

    // Short content under `AtMost` keeps its own height.
    let mut dl = DrawList::default();
    let short = scroll_area::<Msg>(
        triton_kit::ScrollArea {
            key: ("short").into(),
            extent: ScrollExtent::AtMost(200.0),
            options: ScrollAreaOptions::default(),
        },
        &theme,
        triton_engine::WidgetContext {
            interaction: &interaction,
            anim: &mut anim,
        },
        (0..2).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
    );
    let column = col()
        .h(300.0)
        .w(160.0)
        .child(short)
        .child(box_().h(10.0).w_full().bg(theme.scheme.primary));
    paint(
        column,
        (160.0, 300.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let primary = theme.scheme.primary.to_array();
    let marker = quads(&dl)
        .into_iter()
        .find(|q| q.2.fill == primary)
        .expect("marker");
    assert!((marker.2.dst[1] - 80.0).abs() < EPS, "{:?}", marker.2.dst);
}

#[test]
fn scroll_area_clips_fades_scrolls_and_morphs_thumb() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    let frame = scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let qs = quads(&dl);
    let thumb = qs.last().expect("thumb").2;
    assert!((thumb.dst[2] - THUMB).abs() < EPS, "rest thumb width");
    assert!((thumb.fill[3] - 0.5).abs() < EPS, "rest alpha .5");
    // Children are scissored to the scroll rect and carry the edge fade.
    assert!(
        qs.iter().any(|q| q.0
            == Some(ScissorRect {
                x: 0,
                y: 0,
                w: 160,
                h: 100
            })),
        "scissor"
    );
    assert!(
        qs.iter().any(|q| q.1.is_some_and(|f| f.widths[3] > 0.0)),
        "bottom edge fade on children when overflow exists below"
    );
    assert!(
        qs.iter()
            .all(|q| q.1.is_none_or(|f| f.widths[2].abs() < EPS)),
        "no top edge fade at scroll_y == 0"
    );

    // Wheel scroll registers the offset.
    frame.dispatch_event(
        &InputEvent::Scroll {
            x: 30.0,
            y: 30.0,
            delta_y: 60.0,
        },
        &mut interaction,
    );
    assert!((interaction.scroll_offset(NodeKey::named("sa")) - 60.0).abs() < EPS);

    // Hover inside → scroll_hovered → thumb springs toward the active width/@.75.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 30.0, y: 30.0 },
        &mut interaction,
    );
    assert!(interaction.is_scroll_hovered(NodeKey::named("sa")));

    // The retarget frame itself still reports the start value; the next
    // frame samples the spring mid-flight. Scrolling down also activates top fade.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let scrolled_qs = quads(&dl);
    assert!(
        scrolled_qs
            .iter()
            .any(|q| q.1.is_some_and(|f| f.widths[2] > 0.0)),
        "top edge fade activates once scrolled down"
    );
    anim.begin_frame(t0 + Duration::from_millis(64), false);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let w_mid = quads(&dl).last().unwrap().2.dst[2];
    assert!(
        w_mid > THUMB && w_mid < THUMB_ACTIVE,
        "thumb widening mid-flight: {w_mid}"
    );

    anim.begin_frame(t0 + Duration::from_millis(600), false);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let thumb2 = quads(&dl).last().unwrap().2;
    assert!(
        (thumb2.dst[2] - THUMB_ACTIVE).abs() < 0.6,
        "hover thumb width: {}",
        thumb2.dst[2]
    );
    assert!(thumb2.fill[3] > 0.6, "hover alpha toward .75");

    // Children keep intrinsic height past the viewport (no flex-shrink squeeze)
    // and off-screen rows are culled from the DrawList for smooth scrolling.
    let visible_white: Vec<_> = quads(&dl)
        .into_iter()
        .filter(|q| q.2.fill.iter().all(|c| *c > 0.99))
        .collect();
    assert!(
        !visible_white.is_empty() && visible_white.len() < 8,
        "only viewport-visible white children are emitted (got {})",
        visible_white.len()
    );
    assert!(
        visible_white
            .iter()
            .all(|q| (q.2.dst[3] - 40.0).abs() < EPS),
        "visible children keep their full 40px intrinsic height without flex-shrink"
    );
}

#[test]
fn scroll_area_thumb_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState {
        scroll_hovered: Some(NodeKey::named("sa")),
        ..Default::default()
    };
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    // Register keys at rest first (scroll_hovered was preset for clarity).
    interaction.scroll_hovered = None;
    anim.begin_frame(t0, true);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    assert!((quads(&dl).last().unwrap().2.dst[2] - THUMB).abs() < EPS);

    // Hover under reduce_motion: 120ms fade completes deterministically.
    interaction.scroll_hovered = Some(NodeKey::named("sa"));
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let w = quads(&dl).last().unwrap().2.dst[2];
    assert!(
        (w - THUMB_ACTIVE).abs() < EPS,
        "reduce_motion fade reaches the active width: {w}"
    );
}

#[test]
fn glass_and_thick_panels_collect_blur_and_input_rects_while_solid_only_collects_input() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();
    let theme = Theme::dark();

    let make_panel = |material: Material, radius: f32| {
        let mut el = col().material(material, &theme).rounded(radius);
        if let Some(sh) = material.shadow() {
            el = el.shadow(sh);
        }
        el
    };

    let root: Element<()> = row()
        .w(400.0)
        .h(120.0)
        .p(12.0)
        .gap(16.0)
        .child(make_panel(Material::Glass, 20.0).w(100.0).h(80.0))
        .child(make_panel(Material::Thick, 24.0).w(120.0).h(80.0))
        .child(make_panel(Material::Solid, 12.0).w(80.0).h(80.0));

    let frame = layout_and_paint(
        root,
        (Some(400.0), Some(120.0)),
        1.75,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // Only Glass and Thick request compositor blur (Solid has no blur spec).
    assert_eq!(frame.blur_rects.len(), 2);
    assert_eq!(frame.blur_rects[0].rect, Rect::new(12.0, 12.0, 100.0, 80.0));
    assert!(
        (frame.blur_rects[0].radii[0] - 20.0).abs() <= EPS,
        "glass blur radius"
    );

    assert_eq!(
        frame.blur_rects[1].rect,
        Rect::new(128.0, 12.0, 120.0, 80.0)
    );
    assert!(
        (frame.blur_rects[1].radii[0] - 24.0).abs() <= EPS,
        "thick blur radius"
    );

    // All three panels capture Wayland input regions (logical surface px).
    assert_eq!(frame.input_rects.len(), 3);
    assert_eq!(
        frame.input_rects[2].rect,
        Rect::new(264.0, 12.0, 80.0, 80.0)
    );
    assert!(
        (frame.input_rects[2].radii[0] - 12.0).abs() <= EPS,
        "solid input radius"
    );

    // Glass and Thick also emit KIND_TOP_HIGHLIGHT quads; Solid emits KIND_FILL.
    let quads = quads(&draw_list);
    let highlight_count = quads
        .iter()
        .filter(|(_, _, q)| (q.misc[0] - KIND_TOP_HIGHLIGHT).abs() < EPS)
        .count();
    let shadow_count = quads
        .iter()
        .filter(|(_, _, q)| (q.misc[0] - KIND_SHADOW).abs() < EPS)
        .count();
    let fill_count = quads
        .iter()
        .filter(|(_, _, q)| (q.misc[0] - KIND_FILL).abs() < EPS)
        .count();

    assert_eq!(highlight_count, 2, "Glass + Thick top highlight quads");
    assert_eq!(shadow_count, 2, "Glass + Thick floating shadows");
    assert_eq!(fill_count, 1, "Solid fill quad");
}

#[test]
fn selected_rows_share_one_set_of_inks() {
    let theme = Theme::dark();
    let (title, sub) = triton_kit::row_inks(true, &theme);
    let on = theme.scheme.on_secondary_container;
    assert_eq!(title, on);
    assert_eq!(sub, on.with_alpha(metric::ink::SECONDARY));
    let (title, sub) = triton_kit::row_inks(false, &theme);
    assert_eq!(title, theme.scheme.on_surface);
    assert_eq!(sub, theme.scheme.on_surface_variant);
}

// ── table ─────────────────────────────────────────────────────────────────────

#[test]
fn a_table_lines_figures_up_under_their_heads_and_picks_a_row() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    let figure = |w| box_().w(w).h(10.0).bg(Rgba::WHITE);
    let header = table_header::<Msg>(
        &theme,
        TableDensity::Regular,
        vec![
            TableColumn {
                label: "Name".into(),
                ..TableColumn::default()
            },
            TableColumn {
                label: "CPU".into(),
                width: Some(80.0),
                sorted: Some(SortDir::Descending),
                total: Some("12%".into()),
                on_click: Some(ClickHandler::new(|| Msg::Action("sort"))),
            },
        ],
    );
    let picked = table_row(
        triton_kit::TableRow {
            key: ("row").into(),
            density: TableDensity::Regular,
            selected: true,
        },
        &theme,
        Some(ClickHandler::new(|| Msg::Action("pick"))),
        vec![(figure(40.0), None), (figure(20.0), Some(80.0))],
    );
    let frame = paint(
        col().w(300.0).child(header).child(picked),
        (300.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    // The row sits under the two-line head, at its height, picked.
    let fill = theme.scheme.secondary_container.to_array();
    let row_q = qs.iter().find(|q| q.2.fill == fill).expect("picked row");
    assert!((row_q.2.dst[1] - metric::table::HEADER).abs() < EPS);
    assert!((row_q.2.dst[3] - metric::table::ROW).abs() < EPS);
    // The figure ends where its column's padding begins.
    let white = Rgba::WHITE.to_array();
    let figures: Vec<_> = qs.iter().filter(|q| q.2.fill == white).collect();
    let right = figures
        .iter()
        .map(|q| q.2.dst[0] + q.2.dst[2])
        .fold(0.0, f32::max);
    assert!(
        (right - (300.0 - metric::table::CELL_PAD)).abs() < EPS,
        "{right}"
    );
    // The first column starts after its padding.
    let left = figures.iter().map(|q| q.2.dst[0]).fold(f32::MAX, f32::min);
    assert!((left - metric::table::CELL_PAD).abs() < EPS, "{left}");

    let click = |x: f32, y: f32, interaction: &mut InteractionState| {
        frame.dispatch_event(&InputEvent::PointerDown { x, y, button: 272 }, interaction);
        frame
            .dispatch_event(&InputEvent::PointerUp { x, y, button: 272 }, interaction)
            .0
    };
    assert_eq!(
        click(260.0, 10.0, &mut interaction),
        vec![Msg::Action("sort")]
    );
    assert_eq!(
        click(100.0, metric::table::HEADER + 5.0, &mut interaction),
        vec![Msg::Action("pick")]
    );
}

#[test]
fn a_section_names_its_rows_above_them_and_an_untitled_one_does_not() {
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let body_top = |title: &str, style| {
        let mut text = TextEngine::new();
        let mut dl = DrawList::default();
        let body = box_().h(40.0).w_full().bg(Rgba::WHITE);
        paint(
            col()
                .w(200.0)
                .child(section::<Msg>(title, style, body, &theme)),
            (200.0, 200.0),
            1.0,
            &interaction,
            &mut text,
            &mut dl,
        );
        let white = quads(&dl)
            .into_iter()
            .find(|q| q.2.misc[0] == KIND_FILL && q.2.fill == [1.0, 1.0, 1.0, 1.0])
            .expect("the body is painted");
        (white.2.dst[1], glyph_count(&dl))
    };

    let (top, glyphs) = body_top("Recent", SectionStyle::List);
    assert!(
        (top - (metric::section::HEIGHT + metric::section::GAP)).abs() < EPS,
        "a list's heading has its own line: body at {top}"
    );
    assert!(glyphs > 0, "the heading is drawn");

    let (top, _) = body_top("Network", SectionStyle::Group);
    assert!(
        top > metric::section::GAP,
        "a group's heading sits above it"
    );

    let (top, glyphs) = body_top("", SectionStyle::Group);
    assert!(top.abs() < EPS && glyphs == 0, "no title, no heading");
}

#[test]
fn a_loading_state_turns_its_ring_until_what_it_waits_for_comes() {
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    paint(
        col()
            .w(300.0)
            .h(200.0)
            .child(loading_state::<Msg>("Reading…", &theme, &mut anim)),
        (300.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "the ring asks for the next frame");
    assert!(glyph_count(&dl) > 0, "the label is drawn");
}

#[test]
fn a_window_sidebar_lists_its_pages_and_lights_the_one_shown() {
    let theme = Theme::dark();
    let mut interaction = InteractionState::default();
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    let page = |key: &'static str, selected: bool, below: Option<Element<Msg>>| {
        nav_item(
            &theme,
            NavItem {
                key: NodeKey::named(key),
                label: key.to_owned(),
                selected,
                below,
                on_click: Some(ClickHandler::new(move || Msg::Action(key))),
                ..NavItem::default()
            },
        )
    };
    let items = vec![
        page("network", true, None),
        page("sound", false, Some(box_().h(40.0).w_full())),
    ];
    let sidebar = window_sidebar(
        &theme,
        &interaction,
        &mut anim,
        WindowSidebar {
            key: NodeKey::named("nav"),
            width: 220.0,
            head: Some(box_().h(36.0).w_full()),
            items,
            ..WindowSidebar::default()
        },
    );
    let frame = paint(
        row().h(400.0).child(sidebar),
        (400.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    let lit = theme.scheme.secondary_container.to_array();
    let pills: Vec<_> = quads(&dl)
        .into_iter()
        .filter(|q| q.2.misc[0] == KIND_FILL && q.2.fill == lit)
        .collect();
    assert_eq!(pills.len(), 1, "only the page shown is lit");
    let pill = pills[0].2;
    assert!((pill.dst[3] - metric::window_sidebar::NAV).abs() < EPS);
    assert!(
        (pill.radii[0] - metric::window_sidebar::NAV * 0.5).abs() < EPS,
        "a one-line item is a pill"
    );
    let pad = metric::window_sidebar::PAD;
    assert!(
        (pill.dst[1] - (pad + 36.0 + pad)).abs() < EPS,
        "the list starts a pad under the head: {}",
        pill.dst[1]
    );

    let sound = frame
        .hits
        .iter()
        .find(|h| h.key == Some(NodeKey::named("sound")))
        .expect("sound is a target")
        .rect;
    assert!(
        (sound.h - (metric::window_sidebar::NAV + 40.0 + metric::window_sidebar::ROW_PAD)).abs()
            < EPS,
        "what is below sits inside the item"
    );
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: sound.x + 20.0,
            y: sound.y + 10.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: sound.x + 20.0,
            y: sound.y + 10.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(msgs, vec![Msg::Action("sound")]);
}

#[test]
fn bar_island_items_are_concentric_with_the_pill() {
    use triton_design::shape::concentric;
    // Items sit `bar::PAD` inside the pill and share its corner centre.
    assert_eq!(
        concentric(metric::bar::ITEM / 2.0, metric::bar::PAD),
        triton_design::SIZE.bar_height / 2.0
    );
}

#[test]
fn group_fill_drives_row_feedback_even_with_a_below_slot() {
    for theme in [Theme::dark(), Theme::light()] {
        for fill in [ListFill::Raised, ListFill::Container, ListFill::Veil] {
            let row = list_row(
                triton_kit::ListRow {
                    key: Some("choice".into()),
                    selected: false,
                    on_click: Some(ClickHandler::new(|| Msg::Action("choose"))),
                    below: Some(box_().id("details")),
                },
                &theme,
                [box_().id("label")],
            );
            let group = list_group(fill, &theme, [row]);
            let row = &group.children[0];
            let background = row.visual.fill.expect("group supplies the fill");
            assert_eq!(row.children.len(), 2);
            assert_eq!(
                row.visual.hover_fill,
                Some(background.over(theme.scheme.on_surface, STATE_LAYER.hover))
            );
            assert_eq!(
                row.visual.press_fill,
                Some(background.over(theme.scheme.on_surface, STATE_LAYER.press))
            );
        }
    }
}
