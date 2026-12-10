//! Reusable Material 3 Futura frame-geometry audit checkers.
//!
//! Operates directly on a laid-out [`BuiltFrame`] using the single-source
//! thresholds from [`triton_design::audit`]. Shared by widget tests
//! (`triton-kit`) and shell-wide surface audits (`triton`).

#![forbid(unsafe_code)]

use std::fmt;

use triton_design::audit as rules;

use crate::ui::{BuiltFrame, NodeInfo, NodeKind};

/// A single design-system violation found in a laid-out [`BuiltFrame`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Short machine-friendly rule name (e.g. `"bounds"`, `"hit-target"`).
    pub rule: &'static str,
    /// Human-readable explanation with coordinates/counts for fast fixing.
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.rule, self.message)
    }
}

/// Checks that every node has finite, non-negative bounds and that unclipped
/// nodes do not overflow past `viewport_w` on the right.
pub fn check_bounds<M>(frame: &BuiltFrame<M>, viewport_w: f32) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in &frame.nodes {
        let r = node.rect;
        if !(r.x.is_finite()
            && r.y.is_finite()
            && r.w.is_finite()
            && r.h.is_finite()
            && r.w >= 0.0
            && r.h >= 0.0)
        {
            out.push(Violation {
                rule: "bounds",
                message: format!("degenerate rect {r:?} on {:?}", node.key),
            });
            continue;
        }
        if node.clip.is_none() && r.w > 0.0 && r.x + r.w > viewport_w + 1.0 {
            out.push(Violation {
                rule: "overflow",
                message: format!(
                    "unclipped node {:?} overflows viewport right ({:.1} > {viewport_w:.1})",
                    node.key,
                    r.x + r.w
                ),
            });
        }
    }
    out
}

/// Checks that keyed interactive controls meet minimum pointer hit-target
/// ergonomics (`MIN_HIT_LONG_EDGE` × `MIN_HIT_SHORT_EDGE`).
pub fn check_hit_targets<M>(frame: &BuiltFrame<M>) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in &frame.nodes {
        let r = node.rect;
        if node.key.is_some()
            && (node.flags.hoverable || node.flags.captures_input)
            && r.w > 0.0
            && r.h > 0.0
        {
            let long_edge = r.w.max(r.h);
            let short_edge = r.w.min(r.h);
            // Screen-edge reveal hotzones (e.g. 1920x8 autohide strip) are
            // monitor edges, not pointer buttons.
            if long_edge >= 400.0 && long_edge >= 20.0 * short_edge {
                continue;
            }
            if long_edge < rules::MIN_HIT_LONG_EDGE || short_edge < rules::MIN_HIT_SHORT_EDGE {
                out.push(Violation {
                    rule: "hit-target",
                    message: format!(
                        "interactive node {:?} has cramped hit box {:.1}x{:.1} \
                         (need >= {:.0}x{:.0})",
                        node.key,
                        r.w,
                        r.h,
                        rules::MIN_HIT_LONG_EDGE,
                        rules::MIN_HIT_SHORT_EDGE
                    ),
                });
            }
        }
    }
    out
}

/// Checks that every connected button group (`segmented`) has at most
/// `MAX_SEGMENTED_OPTIONS` cells and each cell is at least `MIN_SEGMENT_WIDTH`
/// wide.
pub fn check_segmented_groups<M>(frame: &BuiltFrame<M>) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in &frame.nodes {
        let Some(group_key) = node.key else {
            continue;
        };
        let first = group_key.child(("seg cell", 0usize));
        if !frame.nodes.iter().any(|c| c.key == Some(first)) {
            continue;
        }
        let mut count = 0usize;
        while let Some(cell) = frame
            .nodes
            .iter()
            .find(|c| c.key == Some(group_key.child(("seg cell", count))))
        {
            if cell.rect.w > 0.0 && cell.rect.w < rules::MIN_SEGMENT_WIDTH {
                out.push(Violation {
                    rule: "segmented-width",
                    message: format!(
                        "cramped segmented cell ({:.1}px < {:.0}px) in {group_key:?}",
                        cell.rect.w,
                        rules::MIN_SEGMENT_WIDTH
                    ),
                });
            }
            count += 1;
        }
        if count > rules::MAX_SEGMENTED_OPTIONS {
            out.push(Violation {
                rule: "segmented-count",
                message: format!(
                    "{count}-segment connected button group ({group_key:?}) exceeds max {}; \
                     use a dropdown or stepped slider for {}+ options",
                    rules::MAX_SEGMENTED_OPTIONS,
                    rules::MAX_SEGMENTED_OPTIONS + 1
                ),
            });
        }
    }
    out
}

/// Checks for loose horizontal rows of adjacent interactive selection chips
/// (tagged with semantic role `"chip-tag"` or `"chip-filter"`) that should be
/// a connected button group (`segmented`) or dropdown instead.
///
/// - `>= 2` adjacent `"chip-tag"` chips are always flagged.
/// - `>= 3` adjacent `"chip-filter"` chips are flagged (2 independent filter
///   toggles like Tree + All users are allowed).
pub fn check_loose_chip_rows<M>(frame: &BuiltFrame<M>) -> Vec<Violation> {
    let mut chips: Vec<&NodeInfo> = frame
        .nodes
        .iter()
        .filter(|n| {
            (n.flags.hoverable || n.flags.captures_input)
                && matches!(n.role, Some("chip-tag" | "chip-filter"))
                && n.rect.w > 0.0
                && n.rect.h > 0.0
        })
        .collect();
    chips.sort_by(|a, b| {
        a.rect
            .y
            .total_cmp(&b.rect.y)
            .then_with(|| a.rect.x.total_cmp(&b.rect.x))
    });

    let mut out = Vec::new();
    let mut i = 0;
    while i < chips.len() {
        let mut j = i + 1;
        while j < chips.len() {
            let prev = chips[j - 1];
            let curr = chips[j];
            let same_row = (curr.rect.y - prev.rect.y).abs() <= 2.0;
            let gap = curr.rect.x - (prev.rect.x + prev.rect.w);
            if same_row && (-1.0..=rules::CHIP_RUN_MAX_GAP).contains(&gap) {
                j += 1;
            } else {
                break;
            }
        }
        let run = &chips[i..j];
        let any_tag = run.iter().any(|n| n.role == Some("chip-tag"));
        let min_run = if any_tag { 2 } else { 3 };
        if run.len() >= min_run {
            out.push(Violation {
                rule: "loose-chips",
                message: format!(
                    "loose horizontal row of {} interactive chips at y={:.1} — \
                     use a connected button group (`segmented`, <=5) or dropdown (6+)",
                    run.len(),
                    chips[i].rect.y
                ),
            });
        }
        i = j;
    }
    out
}

/// Checks for long text (`>= UNWRAPPED_TEXT_MIN_CHARS`) rendered on a single
/// line inside a tall clipped container (e.g. a preview stage or card body
/// missing `.text_wrap()`).
pub fn check_unwrapped_long_text<M>(frame: &BuiltFrame<M>) -> Vec<Violation> {
    let mut out = Vec::new();
    for node in &frame.nodes {
        let NodeKind::Text(s) = &node.kind else {
            continue;
        };
        if node.flags.text_truncated {
            continue;
        }
        let char_len = s.chars().count();
        if char_len < rules::UNWRAPPED_TEXT_MIN_CHARS {
            continue;
        }
        let Some(clip) = node.clip else {
            continue;
        };
        let tall_container =
            clip.h >= rules::TALL_CONTAINER_MIN_HEIGHT && clip.w >= rules::TALL_CONTAINER_MIN_WIDTH;
        let single_line = node.rect.h > 0.0 && node.rect.h <= rules::SINGLE_LINE_MAX_HEIGHT;
        if tall_container && single_line {
            let preview: String = s.chars().take(48).collect();
            out.push(Violation {
                rule: "text-wrap",
                message: format!(
                    "long text ({char_len} chars, {preview:?}…) is single-line ({:.1}x{:.1}) \
                     inside a tall container ({:.1}x{:.1}) — missing `.text_wrap()`",
                    node.rect.w, node.rect.h, clip.w, clip.h
                ),
            });
        }
    }
    out
}

/// Checks that no two visible text nodes in the same clip context overlap by
/// more than [`rules::TEXT_OVERLAP_MIN_PX`] in both X and Y.
pub fn check_text_overlap<M>(frame: &BuiltFrame<M>) -> Vec<Violation> {
    let visible: Vec<(&NodeInfo, &str)> = frame
        .nodes
        .iter()
        .filter_map(|n| {
            let NodeKind::Text(s) = &n.kind else {
                return None;
            };
            if n.opacity <= 0.0 || s.trim().is_empty() || n.rect.w <= 0.0 || n.rect.h <= 0.0 {
                return None;
            }
            if let Some(c) = n.clip {
                let ix = (n.rect.x + n.rect.w).min(c.x + c.w) - n.rect.x.max(c.x);
                let iy = (n.rect.y + n.rect.h).min(c.y + c.h) - n.rect.y.max(c.y);
                if ix <= 0.0 || iy <= 0.0 {
                    return None;
                }
            }
            Some((n, s.as_str()))
        })
        .collect();

    let mut out = Vec::new();
    for i in 0..visible.len() {
        let (a, sa) = visible[i];
        for &(b, sb) in &visible[i + 1..] {
            if a.clip != b.clip {
                continue;
            }
            let ox = (a.rect.x + a.rect.w).min(b.rect.x + b.rect.w) - a.rect.x.max(b.rect.x);
            let oy = (a.rect.y + a.rect.h).min(b.rect.y + b.rect.h) - a.rect.y.max(b.rect.y);
            if ox >= rules::TEXT_OVERLAP_MIN_PX && oy >= rules::TEXT_OVERLAP_MIN_PX {
                let pa: String = sa.chars().take(28).collect();
                let pb: String = sb.chars().take(28).collect();
                out.push(Violation {
                    rule: "text-overlap",
                    message: format!(
                        "text {pa:?} ({:.1},{:.1} {:.1}x{:.1}) overlaps {pb:?} ({:.1},{:.1} {:.1}x{:.1}) by {:.1}x{:.1}px",
                        a.rect.x, a.rect.y, a.rect.w, a.rect.h,
                        b.rect.x, b.rect.y, b.rect.w, b.rect.h,
                        ox, oy
                    ),
                });
            }
        }
    }
    out
}

/// Run the full Material 3 Futura frame audit suite on `frame`.
pub fn check_all<M>(frame: &BuiltFrame<M>, viewport_w: f32) -> Vec<Violation> {
    let mut out = check_bounds(frame, viewport_w);
    out.extend(check_hit_targets(frame));
    out.extend(check_segmented_groups(frame));
    out.extend(check_loose_chip_rows(frame));
    out.extend(check_unwrapped_long_text(frame));
    out.extend(check_text_overlap(frame));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Rect;
    use crate::ui::NodeFlags;

    fn text_node(label: &str, rect: Rect) -> NodeInfo {
        NodeInfo {
            key: None,
            path: Vec::new(),
            kind: NodeKind::Text(label.to_owned()),
            rect,
            rotation: 0.0,
            clip: None,
            opacity: 1.0,
            role: None,
            flags: NodeFlags::default(),
        }
    }

    #[test]
    fn text_overlap_flags_colliding_labels_and_allows_adjacent() {
        let frame: BuiltFrame<()> = BuiltFrame {
            nodes: vec![
                text_node("Title", Rect::new(10.0, 10.0, 80.0, 18.0)),
                text_node("Colliding", Rect::new(60.0, 14.0, 80.0, 18.0)),
                text_node("Clean", Rect::new(10.0, 40.0, 80.0, 18.0)),
            ],
            ..BuiltFrame::default()
        };
        let hits = check_text_overlap(&frame);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rule, "text-overlap");
    }
}
