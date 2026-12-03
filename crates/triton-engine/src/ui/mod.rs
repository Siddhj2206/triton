//! Declarative UI node tree, Taffy layout solver, and automatic interaction/hit-testing.
//!
//! Shell authors build UI in 100% safe Rust using [`col`], [`row`], [`box_`],
//! [`text`], [`icon`], and widgets in `triton-kit`. No manual `HitRect`
//! tables, no raw coordinates, no GL calls.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

mod element;
mod frame;
mod input;
mod interaction;
mod layout;
mod paint;

pub use element::{
    BlurRect, ClickHandler, DragGestureHandler, DragHandler, Element, ElementContent, Handlers,
    HoverHandler, KeyHandler, PathContent, ScrollHandler, ScrollbarStyle, TextAlign, TextOverflow,
    VisualStyle, box_, col, icon, image, path, polyline, row, text,
};
pub use frame::{BuiltFrame, HitEntry, NodeFlags, NodeInfo, NodeKind, ScrollUpdate};
pub use input::{
    Chord, DragEvent, DragPhase, InputEvent, Key, Modifiers, PointerButton, ScrollDelta,
};
pub use interaction::{InteractionState, ScrollAlign};
pub use layout::{LayoutTree, layout_and_paint, measure_tree};

/// Stable widget identity used for hover, press, drag, focus, and scroll state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeKey(pub u64);

impl NodeKey {
    pub fn named(s: &str) -> Self {
        let mut h = DefaultHasher::new();
        s.hash(&mut h);
        Self(h.finish())
    }

    pub fn from_pair(prefix: &str, index: usize) -> Self {
        let mut h = DefaultHasher::new();
        prefix.hash(&mut h);
        index.hash(&mut h);
        Self(h.finish())
    }

    /// A key for one part of this node, such as an animated value it owns.
    pub fn child(self, part: impl Hash) -> Self {
        let mut h = DefaultHasher::new();
        self.0.hash(&mut h);
        part.hash(&mut h);
        Self(h.finish())
    }
}

impl From<&str> for NodeKey {
    fn from(s: &str) -> Self {
        Self::named(s)
    }
}

impl From<&String> for NodeKey {
    fn from(s: &String) -> Self {
        Self::named(s)
    }
}

impl From<String> for NodeKey {
    fn from(s: String) -> Self {
        Self::named(&s)
    }
}

/// `("row", index)` keys an item of a list, same as [`NodeKey::from_pair`].
impl From<(&str, usize)> for NodeKey {
    fn from((prefix, index): (&str, usize)) -> Self {
        Self::from_pair(prefix, index)
    }
}

impl From<u64> for NodeKey {
    fn from(v: u64) -> Self {
        Self(v)
    }
}
