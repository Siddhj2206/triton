//! The retained [`LayoutTree`] must produce exactly the layout a fresh solve
//! would, across frames that add, remove, reorder-by-kind, restyle and retext
//! nodes.

use triton_engine::TextEngine;
use triton_engine::draw::DrawList;
use triton_engine::ui::{LayoutTree, layout_and_paint};
use triton_engine::{
    Element, FontSpec, ImageId, ImageStore, ImageStyle, InteractionState, Rgba, box_, col, image,
    row, text,
};

/// A deterministic family of trees that differ structurally by `variant`.
fn tree(variant: u32) -> Element<()> {
    let mut list = col().id("list").w(300.0).gap(4.0);
    let rows = 3 + (variant % 4) as usize;
    for i in 0..rows {
        let label = if variant.is_multiple_of(3) {
            format!("row {i}")
        } else {
            format!("a much longer row label {i}")
        };
        let mut r = row()
            .id(format!("r{i}").as_str())
            .h(24.0 + (variant % 2) as f32 * 8.0);
        // Swap the leading child's kind between text, a box and an image.
        r = match (variant + i as u32) % 3 {
            0 => r.child(text(label, FontSpec::ui(13.0), Rgba::WHITE)),
            1 => r.child(box_().w(10.0 + i as f32).h(10.0)),
            _ => r.child(image(ImageId(1), ImageStyle::default()).size(16.0, 16.0)),
        };
        if variant % 2 == 1 {
            r = r.child(box_().flex_1().h(4.0).bg(Rgba::BLACK));
        }
        if (variant + i as u32).is_multiple_of(4) {
            r = r.child(
                col()
                    .child(text("nested", FontSpec::ui(11.0), Rgba::WHITE))
                    .child(text("wrap me please", FontSpec::ui(11.0), Rgba::WHITE).text_wrap()),
            );
        }
        list = list.child(r);
    }
    col().p(8.0).child(list)
}

fn rects(frame: &triton_engine::BuiltFrame<()>) -> Vec<(Option<u64>, [i32; 4])> {
    frame
        .nodes
        .iter()
        .map(|n| {
            (
                n.key.map(|k| k.0),
                [
                    (n.rect.x * 100.0).round() as i32,
                    (n.rect.y * 100.0).round() as i32,
                    (n.rect.w * 100.0).round() as i32,
                    (n.rect.h * 100.0).round() as i32,
                ],
            )
        })
        .collect()
}

#[test]
fn retained_layout_matches_fresh_layout_across_structural_changes() {
    let mut te = TextEngine::new();
    let images = ImageStore::new();
    let interaction = InteractionState::default();
    let mut dl = DrawList::default();
    let mut retained = LayoutTree::new();
    let sequence = [0, 1, 2, 3, 3, 7, 4, 0, 5, 6, 1, 1, 9, 2];
    for (frame_no, &v) in sequence.iter().enumerate() {
        let avail = (Some(320.0), None);
        let a = retained.layout_and_paint(
            tree(v),
            avail,
            &mut triton_engine::ViewContext {
                now: std::time::Instant::now(),
                logical_size: (
                    avail.0.unwrap_or_default() as u32,
                    avail.1.unwrap_or_default() as u32,
                ),
                scale: 1.5,
                interaction: &interaction,
                anim: &mut triton_engine::Animator::new(),
                text: &mut te,
                images: &images,
            },
            &mut dl,
        );
        let qa = dl.quad_count();
        let b = layout_and_paint(tree(v), avail, 1.5, &interaction, &mut te, &images, &mut dl);
        assert_eq!(
            a.content_size, b.content_size,
            "frame {frame_no} variant {v}"
        );
        assert_eq!(rects(&a), rects(&b), "frame {frame_no} variant {v}");
        assert_eq!(qa, dl.quad_count(), "frame {frame_no} variant {v}");
    }
}

#[test]
fn retained_layout_does_not_leak_nodes() {
    let mut te = TextEngine::new();
    let mut retained = LayoutTree::new();
    let big = retained.measure(&tree(3), (Some(320.0), None), &mut te);
    let count_big = retained.node_count();
    for v in [0, 4, 8, 3, 0, 4] {
        let _ = retained.measure(&tree(v), (Some(320.0), None), &mut te);
    }
    let _ = retained.measure(&tree(3), (Some(320.0), None), &mut te);
    assert_eq!(retained.node_count(), count_big);
    assert_eq!(
        retained.measure(&tree(3), (Some(320.0), None), &mut te),
        big
    );
}

/// A container that loses every child, one of them positioned, and then the
/// root itself replaced by another kind: the closing of a panel whose view
/// empties out. Each must lay out without touching a removed node.
#[test]
fn emptying_a_container_of_positioned_boxes_and_replacing_the_root() {
    let mut te = TextEngine::new();
    let mut retained = LayoutTree::new();
    let full = || -> Element<()> {
        col().child(
            box_()
                .w(100.0)
                .h(100.0)
                .child(box_().absolute().w(10.0).h(10.0))
                .child(text("card", FontSpec::ui(12.0), Rgba::WHITE)),
        )
    };
    let avail = (Some(320.0), Some(240.0));
    let _ = retained.measure(&full(), avail, &mut te);
    let _ = retained.measure(&col::<()>().child(box_().w(100.0).h(100.0)), avail, &mut te);
    let _ = retained.measure(&full(), avail, &mut te);
    let _ = retained.measure(&col::<()>(), avail, &mut te);
    let _ = retained.measure(
        &text::<()>("gone", FontSpec::ui(12.0), Rgba::WHITE),
        avail,
        &mut te,
    );
    let _ = retained.measure(&full(), avail, &mut te);
    assert_eq!(
        retained.measure(&full(), avail, &mut te),
        LayoutTree::new().measure(&full(), avail, &mut te)
    );
}
