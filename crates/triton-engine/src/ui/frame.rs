//! Laid-out frame: hit targets, semantic node snapshot, and input dispatch.

use super::{
    BlurRect, ClickHandler, DragEvent, DragGestureHandler, DragHandler, DragPhase, HoverHandler,
    InputEvent, InteractionState, KeyHandler, NodeKey, PointerButton, ScrollDelta, ScrollHandler,
    ScrollbarStyle,
};
use crate::style::Rect;

/// A release this close (logical px) to its press still counts as a click on
/// an element with both [`super::Element::on_drag_gesture`] and `on_click`.
const CLICK_SLOP: f32 = 4.0;

// ── laid-out tree & hit testing ──────────────────────────────────────────────

/// One interactive hit target extracted automatically during layout/paint.
pub struct HitEntry<M> {
    pub key: Option<NodeKey>,
    /// Unrotated placed rectangle (logical surface px); see [`Self::rotation`].
    pub rect: Rect,
    /// Clockwise rotation (radians) of `rect` about its center.
    pub rotation: f32,
    pub clip: Option<Rect>,
    /// `false` inside an [`super::Element::input_transparent`] subtree: the
    /// entry keeps its key handlers but the pointer never hits it.
    pub pointer_events: bool,
    pub scrollable: bool,
    pub scrollable_x: bool,
    pub scrollbar: ScrollbarStyle,
    /// Enclosing scrollable container key when this element is painted inside a
    /// `scroll_y()` subtree, so `input_opaque` descendants inside a scroll area
    /// still route wheel scrolling and `scroll_hovered` to their own scroller.
    pub scroll_ancestor: Option<NodeKey>,
    /// Element is opaque to hit-testing: interactive entries painted beneath
    /// it (earlier in the hit list) cannot receive pointer events.
    pub input_opaque: bool,
    pub content_height: f32,
    pub content_width: f32,
    pub focusable: bool,
    pub hoverable: bool,
    pub on_click: Option<ClickHandler<M>>,
    pub on_secondary_click: Option<ClickHandler<M>>,
    pub on_middle_click: Option<ClickHandler<M>>,
    pub on_drag: Option<DragHandler<M>>,
    pub on_drag_gesture: Option<DragGestureHandler<M>>,
    pub on_key: Option<KeyHandler<M>>,
    pub on_surface_key: Option<KeyHandler<M>>,
    pub on_hover: Option<HoverHandler<M>>,
    pub on_scroll: Option<ScrollHandler<M>>,
}

impl<M> HitEntry<M> {
    /// Whether `(x, y)` lies inside this entry's (possibly rotated) rect and
    /// its clip.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        if !self.pointer_events {
            return false;
        }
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

impl<M> HitEntry<M> {
    fn is_draggable(&self) -> bool {
        self.on_drag.is_some() || self.on_drag_gesture.is_some()
    }

    /// Takes part in the primary-button press / hover / focus hit test.
    fn is_interactive(&self) -> bool {
        self.on_click.is_some()
            || self.on_secondary_click.is_some()
            || self.on_middle_click.is_some()
            || self.is_draggable()
            || self.focusable
            || self.input_opaque
    }

    fn handles(&self, button: PointerButton) -> bool {
        match button {
            PointerButton::Primary => self.on_click.is_some() || self.is_draggable(),
            PointerButton::Secondary => self.on_secondary_click.is_some(),
            PointerButton::Middle => self.on_middle_click.is_some(),
            PointerButton::Other(_) => false,
        }
    }

    fn click_handler(&self, button: PointerButton) -> Option<&ClickHandler<M>> {
        match button {
            PointerButton::Primary => self.on_click.as_ref(),
            PointerButton::Secondary => self.on_secondary_click.as_ref(),
            PointerButton::Middle => self.on_middle_click.as_ref(),
            PointerButton::Other(_) => None,
        }
    }

    fn max_scroll_y(&self) -> f32 {
        (self.content_height - self.rect.h).max(0.0)
    }

    fn max_scroll_x(&self) -> f32 {
        (self.content_width - self.rect.w).max(0.0)
    }
}

/// A scroll offset the paint pass changed (see
/// [`InteractionState::request_scroll_into_view`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollUpdate {
    /// The scroll container.
    pub container: NodeKey,
    /// `true` for a `scroll_x()` offset.
    pub horizontal: bool,
    pub offset: f32,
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
pub struct NodeFlags {
    pub scrollable: bool,
    pub scrollable_x: bool,
    pub focusable: bool,
    pub hoverable: bool,
    pub input_opaque: bool,
    pub blur: bool,
    pub captures_input: bool,
    pub has_shadow: bool,
    pub text_truncated: bool,
}

/// Semantic snapshot of one laid-out element, recorded during [`super::LayoutTree::layout_and_paint`].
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
    /// Compounded [`crate::SubtreeTransform`] opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Optional widget-supplied semantic role (e.g. `"chip-tag"`, `"button"`).
    pub role: Option<&'static str>,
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
    /// Scroll offsets this paint moved to bring requested elements into view.
    /// Already used for this frame; [`Self::commit_scroll`] stores them.
    pub scroll_updates: Vec<ScrollUpdate>,
    /// Requested elements inside a fully transparent subtree, which was not
    /// painted: their requests wait for a frame that shows them.
    pub scroll_deferred: Vec<NodeKey>,
    /// Where a text field's caret was drawn (logical surface px): a field
    /// has focus and takes typing, so an input method may pop up there.
    pub caret: Option<Rect>,
}

impl<M> Default for BuiltFrame<M> {
    fn default() -> Self {
        Self {
            content_size: (0.0, 0.0),
            blur_rects: Vec::new(),
            input_rects: Vec::new(),
            hits: Vec::new(),
            nodes: Vec::new(),
            scroll_updates: Vec::new(),
            scroll_deferred: Vec::new(),
            caret: None,
        }
    }
}

impl<M> BuiltFrame<M> {
    /// Store the offsets this paint resolved for
    /// [`InteractionState::request_scroll_into_view`] and clear the requests,
    /// except those in [`Self::scroll_deferred`].
    /// Returns whether any offset changed.
    pub fn commit_scroll(&self, interaction: &mut InteractionState) -> bool {
        interaction
            .scroll_into_view
            .retain(|(key, _)| self.scroll_deferred.contains(key));
        let mut changed = false;
        for u in &self.scroll_updates {
            let cur = if u.horizontal {
                interaction.scroll_offset_x(u.container)
            } else {
                interaction.scroll_offset(u.container)
            };
            if (cur - u.offset).abs() > 0.01 {
                changed = true;
            }
            if u.horizontal {
                interaction.set_scroll_offset_x(u.container, u.offset);
            } else {
                interaction.set_scroll_offset(u.container, u.offset);
            }
        }
        changed
    }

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
                "radii": b.radii,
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
                        "scrollable_x": n.flags.scrollable_x,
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
                    if let Some(entry) = self.drag_entry(drag_key) {
                        if let Some(on_drag) = &entry.on_drag {
                            msgs.push(on_drag(x, y, entry.rect));
                        }
                        if let Some(on_gesture) = &entry.on_drag_gesture
                            && let Some(m) = on_gesture(DragEvent {
                                phase: DragPhase::Move,
                                origin: interaction.drag_origin.unwrap_or((x, y)),
                                pos: (x, y),
                                rect: entry.rect,
                            })
                        {
                            msgs.push(m);
                        }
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
                    self.emit_hover_changes(
                        &interaction.hovered_keys,
                        &new_hovered_keys,
                        &mut msgs,
                    );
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
                let last = interaction.pointer_pos.take();
                if interaction.scrollbar_dragging.take().is_some() {
                    interaction.pressed_button = None;
                    dirty = true;
                }
                if let Some(drag_key) = interaction.dragging.take() {
                    interaction.pressed = None;
                    interaction.pressed_button = None;
                    let origin = interaction.drag_origin.take();
                    if let Some(entry) = self.drag_entry(drag_key)
                        && let Some(on_gesture) = &entry.on_drag_gesture
                    {
                        let origin = origin.or(last).unwrap_or_default();
                        if let Some(m) = on_gesture(DragEvent {
                            phase: DragPhase::Cancel,
                            origin,
                            pos: last.unwrap_or(origin),
                            rect: entry.rect,
                        }) {
                            msgs.push(m);
                        }
                    }
                    dirty = true;
                }
                if interaction.hovered.is_some() {
                    interaction.hovered = None;
                    dirty = true;
                }
                if !interaction.hovered_keys.is_empty() {
                    self.emit_hover_changes(&interaction.hovered_keys, &[], &mut msgs);
                    interaction.hovered_keys.clear();
                    dirty = true;
                }
                if interaction.scroll_hovered.is_some() {
                    interaction.scroll_hovered = None;
                    dirty = true;
                }
            }
            InputEvent::PointerDown { x, y, button } => {
                let button = PointerButton::from_code(button);
                interaction.pointer_pos = Some((x, y));
                if button == PointerButton::Primary
                    && let Some((key, grab_offset, initial_scroll)) =
                        self.scrollbar_hit_at(x, y, interaction)
                {
                    interaction.scrollbar_dragging = Some(key);
                    interaction.scrollbar_grab_offset = grab_offset;
                    interaction.set_scroll_offset(key, initial_scroll);
                    interaction.pressed_button = Some(button);
                    dirty = true;
                    return (msgs, dirty);
                }
                let top = self.top_interactive_at(x, y);
                if let Some(entry) = top {
                    if entry.focusable && interaction.focused != entry.key {
                        interaction.focused = entry.key;
                        dirty = true;
                    }
                } else if interaction.focused.is_some() {
                    interaction.focused = None;
                    dirty = true;
                }
                let Some(entry) = self.top_handler_at(x, y, button) else {
                    return (msgs, dirty);
                };
                interaction.pressed_button = Some(button);
                if button == PointerButton::Primary && entry.is_draggable() {
                    interaction.dragging = entry.key;
                    interaction.pressed = entry.key;
                    interaction.drag_origin = Some((x, y));
                    if let Some(on_drag) = &entry.on_drag {
                        msgs.push(on_drag(x, y, entry.rect));
                    }
                    if let Some(on_gesture) = &entry.on_drag_gesture
                        && let Some(m) = on_gesture(DragEvent {
                            phase: DragPhase::Start,
                            origin: (x, y),
                            pos: (x, y),
                            rect: entry.rect,
                        })
                    {
                        msgs.push(m);
                    }
                    dirty = true;
                } else {
                    // `input_opaque` with no handlers still records the press
                    // so a release over a lower interactive element cannot
                    // fire it (scrim-safe modal surfaces).
                    interaction.pressed = entry.key;
                    dirty = true;
                }
            }
            InputEvent::PointerUp { x, y, button } => {
                let button = PointerButton::from_code(button);
                let pressed_button = interaction.pressed_button.take();
                if pressed_button.is_some_and(|b| b != button) {
                    // Another button let go mid-press: keep the press alive.
                    interaction.pressed_button = pressed_button;
                    return (msgs, dirty);
                }
                let was_sb_dragging = interaction.scrollbar_dragging.take();
                let was_dragging = interaction.dragging.take();
                let was_pressed = interaction.pressed.take();
                let origin = interaction.drag_origin.take();
                if was_sb_dragging.is_some() || was_dragging.is_some() || was_pressed.is_some() {
                    dirty = true;
                }
                if was_sb_dragging.is_some() {
                    return (msgs, dirty);
                }
                if let Some(drag_key) = was_dragging {
                    if let Some(entry) = self.drag_entry(drag_key)
                        && let Some(on_gesture) = &entry.on_drag_gesture
                    {
                        let origin = origin.unwrap_or((x, y));
                        if let Some(m) = on_gesture(DragEvent {
                            phase: DragPhase::End,
                            origin,
                            pos: (x, y),
                            rect: entry.rect,
                        }) {
                            msgs.push(m);
                        }
                        let moved = (x - origin.0).hypot(y - origin.1);
                        if moved <= CLICK_SLOP
                            && entry.contains(x, y)
                            && let Some(on_click) = &entry.on_click
                        {
                            msgs.push(on_click.call());
                        }
                    }
                    return (msgs, dirty);
                }
                if let Some(entry) = self.top_handler_at(x, y, button)
                    && (was_pressed.is_none() || entry.key == was_pressed)
                    && let Some(on_click) = entry.click_handler(button)
                {
                    msgs.push(on_click.call());
                }
            }
            InputEvent::Scroll { x, y, delta_y } => {
                return self.route_scroll(
                    x,
                    y,
                    ScrollDelta {
                        dx: 0.0,
                        dy: delta_y,
                    },
                    interaction,
                );
            }
            InputEvent::ScrollX { x, y, delta_x } => {
                return self.route_scroll(
                    x,
                    y,
                    ScrollDelta {
                        dx: delta_x,
                        dy: 0.0,
                    },
                    interaction,
                );
            }
            InputEvent::KeyDown { modifiers, .. } => {
                if interaction.caps_lock != modifiers.caps_lock {
                    interaction.caps_lock = modifiers.caps_lock;
                    dirty = true;
                }
                interaction.modifiers = modifiers;
                if let Some(m) = self.route_key(event, interaction) {
                    msgs.push(m);
                    dirty = true;
                }
            }
            InputEvent::KeyUp { modifiers, .. } => {
                interaction.modifiers = modifiers;
                if let Some(m) = self.route_key(event, interaction) {
                    msgs.push(m);
                    dirty = true;
                }
            }
        }

        (msgs, dirty)
    }

    /// Focused `on_key`, then the topmost `on_surface_key` handlers, then the
    /// remaining `on_key` handlers from the top of the paint order.
    fn route_key(&self, event: &InputEvent, interaction: &InteractionState) -> Option<M> {
        let focused = interaction.focused.and_then(|focused| {
            self.hits
                .iter()
                .rev()
                .find(|e| e.key == Some(focused) && e.on_key.is_some())
        });
        if let Some(entry) = focused
            && let Some(on_key) = &entry.on_key
            && let Some(m) = on_key(event)
        {
            return Some(m);
        }
        for entry in self.hits.iter().rev() {
            if let Some(on_key) = &entry.on_surface_key
                && let Some(m) = on_key(event)
            {
                return Some(m);
            }
        }
        for entry in self.hits.iter().rev() {
            if focused.is_some_and(|f| std::ptr::eq(f, entry)) {
                continue;
            }
            if let Some(on_key) = &entry.on_key
                && let Some(m) = on_key(event)
            {
                return Some(m);
            }
        }
        None
    }

    /// Offer a wheel step to the topmost `on_scroll` handler or scroll
    /// container under the pointer that wants it.
    fn route_scroll(
        &self,
        x: f32,
        y: f32,
        delta: ScrollDelta,
        interaction: &mut InteractionState,
    ) -> (Vec<M>, bool) {
        let mut barrier_scroller: Option<NodeKey> = None;
        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if let Some(anc) = barrier_scroller {
                // Below an `input_opaque` overlay only its own scroller is reachable.
                if e.key != Some(anc) || !(e.scrollable || e.scrollable_x) {
                    continue;
                }
            }
            if let Some(on_scroll) = &e.on_scroll
                && let Some(m) = on_scroll(delta)
            {
                return (vec![m], true);
            }
            if (e.scrollable || e.scrollable_x)
                && let Some(key) = e.key
            {
                return (Vec::new(), scroll_container(e, key, delta, interaction));
            }
            if e.input_opaque && barrier_scroller.is_none() {
                match e.scroll_ancestor {
                    Some(anc) => barrier_scroller = Some(anc),
                    None => break,
                }
            }
        }
        (Vec::new(), false)
    }

    /// Hover enter/leave messages for keyed `on_hover` elements.
    fn emit_hover_changes(&self, old: &[NodeKey], new: &[NodeKey], msgs: &mut Vec<M>) {
        let handler = |key: NodeKey| {
            self.hits
                .iter()
                .rev()
                .find(|e| e.key == Some(key) && e.on_hover.is_some())
                .and_then(|e| e.on_hover.as_ref())
        };
        for &k in old.iter().filter(|k| !new.contains(k)) {
            if let Some(f) = handler(k) {
                msgs.push(f(false));
            }
        }
        for &k in new.iter().filter(|k| !old.contains(k)) {
            if let Some(f) = handler(k) {
                msgs.push(f(true));
            }
        }
    }

    fn drag_entry(&self, key: NodeKey) -> Option<&HitEntry<M>> {
        self.hits
            .iter()
            .rev()
            .find(|e| e.key == Some(key) && e.is_draggable())
    }

    fn top_interactive_at(&self, x: f32, y: f32) -> Option<&HitEntry<M>> {
        self.hits
            .iter()
            .rev()
            .find(|e| e.is_interactive() && e.contains(x, y))
    }

    /// Topmost entry under `(x, y)` that handles `button`, stopping at an
    /// `input_opaque` barrier (which itself counts, so a press on a modal card
    /// is recorded and cannot release onto the scrim below) and, for the
    /// primary button, at a focusable element such as a text field.
    fn top_handler_at(&self, x: f32, y: f32, button: PointerButton) -> Option<&HitEntry<M>> {
        self.hits
            .iter()
            .rev()
            .find(|e| {
                (e.handles(button)
                    || e.input_opaque
                    || (button == PointerButton::Primary && e.focusable))
                    && e.contains(x, y)
            })
            .filter(|e| e.handles(button) || e.input_opaque)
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
            if e.scrollable || e.scrollable_x {
                return Some(e);
            }
            if e.input_opaque {
                let anc = e.scroll_ancestor?;
                return self.hits.iter().rev().find(|h| {
                    (h.scrollable || h.scrollable_x) && h.key == Some(anc) && h.contains(x, y)
                });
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
        if !entry.scrollable {
            return None;
        }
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

/// Apply `delta` to scroll container `e`. A vertical wheel step moves a
/// horizontal-only container sideways. Returns whether the offset changed.
fn scroll_container<M>(
    e: &HitEntry<M>,
    key: NodeKey,
    delta: ScrollDelta,
    interaction: &mut InteractionState,
) -> bool {
    let (dx, dy) = if e.scrollable {
        (delta.dx, delta.dy)
    } else {
        (delta.dx + delta.dy, 0.0)
    };
    let mut changed = false;
    if e.scrollable && dy != 0.0 {
        let cur = interaction.scroll_offset(key);
        let next = (cur + dy).clamp(0.0, e.max_scroll_y());
        if (next - cur).abs() > 0.01 {
            interaction.set_scroll_offset(key, next);
            changed = true;
        }
    }
    if e.scrollable_x && dx != 0.0 {
        let cur = interaction.scroll_offset_x(key);
        let next = (cur + dx).clamp(0.0, e.max_scroll_x());
        if (next - cur).abs() > 0.01 {
            interaction.set_scroll_offset_x(key, next);
            changed = true;
        }
    }
    changed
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
