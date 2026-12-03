//! The per-surface interaction state the runtime keeps between frames.

use std::collections::HashMap;

use super::{Modifiers, NodeKey, PointerButton};

/// Where a scroll container puts an element it brings into view (see
/// [`InteractionState::request_scroll_into_view_aligned`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollAlign {
    /// Move by the least amount that shows the element, padding included;
    /// no motion when it is already visible.
    #[default]
    Nearest,
    /// Put the element's centre at the viewport's centre, as far as the
    /// content allows.
    Center,
}

/// Persistent per-surface interaction state owned by the engine runtime.
#[derive(Debug, Default)]
pub struct InteractionState {
    pub hovered: Option<NodeKey>,
    /// Keyed elements under the pointer from topmost downward, stopping at any
    /// `input_opaque` barrier. Lets containers (e.g. hover-pausing toasts or
    /// menus) detect pointer presence even over interactive children.
    pub hovered_keys: Vec<NodeKey>,
    pub pressed: Option<NodeKey>,
    pub dragging: Option<NodeKey>,
    /// Active scrollbar thumb drag target, if the user is dragging a scroll
    /// container's scrollbar directly.
    pub scrollbar_dragging: Option<NodeKey>,
    pub scrollbar_grab_offset: f32,
    pub focused: Option<NodeKey>,
    /// The topmost scroll container under the pointer, if any. Unlike
    /// [`Self::hovered`] this also tracks non-interactive children, so it is
    /// always set while the pointer is anywhere over a scroll viewport.
    pub scroll_hovered: Option<NodeKey>,
    pub scroll_offsets: HashMap<NodeKey, f32>,
    /// Horizontal offsets of `scroll_x()` containers.
    pub scroll_offsets_x: HashMap<NodeKey, f32>,
    pub pointer_pos: Option<(f32, f32)>,
    /// Live keyboard Caps Lock latch state (synced from Wayland modifiers and
    /// [`InputEvent::KeyDown`]).
    pub caps_lock: bool,
    /// Modifiers held right now, kept live from the seat (including the state
    /// when the surface took the keyboard).
    pub modifiers: Modifiers,
    /// Button of the press in progress, if any.
    pub pressed_button: Option<PointerButton>,
    /// Where the drag in progress began (see [`DragEvent::origin`]).
    pub drag_origin: Option<(f32, f32)>,
    /// Elements to bring into view on the next paint (see
    /// [`InteractionState::request_scroll_into_view`]). Cleared once resolved.
    pub scroll_into_view: Vec<(NodeKey, ScrollAlign)>,
}

impl InteractionState {
    pub fn is_hovered(&self, key: NodeKey) -> bool {
        self.hovered == Some(key)
    }

    /// Whether the pointer is anywhere within `key` (including over interactive
    /// descendants), respecting `input_opaque` barriers above it.
    pub fn is_hovered_within(&self, key: NodeKey) -> bool {
        self.hovered_keys.contains(&key)
    }

    /// Whether the pointer is anywhere over the scroll viewport of `key`,
    /// including over interactive children inside it.
    pub fn is_scroll_hovered(&self, key: NodeKey) -> bool {
        self.scroll_hovered == Some(key)
    }

    pub fn is_pressed(&self, key: NodeKey) -> bool {
        self.pressed == Some(key)
    }

    pub fn is_dragging(&self, key: NodeKey) -> bool {
        self.dragging == Some(key)
    }

    pub fn is_scrollbar_dragging(&self, key: NodeKey) -> bool {
        self.scrollbar_dragging == Some(key)
    }

    pub fn is_focused(&self, key: NodeKey) -> bool {
        self.focused == Some(key)
    }

    pub fn caps_lock(&self) -> bool {
        self.caps_lock
    }

    pub fn scroll_offset(&self, key: NodeKey) -> f32 {
        self.scroll_offsets.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset(&mut self, key: NodeKey, offset: f32) {
        self.scroll_offsets.insert(key, offset.max(0.0));
    }

    pub fn scroll_offset_x(&self, key: NodeKey) -> f32 {
        self.scroll_offsets_x.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset_x(&mut self, key: NodeKey, offset: f32) {
        self.scroll_offsets_x.insert(key, offset.max(0.0));
    }

    /// Ask the next paint to scroll every scroll container enclosing the
    /// element keyed `key` just far enough that it is fully visible (nearest
    /// edge; no motion when it already is). Requests for keys not in the next
    /// frame are dropped.
    pub fn request_scroll_into_view(&mut self, key: NodeKey) {
        self.request_scroll_into_view_aligned(key, ScrollAlign::Nearest);
    }

    /// Like [`Self::request_scroll_into_view`], with a choice of where the
    /// element lands. [`ScrollAlign::Center`] moves even when the element is
    /// already visible. A later request for the same key replaces its alignment.
    pub fn request_scroll_into_view_aligned(&mut self, key: NodeKey, align: ScrollAlign) {
        if let Some(entry) = self.scroll_into_view.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = align;
        } else {
            self.scroll_into_view.push((key, align));
        }
    }

    /// Modifiers held right now.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }
}
