//! Taffy layout: text measurement and the retained per-surface layout tree.

use crate::anim::Animator;
use taffy::LayoutOutput;
use taffy::prelude::*;

use super::paint::{Inherited, PaintCtx, paint_node};
use super::{BuiltFrame, Element, ElementContent, InteractionState};
use crate::gpu::DrawList;
use crate::image::ImageStore;
use crate::style::FontSpec;
use crate::text::TextEngine;

/// Retained per-surface Taffy layout tree.
///
/// Each frame the freshly built [`Element`] tree is reconciled against the
/// previous frame's Taffy nodes by child position: unchanged styles and text
/// keep their nodes (and Taffy's per-node layout cache), so frames where only
/// paint state changed (hover colors, scroll offsets, transforms, springs
/// driving opacity) skip layout almost entirely, and a size change only
/// re-solves the dirty ancestor chain.
pub struct LayoutTree {
    tree: TaffyTree<TextMeasureContext>,
    root: Option<NodeId>,
    /// Reused child-id stack for reconciliation (no per-container allocation).
    scratch: Vec<NodeId>,
    /// Solves that panicked and were laid out again from a fresh tree.
    recovered: u32,
    /// Record [`crate::ui::NodeInfo`] semantic snapshots during paint (headless
    /// inspection / tests). The live Wayland runtime turns this off so a frame
    /// allocates no per-node key paths or text copies.
    pub record_nodes: bool,
}

impl std::fmt::Debug for LayoutTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutTree")
            .field("nodes", &self.tree.total_node_count())
            .field("record_nodes", &self.record_nodes)
            .finish_non_exhaustive()
    }
}

impl Default for LayoutTree {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutTree {
    /// An empty retained tree that records semantic node snapshots.
    pub fn new() -> Self {
        Self {
            tree: TaffyTree::new(),
            root: None,
            scratch: Vec::new(),
            recovered: 0,
            record_nodes: true,
        }
    }

    /// Builder: skip [`crate::ui::NodeInfo`] recording (the live runtime's setting).
    #[must_use]
    pub fn without_node_records(mut self) -> Self {
        self.record_nodes = false;
        self
    }

    /// Forget every retained node and cached text measurement, so the next
    /// frame lays out from scratch (the fonts behind the measurements changed).
    pub fn invalidate(&mut self) {
        self.tree.clear();
        self.root = None;
    }

    /// Number of live Taffy nodes held across frames.
    pub fn node_count(&self) -> usize {
        self.tree.total_node_count()
    }

    /// How many solves panicked and were laid out again from a fresh tree.
    /// Always zero unless the retained tree has a bug; tests assert on it.
    pub fn recovered_panics(&self) -> u32 {
        self.recovered
    }

    /// Reconcile `root` into the retained tree and solve layout.
    ///
    /// Reusing Taffy nodes is only safe while Taffy's per-node state stays
    /// valid. Two guards keep a frame from crashing the shell when it doesn't:
    ///
    /// - A frame that removes an absolutely placed node, or moves a node in or
    ///   out of absolute placement, starts from a fresh tree. Taffy keeps each containing block's list of the absolute boxes
    ///   it placed ("hoisted children") and refreshes it only when it lays that
    ///   block out again, which it skips for a cached, empty or hidden block;
    ///   its rounding pass then indexes the removed node (`ce1a455`). Panels
    ///   opening and closing are the frames that do this, so the cost is rare.
    /// - A solve that panics anyway is retried once on a fresh tree, so a
    ///   retention bug costs one frame's cache instead of the session.
    fn solve<M>(
        &mut self,
        root: &Element<M>,
        available: (Option<f32>, Option<f32>),
        text: &mut TextEngine,
    ) -> NodeId {
        let avail = Size {
            width: available
                .0
                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
            height: available
                .1
                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
        };
        let retained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut pass = Reconcile {
                ids: std::mem::take(&mut self.scratch),
                hoisting_changed: false,
            };
            let mut root_id = reconcile(&mut self.tree, self.root, root, &mut pass);
            self.scratch = pass.ids;
            if pass.hoisting_changed {
                self.tree.clear();
                root_id = build_fresh(&mut self.tree, root);
            }
            // A root that could not be reused was removed by `reconcile`.
            self.root = Some(root_id);
            compute(&mut self.tree, root_id, avail, text);
            root_id
        }));
        retained.unwrap_or_else(|_| {
            tracing::error!("retained layout panicked; laying this frame out from a fresh tree");
            self.recovered += 1;
            self.tree = TaffyTree::new();
            self.scratch.clear();
            let root_id = build_fresh(&mut self.tree, root);
            self.root = Some(root_id);
            compute(&mut self.tree, root_id, avail, text);
            root_id
        })
    }

    /// Natural logical size of `root` (see [`measure_tree`]).
    pub fn measure<M>(
        &mut self,
        root: &Element<M>,
        max_space: (Option<f32>, Option<f32>),
        text: &mut TextEngine,
    ) -> (f32, f32) {
        let root_id = self.solve(root, max_space, text);
        let layout = self.tree.layout(root_id).expect("root layout");
        (layout.size.width, layout.size.height)
    }

    /// Lay out and paint `root` into `draw_list` (see [`layout_and_paint`]).
    /// Hover and press fills and the press scale ease through `anim`, the
    /// surface's animator.
    #[allow(
        clippy::too_many_arguments,
        reason = "the one-shot entry point takes every per-frame input the retained tree takes"
    )]
    pub fn layout_and_paint<M>(
        &mut self,
        root: Element<M>,
        available: (Option<f32>, Option<f32>),
        scale: f32,
        interaction: &InteractionState,
        anim: &mut Animator,
        text: &mut TextEngine,
        images: &ImageStore,
        draw_list: &mut DrawList,
    ) -> BuiltFrame<M> {
        draw_list.clear();
        let root_id = self.solve(&root, available, text);
        let root_layout = self.tree.layout(root_id).expect("root layout");
        let mut frame = BuiltFrame {
            content_size: (root_layout.size.width, root_layout.size.height),
            ..BuiltFrame::default()
        };
        let mut cx = PaintCtx {
            tree: &self.tree,
            scale,
            interaction,
            anim,
            text,
            images,
            scratch_glyphs: Vec::new(),
            key_path: Vec::new(),
            record_nodes: self.record_nodes,
        };
        paint_node(
            &mut cx,
            root_id,
            root,
            Inherited::ROOT,
            draw_list,
            &mut frame,
        );
        frame
    }
}

/// Measure the natural logical size of `root` using Taffy + `TextEngine`,
/// without emitting GPU commands. Used by dynamic content-sized surfaces before
/// configuring/resizing their Wayland layer surface.
pub fn measure_tree<M>(
    root: &Element<M>,
    max_space: (Option<f32>, Option<f32>),
    text: &mut TextEngine,
) -> (f32, f32) {
    LayoutTree::new().measure(root, max_space, text)
}

/// Layout and paint `root` into `draw_list`, returning a [`BuiltFrame`] with
/// blur regions, input regions, and interactive hit targets.
///
/// One-shot convenience over a throwaway [`LayoutTree`]; long-lived surfaces
/// keep a [`LayoutTree`] so unchanged subtrees reuse last frame's layout.
///
/// `images` is the CPU-side [`ImageStore`]; image elements resolve source
/// pixel dimensions from it for `Cover`/`Contain`/`Fill` fitting.
#[allow(
    clippy::too_many_arguments,
    reason = "the one-shot entry point takes every per-frame input the retained tree takes"
)]
pub fn layout_and_paint<M>(
    root: Element<M>,
    available: (Option<f32>, Option<f32>),
    scale: f32,
    interaction: &InteractionState,
    text: &mut TextEngine,
    images: &ImageStore,
    draw_list: &mut DrawList,
) -> BuiltFrame<M> {
    // A fresh animator: hover and press show at once.
    LayoutTree::new().layout_and_paint(
        root,
        available,
        scale,
        interaction,
        &mut Animator::new(),
        text,
        images,
        draw_list,
    )
}

pub(super) struct TextMeasureContext {
    text: String,
    font: FontSpec,
    wrap: bool,
    /// Width-independent natural size of a non-wrapping run, memoized for the
    /// node so Taffy's repeated measure passes (and later frames) skip shaping.
    natural: Option<Size<f32>>,
}

impl TextMeasureContext {
    fn new(text: &str, font: &FontSpec, wrap: bool) -> Self {
        Self {
            text: text.to_owned(),
            font: font.clone(),
            wrap,
            natural: None,
        }
    }
}

fn compute(
    tree: &mut TaffyTree<TextMeasureContext>,
    root: NodeId,
    avail: Size<AvailableSpace>,
    text: &mut TextEngine,
) {
    let _ = tree.compute_layout_with_measure(root, avail, |inputs, _node_id, ctx, style| {
        measure_leaf(inputs, ctx, style, text)
    });
}

/// State threaded through one [`reconcile`] pass.
struct Reconcile {
    /// Shared child-id stack (no per-container allocation).
    ids: Vec<NodeId>,
    /// An absolutely placed node was removed, or a node moved in or out of
    /// absolute placement (see [`LayoutTree::solve`]).
    hoisting_changed: bool,
}

/// Layout-relevant leaf kind of an element; a node is reused only when the
/// kind matches (text leaves carry a measure context, containers children).
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeafKind {
    Container,
    Text,
    Leaf,
}

fn leaf_kind<M>(elem: &Element<M>) -> LeafKind {
    match elem.content {
        ElementContent::Container => LeafKind::Container,
        ElementContent::Text { .. } => LeafKind::Text,
        _ => LeafKind::Leaf,
    }
}

fn node_kind(tree: &TaffyTree<TextMeasureContext>, node: NodeId) -> LeafKind {
    if tree.get_node_context(node).is_some() {
        LeafKind::Text
    } else if tree.child_count(node) > 0 {
        LeafKind::Container
    } else {
        // A childless node may be an empty container or a non-text leaf;
        // both are plain styled nodes, so either element kind can reuse it.
        LeafKind::Leaf
    }
}

/// Reconcile `elem` against the retained node `existing` (if any), returning
/// the node id that now represents it. Taffy marks a node and its ancestors
/// dirty only when its style, measure context or child list actually changed.
fn reconcile<M>(
    tree: &mut TaffyTree<TextMeasureContext>,
    existing: Option<NodeId>,
    elem: &Element<M>,
    pass: &mut Reconcile,
) -> NodeId {
    let want = leaf_kind(elem);
    let reusable = existing.filter(|&n| {
        let have = node_kind(tree, n);
        have == want || (have == LeafKind::Leaf && want != LeafKind::Text)
    });
    let Some(node) = reusable else {
        if let Some(old) = existing {
            remove_subtree(tree, old, pass);
        }
        return build_fresh(tree, elem);
    };

    if let Ok(style) = tree.style(node)
        && *style != elem.layout
    {
        pass.hoisting_changed |= style.position != elem.layout.position;
        let _ = tree.set_style(node, elem.layout.clone());
    }
    match &elem.content {
        ElementContent::Text {
            text, font, wrap, ..
        } => {
            let same = tree
                .get_node_context(node)
                .is_some_and(|c| c.text == *text && c.font == *font && c.wrap == *wrap);
            if !same {
                let _ =
                    tree.set_node_context(node, Some(TextMeasureContext::new(text, font, *wrap)));
            }
        }
        ElementContent::Container => {
            let old_count = tree.child_count(node);
            let new_count = elem.children.len();
            let mut changed = old_count != new_count;
            // Shared stack layout for this container: `[base, mid)` snapshots
            // the old children (removing a replaced child detaches it and would
            // shift live indices), `[mid, ..)` accumulates the new child ids.
            // Every recursive call restores the stack to its own base.
            let base = pass.ids.len();
            pass.ids
                .extend((0..old_count).filter_map(|i| tree.child_at_index(node, i).ok()));
            let mid = pass.ids.len();
            for (i, child) in elem.children.iter().enumerate() {
                let prev = pass.ids.get(base + i).copied().filter(|_| i < old_count);
                let id = reconcile(tree, prev, child, pass);
                changed |= prev != Some(id);
                pass.ids.push(id);
            }
            if changed {
                let _ = tree.set_children(node, &pass.ids[mid..]);
                for i in new_count..old_count {
                    let stale = pass.ids[base + i];
                    remove_subtree(tree, stale, pass);
                }
            }
            pass.ids.truncate(base);
        }
        _ => {
            // Non-text leaf reusing a node that previously held children.
            if tree.child_count(node) > 0 {
                let stale = tree.children(node).unwrap_or_default();
                let _ = tree.set_children(node, &[]);
                for s in stale {
                    remove_subtree(tree, s, pass);
                }
            }
        }
    }
    node
}

fn build_fresh<M>(tree: &mut TaffyTree<TextMeasureContext>, elem: &Element<M>) -> NodeId {
    match &elem.content {
        ElementContent::Text {
            text, font, wrap, ..
        } => tree
            .new_leaf_with_context(
                elem.layout.clone(),
                TextMeasureContext::new(text, font, *wrap),
            )
            .expect("taffy text leaf"),
        ElementContent::Container => {
            let child_ids: Vec<NodeId> =
                elem.children.iter().map(|c| build_fresh(tree, c)).collect();
            tree.new_with_children(elem.layout.clone(), &child_ids)
                .expect("taffy container")
        }
        _ => tree.new_leaf(elem.layout.clone()).expect("taffy leaf"),
    }
}

fn remove_subtree(tree: &mut TaffyTree<TextMeasureContext>, node: NodeId, pass: &mut Reconcile) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if let Ok(children) = tree.children(n) {
            stack.extend(children);
        }
        pass.hoisting_changed |= tree
            .style(n)
            .is_ok_and(|s| s.position == Position::Absolute);
        let _ = tree.remove(n);
    }
}

fn measure_leaf(
    inputs: taffy::LayoutInput,
    ctx: Option<&mut TextMeasureContext>,
    style: &Style,
    text: &mut TextEngine,
) -> LayoutOutput {
    let Some(ctx) = ctx else {
        return taffy::compute_leaf_layout(inputs, style, |_, _| 0.0, |_, _| Size::ZERO);
    };
    taffy::compute_leaf_layout(
        inputs,
        style,
        |_, _| 0.0,
        |known, avail| {
            let m = if ctx.wrap {
                let max_w = known.width.or(match avail.width {
                    AvailableSpace::Definite(w) => Some(w),
                    AvailableSpace::MinContent => Some(0.0),
                    AvailableSpace::MaxContent => None,
                });
                let m = text.measure(&ctx.text, &ctx.font, max_w);
                Size {
                    width: m.width.ceil(),
                    height: m.height.ceil(),
                }
            } else {
                // A non-wrapping run is shaped unconstrained (exactly as paint
                // draws it), so its natural size never depends on the space.
                *ctx.natural.get_or_insert_with(|| {
                    let m = text.measure(&ctx.text, &ctx.font, None);
                    Size {
                        width: m.width.ceil(),
                        height: m.height.ceil(),
                    }
                })
            };
            Size {
                width: known.width.unwrap_or(m.width),
                height: known.height.unwrap_or(m.height),
            }
        },
    )
}
