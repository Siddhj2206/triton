//! Laid-out frame: hit targets, semantic node snapshot, and input dispatch.

use super::{
    BlurRect, ClickHandler, DragHandler, InputEvent, InteractionState, KeyHandler, NodeKey, Rect,
    ScrollbarStyle,
};

// ── laid-out tree & hit testing ──────────────────────────────────────────────

/// One interactive hit target extracted automatically during layout/paint.
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat hit-test capability flags mirror Element flags"
)]
pub struct HitEntry<M> {
    pub key: Option<NodeKey>,
    /// Unrotated placed rectangle (logical surface px); see [`Self::rotation`].
    pub rect: Rect,
    /// Clockwise rotation (radians) of `rect` about its center.
    pub rotation: f32,
    pub clip: Option<Rect>,
    pub scrollable: bool,
    pub scrollbar: ScrollbarStyle,
    /// Enclosing scrollable container key when this element is painted inside a
    /// `scroll_y()` subtree, so `input_opaque` descendants inside a scroll area
    /// still route wheel scrolling and `scroll_hovered` to their own scroller.
    pub scroll_ancestor: Option<NodeKey>,
    /// Element is opaque to hit-testing: interactive entries painted beneath
    /// it (earlier in the hit list) cannot receive pointer events.
    pub input_opaque: bool,
    pub content_height: f32,
    pub focusable: bool,
    pub hoverable: bool,
    pub on_click: Option<ClickHandler<M>>,
    pub on_drag: Option<DragHandler<M>>,
    pub on_key: Option<KeyHandler<M>>,
}

impl<M> HitEntry<M> {
    /// Whether `(x, y)` lies inside this entry's (possibly rotated) rect and
    /// its clip.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        if self.clip.is_some_and(|c| !c.contains(x, y)) {
            return false;
        }
        if self.rotation.abs() <= 1e-6 {
            return self.rect.contains(x, y);
        }
        let (cx, cy) = (
            self.rect.x + self.rect.w * 0.5,
            self.rect.y + self.rect.h * 0.5,
        );
        let (s, c) = (-self.rotation).sin_cos();
        let (dx, dy) = (x - cx, y - cy);
        self.rect
            .contains(cx + c * dx - s * dy, cy + s * dx + c * dy)
    }
}

impl<M> std::fmt::Debug for HitEntry<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HitEntry")
            .field("key", &self.key)
            .field("rect", &self.rect)
            .field("scrollable", &self.scrollable)
            .finish_non_exhaustive()
    }
}

/// Content kind recorded for a laid-out node in [`BuiltFrame::nodes`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NodeKind {
    Container,
    Text(String),
    Image,
    /// Vector [`crate::Path`] leaf.
    Path,
    Polyline,
}

/// Capability and visual flags recorded for a laid-out node in [`BuiltFrame::nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat semantic inspector flags mirror Element flags"
)]
pub struct NodeFlags {
    pub scrollable: bool,
    pub focusable: bool,
    pub hoverable: bool,
    pub input_opaque: bool,
    pub blur: bool,
    pub captures_input: bool,
    pub has_shadow: bool,
}

/// Semantic snapshot of one laid-out element, recorded during [`layout_and_paint`].
#[derive(Debug, Clone, PartialEq)]
pub struct NodeInfo {
    pub key: Option<NodeKey>,
    /// Key path from the outermost keyed ancestor down to this node (inclusive if keyed).
    pub path: Vec<NodeKey>,
    /// Post-transform axis-aligned bounds in logical surface coordinates.
    pub rect: Rect,
    /// Compounded clockwise rotation (radians) of the node.
    pub rotation: f32,
    /// Active clip rectangle in logical surface coordinates, if clipped by an ancestor.
    pub clip: Option<Rect>,
    pub kind: NodeKind,
    /// Compounded [`SubtreeTransform`] opacity (`0.0..=1.0`).
    pub opacity: f32,
    pub flags: NodeFlags,
}

/// Result of laying out and painting a surface's declarative element tree.
#[derive(Debug)]
pub struct BuiltFrame<M> {
    /// Computed root size in logical px (used for dynamic content-driven surface sizing).
    pub content_size: (f32, f32),
    /// Blur regions requested by `Glass`/`Thick`/`Mica` elements (logical surface px).
    pub blur_rects: Vec<BlurRect>,
    /// Input-capturing regions in logical surface px (for `wl_surface.set_input_region`).
    pub input_rects: Vec<BlurRect>,
    /// Ordered hit targets (back-to-front; hit-testing iterates in reverse).
    pub hits: Vec<HitEntry<M>>,
    /// Semantic snapshot of every laid-out element (back-to-front paint order).
    pub nodes: Vec<NodeInfo>,
}

impl<M> Default for BuiltFrame<M> {
    fn default() -> Self {
        Self {
            content_size: (0.0, 0.0),
            blur_rects: Vec::new(),
            input_rects: Vec::new(),
            hits: Vec::new(),
            nodes: Vec::new(),
        }
    }
}

impl<M> BuiltFrame<M> {
    /// Find the topmost laid-out node matching `key`.
    pub fn node_by_key(&self, key: NodeKey) -> Option<&NodeInfo> {
        self.nodes.iter().rev().find(|n| n.key == Some(key))
    }

    /// Find the topmost laid-out node whose key path ends with `path`.
    ///
    /// A single-element `path` behaves like [`Self::node_by_key`]; multi-element
    /// paths match ancestor→descendant key chains (e.g. `slider/knob`), ignoring
    /// unkeyed containers in between.
    pub fn node_by_path(&self, path: &[NodeKey]) -> Option<&NodeInfo> {
        if path.is_empty() {
            return None;
        }
        self.nodes.iter().rev().find(|n| {
            n.key == path.last().copied()
                && n.path.len() >= path.len()
                && n.path[n.path.len() - path.len()..] == *path
        })
    }

    /// Serialize the laid-out element tree, blur regions, input regions, and
    /// `content_size` to pretty-printed JSON for agent inspection and assertions.
    pub fn tree_json(&self) -> String {
        let fmt_key = |k: NodeKey| format!("0x{:016x}", k.0);
        let rect_val = |r: Rect| {
            serde_json::json!({
                "x": r.x,
                "y": r.y,
                "w": r.w,
                "h": r.h,
            })
        };
        let blur_val = |b: &BlurRect| {
            serde_json::json!({
                "x": b.rect.x,
                "y": b.rect.y,
                "w": b.rect.w,
                "h": b.rect.h,
                "radius": b.radius,
            })
        };
        let nodes: Vec<serde_json::Value> = self
            .nodes
            .iter()
            .map(|n| {
                let kind = match &n.kind {
                    NodeKind::Container => serde_json::json!("container"),
                    NodeKind::Text(s) => serde_json::json!({ "text": s }),
                    NodeKind::Image => serde_json::json!("image"),
                    NodeKind::Polyline => serde_json::json!("polyline"),
                    NodeKind::Path => serde_json::json!("path"),
                };
                serde_json::json!({
                    "key": n.key.map(fmt_key),
                    "path": n.path.iter().copied().map(fmt_key).collect::<Vec<_>>(),
                    "rect": rect_val(n.rect),
                    "clip": n.clip.map(rect_val),
                    "kind": kind,
                    "opacity": n.opacity,
                    "rotation": n.rotation,
                    "flags": {
                        "scrollable": n.flags.scrollable,
                        "focusable": n.flags.focusable,
                        "hoverable": n.flags.hoverable,
                        "input_opaque": n.flags.input_opaque,
                        "blur": n.flags.blur,
                        "captures_input": n.flags.captures_input,
                        "has_shadow": n.flags.has_shadow,
                    }
                })
            })
            .collect();

        let doc = serde_json::json!({
            "content_size": [self.content_size.0, self.content_size.1],
            "blur_rects": self.blur_rects.iter().map(blur_val).collect::<Vec<_>>(),
            "input_rects": self.input_rects.iter().map(blur_val).collect::<Vec<_>>(),
            "nodes": nodes,
        });
        serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Dispatch an [`InputEvent`] against the laid-out hit tree, updating
    /// `interaction` and returning any emitted app messages plus whether a redraw
    /// is required.
    #[allow(clippy::too_many_lines)]
    pub fn dispatch_event(
        &self,
        event: &InputEvent,
        interaction: &mut InteractionState,
    ) -> (Vec<M>, bool) {
        let mut msgs = Vec::new();
        let mut dirty = false;

        match *event {
            InputEvent::PointerMove { x, y } => {
                interaction.pointer_pos = Some((x, y));
                if let Some(sb_key) = interaction.scrollbar_dragging {
                    if let Some(entry) = self
                        .hits
                        .iter()
                        .rev()
                        .find(|e| e.key == Some(sb_key) && e.scrollable)
                    {
                        let next =
                            scrollbar_offset_for_y(entry, y, interaction.scrollbar_grab_offset);
                        if (next - interaction.scroll_offset(sb_key)).abs() > 0.1 {
                            interaction.set_scroll_offset(sb_key, next);
                            dirty = true;
                        }
                    }
                    return (msgs, dirty);
                }
                if let Some(drag_key) = interaction.dragging {
                    if let Some(entry) = self
                        .hits
                        .iter()
                        .rev()
                        .find(|e| e.key == Some(drag_key) && e.on_drag.is_some())
                        && let Some(on_drag) = &entry.on_drag
                    {
                        msgs.push(on_drag(x, y, entry.rect));
                        dirty = true;
                    }
                    return (msgs, dirty);
                }
                let new_hover = self.top_interactive_at(x, y).and_then(|e| e.key);
                if new_hover != interaction.hovered {
                    interaction.hovered = new_hover;
                    dirty = true;
                }
                let new_hovered_keys = self.hovered_keys_at(x, y);
                if new_hovered_keys != interaction.hovered_keys {
                    interaction.hovered_keys = new_hovered_keys;
                    dirty = true;
                }
                let new_scroll_hover = self.top_scrollable_at(x, y).and_then(|e| e.key);
                if new_scroll_hover != interaction.scroll_hovered {
                    interaction.scroll_hovered = new_scroll_hover;
                    dirty = true;
                }
            }
            InputEvent::PointerLeave => {
                interaction.pointer_pos = None;
                if interaction.hovered.is_some() {
                    interaction.hovered = None;
                    dirty = true;
                }
                if !interaction.hovered_keys.is_empty() {
                    interaction.hovered_keys.clear();
                    dirty = true;
                }
                if interaction.scroll_hovered.is_some() {
                    interaction.scroll_hovered = None;
                    dirty = true;
                }
            }
            InputEvent::PointerDown { x, y, .. } => {
                interaction.pointer_pos = Some((x, y));
                if let Some((key, grab_offset, initial_scroll)) =
                    self.scrollbar_hit_at(x, y, interaction)
                {
                    interaction.scrollbar_dragging = Some(key);
                    interaction.scrollbar_grab_offset = grab_offset;
                    interaction.set_scroll_offset(key, initial_scroll);
                    dirty = true;
                    return (msgs, dirty);
                }
                if let Some(entry) = self.top_interactive_at(x, y) {
                    if entry.focusable {
                        interaction.focused = entry.key;
                        dirty = true;
                    }
                    if entry.on_drag.is_some() {
                        interaction.dragging = entry.key;
                        interaction.pressed = entry.key;
                        if let Some(on_drag) = &entry.on_drag {
                            msgs.push(on_drag(x, y, entry.rect));
                        }
                        dirty = true;
                    } else if entry.on_click.is_some() || entry.input_opaque {
                        // `input_opaque` with no handlers still records the
                        // press so a release over a lower interactive element
                        // cannot fire it (scrim-safe modal surfaces).
                        interaction.pressed = entry.key;
                        dirty = true;
                    }
                } else if interaction.focused.is_some() {
                    interaction.focused = None;
                    dirty = true;
                }
            }
            InputEvent::PointerUp { x, y, .. } => {
                let was_sb_dragging = interaction.scrollbar_dragging.take();
                let was_dragging = interaction.dragging.take();
                let was_pressed = interaction.pressed.take();
                if was_sb_dragging.is_some() || was_dragging.is_some() || was_pressed.is_some() {
                    dirty = true;
                }
                if was_sb_dragging.is_none()
                    && was_dragging.is_none()
                    && let Some(entry) = self.top_interactive_at(x, y)
                    && (was_pressed.is_none() || entry.key == was_pressed)
                    && let Some(on_click) = &entry.on_click
                {
                    msgs.push(on_click());
                }
            }
            InputEvent::Scroll { x, y, delta_y } => {
                if let Some(entry) = self.top_scrollable_at(x, y)
                    && let Some(key) = entry.key
                {
                    let max_scroll = (entry.content_height - entry.rect.h).max(0.0);
                    let cur = interaction.scroll_offset(key);
                    let next = (cur + delta_y).clamp(0.0, max_scroll);
                    if (next - cur).abs() > 0.01 {
                        interaction.set_scroll_offset(key, next);
                        dirty = true;
                    }
                }
            }
            InputEvent::KeyDown { caps_lock, .. } => {
                if interaction.caps_lock != caps_lock {
                    interaction.caps_lock = caps_lock;
                    dirty = true;
                }
                // Deliver to focused node first, then fall back to any key handler.
                if let Some(focused) = interaction.focused
                    && let Some(entry) = self
                        .hits
                        .iter()
                        .rev()
                        .find(|e| e.key == Some(focused) && e.on_key.is_some())
                    && let Some(on_key) = &entry.on_key
                    && let Some(m) = on_key(event)
                {
                    msgs.push(m);
                    dirty = true;
                    return (msgs, dirty);
                }
                for entry in self.hits.iter().rev() {
                    if let Some(on_key) = &entry.on_key
                        && let Some(m) = on_key(event)
                    {
                        msgs.push(m);
                        dirty = true;
                        break;
                    }
                }
            }
        }

        (msgs, dirty)
    }

    fn top_interactive_at(&self, x: f32, y: f32) -> Option<&HitEntry<M>> {
        self.hits.iter().rev().find(|e| {
            (e.on_click.is_some() || e.on_drag.is_some() || e.focusable || e.input_opaque)
                && e.contains(x, y)
        })
    }

    /// Topmost scrollable entry under `(x, y)`; an `input_opaque` overlay painted
    /// outside a scroll container blocks wheel events from reaching lower scroll
    /// containers, while `input_opaque` descendants inside a scroll container
    /// still route to their enclosing scroller.
    fn top_scrollable_at(&self, x: f32, y: f32) -> Option<&HitEntry<M>> {
        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if e.scrollable {
                return Some(e);
            }
            if e.input_opaque {
                let anc = e.scroll_ancestor?;
                return self
                    .hits
                    .iter()
                    .rev()
                    .find(|h| h.scrollable && h.key == Some(anc) && h.contains(x, y));
            }
        }
        None
    }

    /// All keyed hit entries under `(x, y)` from topmost down, stopping after
    /// the first `input_opaque` entry so modal overlays shield lower layers.
    fn hovered_keys_at(&self, x: f32, y: f32) -> Vec<NodeKey> {
        let mut keys = Vec::new();
        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if let Some(k) = e.key
                && !keys.contains(&k)
            {
                keys.push(k);
            }
            if e.input_opaque {
                break;
            }
        }
        keys
    }

    /// Hit-test the scrollbar strip of the topmost overflowing scroll container
    /// at `(x, y)`, returning `(key, grab_offset, initial_scroll)`.
    fn scrollbar_hit_at(
        &self,
        x: f32,
        y: f32,
        interaction: &InteractionState,
    ) -> Option<(NodeKey, f32, f32)> {
        let entry = self.top_scrollable_at(x, y)?;
        let key = entry.key?;
        let sb = entry.scrollbar;
        if entry.content_height <= entry.rect.h + 1.0 || sb.width <= 0.0 || sb.color.a <= 0.0 {
            return None;
        }
        let hit_w = sb.width.max(12.0) + sb.margin + 2.0;
        if x < entry.rect.x + entry.rect.w - hit_w {
            return None;
        }
        let (track_h, thumb_h, max_scroll) =
            compute_scrollbar_geometry(entry.rect.h, entry.content_height, sb);
        let cur = interaction.scroll_offset(key);
        let progress = (cur / max_scroll).clamp(0.0, 1.0);
        let thumb_y = entry.rect.y + sb.track_inset + progress * (track_h - thumb_h);
        let (grab_offset, initial_scroll) = if y >= thumb_y && y <= thumb_y + thumb_h {
            (y - thumb_y, cur)
        } else {
            let grab = thumb_h * 0.5;
            (grab, scrollbar_offset_for_y(entry, y, grab))
        };
        Some((key, grab_offset, initial_scroll))
    }
}

pub(super) fn compute_scrollbar_geometry(
    viewport_h: f32,
    content_h: f32,
    sb: ScrollbarStyle,
) -> (f32, f32, f32) {
    let track_h = (viewport_h - sb.track_inset * 2.0).max(8.0);
    let thumb_h = ((viewport_h / content_h) * track_h).clamp(sb.min_thumb.min(track_h), track_h);
    let max_scroll = (content_h - viewport_h).max(1.0);
    (track_h, thumb_h, max_scroll)
}

fn scrollbar_offset_for_y<M>(entry: &HitEntry<M>, y: f32, grab_offset: f32) -> f32 {
    let (track_h, thumb_h, max_scroll) =
        compute_scrollbar_geometry(entry.rect.h, entry.content_height, entry.scrollbar);
    let travel = (track_h - thumb_h).max(1.0);
    let thumb_top = y - (entry.rect.y + entry.scrollbar.track_inset) - grab_offset;
    ((thumb_top / travel).clamp(0.0, 1.0)) * max_scroll
}
