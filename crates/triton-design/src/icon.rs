//! Icons: Phosphor (ADR 0009), outlined or filled.
//!
//! cosmic-text picks a face by family and weight alone, so each drawing is a font
//! of its own: "Triton Symbols" (Phosphor Regular), "Triton Symbols Bold" and
//! "Triton Symbols Filled", built by `mise run fonts`. Draw an icon as one
//! character, [`Icon::codepoint`], using [`IconStyle::family`] at weight 500.

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// Outlined is the default. Filled marks selection or an active state
/// (an on toggle, the current page, a muted mic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IconStyle {
    #[default]
    Outlined,
    Filled,
}

impl Icon {
    /// Glyphs that are drawn filled even at rest: outlined transport glyphs
    /// (play, pause, skip) read as hollow boxes.
    pub const fn prefers_filled(self) -> bool {
        matches!(
            self,
            Icon::Pause | Icon::PlayArrow | Icon::SkipNext | Icon::SkipPrevious
        )
    }
}

/// Outlines smaller than this are drawn bold, or they thin away.
const BOLD_UNDER: f32 = 20.0;

impl IconStyle {
    /// The font to draw an icon `size` high with.
    pub const fn family(self, size: f32) -> &'static str {
        match self {
            IconStyle::Outlined if size < BOLD_UNDER => "Triton Symbols Bold",
            IconStyle::Outlined => "Triton Symbols",
            IconStyle::Filled => "Triton Symbols Filled",
        }
    }
}
