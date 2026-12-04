//! Engine capabilities added for the shell's requests in
//! What the shell asked of the engine: input-transparent subtrees, per-button clicks,
//! drag gestures, hover messages, wheel handlers, surface keys, key releases,
//! scroll into view, horizontal scrolling, text overflow, lingering presence
//! and the multi-surface composite.

use std::time::Duration;

use triton_engine::TextEngine;

use triton_engine::{
    CompositeLayer, DragEvent, DragPhase, Element, FontSpec, HeadlessSession, InputEvent, Key,
    Modifiers, NodeKey, PointerButton, Rgba, ScrollAlign, ScrollDelta, Spring, SurfaceAnchor,
    SurfaceMargin, SurfaceSize, SurfaceSpec, TextOverflow, Transition, box_, col,
    composite_surfaces, place_surface, row, text,
};

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Click(&'static str),
    Secondary(&'static str),
    Middle(&'static str),
    Drag(DragPhase, (f32, f32), (f32, f32)),
    Hover(&'static str, bool),
    Wheel(f32, f32),
    SurfaceKey(Key),
    FieldKey(Key),
    Released(Key, bool),
}

fn card(key: &'static str, w: f32, h: f32) -> Element<Msg> {
    box_().id(key).size(w, h).bg(Rgba::WHITE)
}

#[test]
fn input_transparent_subtree_reports_no_input_and_lets_clicks_through() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 100.0), 1.0);
    let frame = s.render(|_| {
        box_()
            .size(200.0, 100.0)
            .child(
                card("below", 200.0, 100.0)
                    .absolute()
                    .inset_xy(0.0, 0.0)
                    .on_click(|| Msg::Click("below")),
            )
            .child(
                col()
                    .absolute()
                    .inset_xy(0.0, 0.0)
                    .input_transparent()
                    .child(card("osd", 200.0, 100.0).on_click(|| Msg::Click("osd"))),
            )
    });
    // Only the element below claims input.
    assert_eq!(frame.input_rects.len(), 1);
    assert_eq!(s.tap_key("below").unwrap(), vec![Msg::Click("below")]);
}

#[test]
fn buttons_route_to_their_own_handlers() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 100.0), 1.0);
    s.render(|_| {
        row()
            .child(
                card("tile", 100.0, 100.0)
                    .on_click(|| Msg::Click("tile"))
                    .on_secondary_click(|| Msg::Secondary("tile"))
                    .on_middle_click(|| Msg::Middle("tile")),
            )
            .child(card("plain", 100.0, 100.0).on_click(|| Msg::Click("plain")))
    });
    assert_eq!(
        s.click_key("tile", PointerButton::Secondary).unwrap(),
        vec![Msg::Secondary("tile")]
    );
    assert_eq!(
        s.click_key("tile", PointerButton::Middle).unwrap(),
        vec![Msg::Middle("tile")]
    );
    assert_eq!(s.tap_key("tile").unwrap(), vec![Msg::Click("tile")]);
    // A right click no longer fires the primary action.
    assert_eq!(s.click_key("plain", PointerButton::Secondary).unwrap(), []);
}

#[test]
fn drag_gesture_reports_origin_and_release_and_stays_clickable() {
    let mut s = HeadlessSession::<Msg>::new((300.0, 100.0), 1.0);
    let view = |_: &mut triton_engine::ViewContext<'_>| {
        card("toast", 200.0, 60.0)
            .on_click(|| Msg::Click("toast"))
            .on_drag_gesture(|e: DragEvent| Some(Msg::Drag(e.phase, e.origin, e.pos)))
    };
    s.render(view);
    let msgs = s.drag_key("toast", (0.25, 0.5), (0.75, 0.5)).unwrap();
    assert_eq!(
        msgs,
        vec![
            Msg::Drag(DragPhase::Start, (50.0, 30.0), (50.0, 30.0)),
            Msg::Drag(DragPhase::Move, (50.0, 30.0), (150.0, 30.0)),
            Msg::Drag(DragPhase::End, (50.0, 30.0), (150.0, 30.0)),
        ]
    );
    // A press and release in place is a click too, after the End.
    let msgs = s.tap_key("toast").unwrap();
    assert_eq!(msgs.last(), Some(&Msg::Click("toast")));
    assert!(matches!(
        msgs[msgs.len() - 2],
        Msg::Drag(DragPhase::End, ..)
    ));
}

#[test]
fn a_drag_the_pointer_leaves_mid_hold_is_cancelled() {
    let mut s = HeadlessSession::<Msg>::new((300.0, 100.0), 1.0);
    s.render(|_| {
        card("cell", 200.0, 60.0)
            .on_click(|| Msg::Click("cell"))
            .on_drag_gesture(|e: DragEvent| Some(Msg::Drag(e.phase, e.origin, e.pos)))
    });
    let start = s.dispatch(&InputEvent::PointerDown {
        x: 50.0,
        y: 30.0,
        button: 272,
    });
    assert_eq!(
        start,
        vec![Msg::Drag(DragPhase::Start, (50.0, 30.0), (50.0, 30.0))]
    );
    assert_eq!(
        s.dispatch(&InputEvent::PointerLeave),
        vec![Msg::Drag(DragPhase::Cancel, (50.0, 30.0), (50.0, 30.0))]
    );
    // The drag is over: coming back moves nothing.
    let back = s.dispatch(&InputEvent::PointerMove { x: 120.0, y: 30.0 });
    assert_eq!(back, vec![]);
}

#[test]
fn on_hover_reports_enter_and_leave_per_element() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 100.0), 1.0);
    s.render(|_| {
        row()
            .child(card("a", 100.0, 100.0).on_hover(|h| Msg::Hover("a", h)))
            .child(card("b", 100.0, 100.0).on_hover(|h| Msg::Hover("b", h)))
    });
    assert_eq!(s.hover_key("a").unwrap(), vec![Msg::Hover("a", true)]);
    assert_eq!(
        s.hover_key("b").unwrap(),
        vec![Msg::Hover("a", false), Msg::Hover("b", true)]
    );
    assert_eq!(
        s.dispatch(&InputEvent::PointerLeave),
        vec![Msg::Hover("b", false)]
    );
}

#[test]
fn on_scroll_takes_the_wheel_before_the_scroller_below() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 100.0), 1.0);
    s.render(|_| {
        col()
            .id("list")
            .size(200.0, 100.0)
            .scroll_y()
            .child(
                card("pill", 200.0, 40.0).on_scroll(|d: ScrollDelta| Some(Msg::Wheel(d.dx, d.dy))),
            )
            .child(
                card("plain", 200.0, 40.0).on_scroll(|_| None), // declines: list scrolls
            )
            .child(card("tail", 200.0, 200.0))
    });
    assert_eq!(
        s.scroll_key("pill", 36.0).unwrap(),
        vec![Msg::Wheel(0.0, 36.0)]
    );
    assert_eq!(s.interaction().scroll_offset(NodeKey::named("list")), 0.0);
    assert_eq!(s.scroll_key("plain", 36.0).unwrap(), []);
    assert_eq!(s.interaction().scroll_offset(NodeKey::named("list")), 36.0);
}

#[test]
fn surface_keys_beat_an_idle_text_field_painted_above() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 100.0), 1.0);
    s.render(|_| {
        col()
            .on_surface_key(|e| match e {
                InputEvent::KeyDown { key: Key::Down, .. } => Some(Msg::SurfaceKey(Key::Down)),
                _ => None,
            })
            .child(card("field", 200.0, 40.0).on_key(|e| match e {
                InputEvent::KeyDown { key, .. } => Some(Msg::FieldKey(*key)),
                _ => None,
            }))
    });
    // Nothing focused: the surface handler wins for keys it wants...
    assert_eq!(
        s.send_key(Key::Down, None),
        vec![Msg::SurfaceKey(Key::Down)]
    );
    // ...and the field still gets the rest.
    assert_eq!(
        s.send_key(Key::Char('a'), Some("a")),
        vec![Msg::FieldKey(Key::Char('a'))]
    );
    // Focused, the field comes first.
    s.interaction_mut().focused = Some(NodeKey::named("field"));
    assert_eq!(s.send_key(Key::Down, None), vec![Msg::FieldKey(Key::Down)]);
}

#[test]
fn key_releases_carry_the_modifiers_left() {
    let mut s = HeadlessSession::<Msg>::new((100.0, 100.0), 1.0);
    s.render(|_| {
        col().size(100.0, 100.0).on_surface_key(|e| match e {
            InputEvent::KeyUp { key, modifiers } => Some(Msg::Released(*key, modifiers.alt)),
            _ => None,
        })
    });
    assert_eq!(
        s.send_key_up(Key::Alt, Modifiers::default()),
        vec![Msg::Released(Key::Alt, false)]
    );
    assert_eq!(s.interaction().modifiers(), Modifiers::default());
}

fn list(rows: usize) -> Element<Msg> {
    col()
        .id("list")
        .size(200.0, 100.0)
        .scroll_y()
        .children((0..rows).map(|i| box_().id(("row", i)).size(200.0, 40.0)))
}

#[test]
fn scroll_into_view_moves_by_the_least_amount_in_the_same_frame() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 100.0), 1.0);
    s.render(|_| list(10));
    s.scroll_into_view(("row", 5));
    let frame = s.render(|_| list(10));
    // Row 5 spans 200..240; the 100 px viewport ends exactly at its bottom.
    let row5 = frame.node_by_key(("row", 5).into()).unwrap().rect;
    assert!((row5.y + row5.h - 100.0).abs() < 0.01, "{row5:?}");
    assert_eq!(s.interaction().scroll_offset(NodeKey::named("list")), 140.0);
    // Already visible: no motion; scrolling back up aligns the top edge.
    s.scroll_into_view(("row", 4));
    s.render(|_| list(10));
    assert_eq!(s.interaction().scroll_offset(NodeKey::named("list")), 140.0);
    s.scroll_into_view(("row", 1));
    s.render(|_| list(10));
    assert_eq!(s.interaction().scroll_offset(NodeKey::named("list")), 40.0);
    assert!(s.interaction().scroll_into_view.is_empty());
}

#[test]
fn scroll_into_view_centred_puts_the_item_mid_viewport_within_the_content() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 60.0), 1.0);
    // Item 1 (100..190) is fully visible at the start, so nearest stays put but
    // centring moves.
    s.render(|_| shelf());
    s.scroll_into_view(("item", 1));
    s.render(|_| shelf());
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        0.0
    );
    s.scroll_into_view_aligned(("item", 1), ScrollAlign::Center);
    s.render(|_| shelf());
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        45.0
    );
    // Item 3 spans 300..390; centred in 200 px, the shelf starts at 245.
    s.scroll_into_view_aligned(("item", 3), ScrollAlign::Center);
    let frame = s.render(|_| shelf());
    let item = frame.node_by_key(("item", 3).into()).unwrap().rect;
    assert!((item.x + item.w / 2.0 - 100.0).abs() < 0.01, "{item:?}");
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        245.0
    );
    // The ends clamp: the first item stays at the start, the last at the end.
    s.scroll_into_view_aligned(("item", 0), ScrollAlign::Center);
    s.render(|_| shelf());
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        0.0
    );
    s.scroll_into_view_aligned(("item", 7), ScrollAlign::Center);
    s.render(|_| shelf());
    // 8 items of 90 with 10 gaps = 790 wide; max offset 590.
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        590.0
    );
}

fn shelf() -> Element<Msg> {
    row()
        .id("shelf")
        .size(200.0, 60.0)
        .gap(10.0)
        .scroll_x()
        .children((0..8).map(|i| box_().id(("item", i)).size(90.0, 60.0)))
}

#[test]
fn a_scroll_request_waits_for_an_invisible_subtree_to_appear() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 60.0), 1.0);
    s.scroll_into_view_aligned(("item", 3), ScrollAlign::Center);
    // The first frame of an entrance: nothing of it is painted.
    s.render(|_| col().opacity(0.0).child(shelf()));
    s.render(|_| col().opacity(0.5).child(shelf()));
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        245.0
    );
}

#[test]
fn scroll_x_scrolls_sideways_under_either_wheel_and_into_view() {
    let mut s = HeadlessSession::<Msg>::new((200.0, 60.0), 1.0);
    let frame = s.render(|_| shelf());
    // Children keep their width instead of shrinking to fit.
    assert_eq!(frame.node_by_key(("item", 0).into()).unwrap().rect.w, 90.0);
    s.scroll_x_key("shelf", 50.0).unwrap();
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        50.0
    );
    // A vertical wheel step moves a horizontal-only shelf sideways.
    s.render(|_| shelf());
    s.scroll_key("shelf", 30.0).unwrap();
    assert_eq!(
        s.interaction().scroll_offset_x(NodeKey::named("shelf")),
        80.0
    );
    // Item 6 spans 600..690.
    s.scroll_into_view(("item", 6));
    let frame = s.render(|_| shelf());
    let item = frame.node_by_key(("item", 6).into()).unwrap().rect;
    assert!((item.x + item.w - 200.0).abs() < 0.01, "{item:?}");
}

#[test]
fn ellipsis_cuts_on_a_cluster_and_fits() {
    let mut engine = TextEngine::new();
    let font = FontSpec::ui(14.0);
    let long = "A very long network name that does not fit";
    let cut = engine.ellipsize(long, &font, 120.0);
    assert!(cut.ends_with('\u{2026}'), "{cut}");
    assert!(cut.len() < long.len());
    assert!(engine.measure(&cut, &font, None).width <= 120.5);
    assert_eq!(engine.ellipsize("Short", &font, 120.0), "Short");
}

#[test]
fn right_to_left_ellipsis_keeps_the_start_and_fits() {
    let mut engine = TextEngine::new();
    let font = FontSpec::ui(14.0);
    let long = "مرحبا بالعالم — هذا نص طويل من اليمين إلى اليسار";
    let cut = engine.ellipsize(long, &font, 120.0);
    assert!(cut.ends_with('\u{2026}'), "{cut}");
    assert!(long.starts_with(cut.trim_end_matches('\u{2026}')), "{cut}");
    assert!(engine.measure(&cut, &font, None).width <= 120.5, "{cut}");
}

#[test]
fn truncating_text_shrinks_inside_a_row_instead_of_overflowing() {
    let long = "A very long media title that keeps going and going";
    let mut s = HeadlessSession::<Msg>::new((200.0, 40.0), 1.0);
    for mode in [TextOverflow::Ellipsis, TextOverflow::Fade(24)] {
        let frame = s.render(|_| {
            row()
                .w(200.0)
                .child(
                    text(long, FontSpec::ui(14.0), Rgba::WHITE)
                        .id("title")
                        .text_overflow(mode),
                )
                .child(box_().id("icon").size(24.0, 24.0).flex_shrink(0.0))
        });
        let title = frame.node_by_key("title".into()).unwrap().rect;
        let icon = frame.node_by_key("icon".into()).unwrap().rect;
        assert!(title.w <= 176.5, "{mode:?}: {title:?}");
        assert!((icon.x - title.w).abs() < 0.5, "{mode:?}: icon pushed out");
    }
}

#[test]
fn mounted_presence_tracks_the_exit() {
    let mut s = HeadlessSession::<Msg>::new((100.0, 100.0), 1.0);
    let view = |show: bool| {
        move |ctx: &mut triton_engine::ViewContext<'_>| {
            let p = ctx.anim.presence(
                "panel",
                show,
                Spring::SPATIAL,
                Transition::tween(Duration::from_millis(150), triton_engine::Easing::STANDARD),
            );
            col().child_opt(p.mounted.then(|| box_().size(10.0, 10.0)))
        }
    };
    s.render(view(true));
    assert!(s.has_mounted_presence());
    s.advance(Duration::from_secs(1));
    s.render(view(false));
    assert!(s.has_mounted_presence(), "exit still playing");
    s.advance(Duration::from_secs(1));
    s.render(view(false));
    assert!(!s.has_mounted_presence());
}

#[test]
fn surfaces_are_placed_by_anchor_and_margin_and_composited() {
    let out = (1000.0, 600.0);
    let bar = SurfaceSpec {
        anchor: SurfaceAnchor::TOP | SurfaceAnchor::LEFT | SurfaceAnchor::RIGHT,
        margin: SurfaceMargin {
            top: 8,
            right: 8,
            left: 8,
            ..SurfaceMargin::default()
        },
        sizing: SurfaceSize::Fixed(0, 40),
        ..SurfaceSpec::default()
    };
    let r = place_surface(&bar, (0.0, 40.0), out);
    assert_eq!((r.x, r.y, r.w, r.h), (8.0, 8.0, 984.0, 40.0));
    let panel = SurfaceSpec {
        anchor: SurfaceAnchor::TOP | SurfaceAnchor::RIGHT,
        margin: SurfaceMargin {
            top: 56,
            right: 12,
            ..SurfaceMargin::default()
        },
        ..SurfaceSpec::default()
    };
    let r = place_surface(&panel, (300.0, 200.0), out);
    assert_eq!((r.x, r.y), (688.0, 56.0));
    let osd = SurfaceSpec {
        anchor: SurfaceAnchor::BOTTOM,
        margin: SurfaceMargin {
            bottom: 40,
            ..SurfaceMargin::default()
        },
        ..SurfaceSpec::default()
    };
    let r = place_surface(&osd, (200.0, 50.0), out);
    assert_eq!((r.x, r.y), (400.0, 510.0));

    // 2×2 red square at (1, 1) on a 4×4 black output at scale 1.
    let red = [255, 0, 0, 255].repeat(4);
    let (w, h, px) = composite_surfaces(
        (4.0, 4.0),
        1.0,
        Rgba::BLACK,
        &[CompositeLayer {
            at: (1.0, 1.0),
            size: (2, 2),
            rgba: &red,
        }],
    );
    assert_eq!((w, h), (4, 4));
    assert_eq!(&px[0..4], &[0, 0, 0, 255]);
    let at = |x: usize, y: usize| &px[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
    assert_eq!(at(1, 1), &[255, 0, 0, 255]);
    assert_eq!(at(3, 3), &[0, 0, 0, 255]);
}
