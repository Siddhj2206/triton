//! Universal runtime frame-geometry physics checks.
//!
//! Operates directly on a laid-out [`BuiltFrame`] using the thresholds from
//! [`triton_design::audit`]. Shared by widget tests (`triton-kit`) and
//! shell-wide surface audits (`triton`).
//!
//! This module intentionally stays small and widget-agnostic: only universal
//! geometry/ergonomics laws belong here (bounds/overflow, hit targets, text
//! overlap). Visual taste and component composition belong in `docs/hig/` and
//! `mise run design-report` — never sniff widget keys or magic rects here.

#![forbid(unsafe_code)]

use std::fmt;

use triton_design::audit as rules;

use crate::ui::{BuiltFrame, NodeInfo, NodeKind};

/// A single runtime physics violation found in a laid-out [`BuiltFrame`].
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

/// Run the universal frame physics checks on `frame`.
pub fn check_all<M>(frame: &BuiltFrame<M>, viewport_w: f32) -> Vec<Violation> {
    let mut out = check_bounds(frame, viewport_w);
    out.extend(check_hit_targets(frame));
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
