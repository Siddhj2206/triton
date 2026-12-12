//! [`Path`]: an immutable-feeling, cheaply rebuilt Bézier path.
//!
//! Every segment is stored as a cubic Bézier (lines and quadratics are
//! promoted exactly) for bounds and rendering.

// Bézier math reads best in its textbook notation (t, u, a..d, p0..p3).

use std::hash::{Hash, Hasher};

use triton_design::shape::Point;
use zeno::PathBuilder;

use crate::style::Rect;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cubic {
    pub c1: Point,
    pub c2: Point,
    pub to: Point,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct SubPath {
    pub start: Point,
    pub segs: Vec<Cubic>,
    pub closed: bool,
}

/// A 2D vector path made of one or more subpaths of cubic Bézier segments.
///
/// Coordinates are logical px in the path's own space; the [`crate::path`]
/// element places (and optionally scales, via `view_box`) it. All angles are
/// radians, measured clockwise from the +x axis (screen space is y-down).
///
/// ```
/// use triton_engine::Path;
///
/// // A wave built from commands…
/// let wave = Path::new()
///     .move_to(0.0, 20.0)
///     .cubic_to(10.0, 0.0, 30.0, 40.0, 40.0, 20.0)
///     .quad_to(50.0, 0.0, 60.0, 20.0);
/// // …or SVG path data (e.g. pasted from an icon).
/// let check = Path::svg("M4 12l5 5L20 6");
/// assert_eq!(check.bounds().w, 16.0);
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Path {
    pub(crate) subs: Vec<SubPath>,
}

fn lerp_pt(a: Point, b: Point, t: f32) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn line_cubic(from: Point, to: Point) -> Cubic {
    Cubic {
        c1: lerp_pt(from, to, 1.0 / 3.0),
        c2: lerp_pt(from, to, 2.0 / 3.0),
        to,
    }
}

fn dist(a: Point, b: Point) -> f32 {
    (b.x - a.x).hypot(b.y - a.y)
}

impl Cubic {
    fn eval(&self, from: Point, t: f32) -> Point {
        let u = 1.0 - t;
        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        Point::new(
            a * from.x + b * self.c1.x + c * self.c2.x + d * self.to.x,
            a * from.y + b * self.c1.y + c * self.c2.y + d * self.to.y,
        )
    }

    /// Exact axis-aligned extrema (end points plus derivative roots).
    fn extend_bounds(&self, from: Point, min: &mut Point, max: &mut Point) {
        let mut add = |p: Point| {
            min.x = min.x.min(p.x);
            min.y = min.y.min(p.y);
            max.x = max.x.max(p.x);
            max.y = max.y.max(p.y);
        };
        add(self.to);
        let axis = |p0: f32, p1: f32, p2: f32, p3: f32| -> [Option<f32>; 2] {
            // B'(t)/3 = a t^2 + b t + c
            let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
            let b = 2.0 * (p0 - 2.0 * p1 + p2);
            let c = p1 - p0;
            if a.abs() < 1e-6 {
                if b.abs() < 1e-6 {
                    return [None, None];
                }
                return [Some(-c / b), None];
            }
            let disc = b * b - 4.0 * a * c;
            if disc < 0.0 {
                return [None, None];
            }
            let sq = disc.sqrt();
            [Some((-b + sq) / (2.0 * a)), Some((-b - sq) / (2.0 * a))]
        };
        let roots_x = axis(from.x, self.c1.x, self.c2.x, self.to.x);
        let roots_y = axis(from.y, self.c1.y, self.c2.y, self.to.y);
        for t in roots_x.into_iter().chain(roots_y).flatten() {
            if t > 0.0 && t < 1.0 {
                add(self.eval(from, t));
            }
        }
    }
}

impl SubPath {
    fn current(&self) -> Point {
        self.segs.last().map_or(self.start, |s| s.to)
    }

    /// Iterate `(from, cubic)` pairs.
    fn iter(&self) -> impl Iterator<Item = (Point, &Cubic)> {
        let mut from = self.start;
        self.segs.iter().map(move |c| {
            let f = from;
            from = c.to;
            (f, c)
        })
    }
}

/// Forwards zeno builder calls (arcs, SVG data) into a [`Path`].
struct Sink<'a>(&'a mut Path);

fn zp(p: impl Into<zeno::Point>) -> Point {
    let p = p.into();
    Point::new(p.x, p.y)
}

impl PathBuilder for Sink<'_> {
    fn current_point(&self) -> zeno::Point {
        let p = self.0.current();
        zeno::Point::new(p.x, p.y)
    }

    fn move_to(&mut self, to: impl Into<zeno::Point>) -> &mut Self {
        self.0.push_move(zp(to));
        self
    }

    fn line_to(&mut self, to: impl Into<zeno::Point>) -> &mut Self {
        self.0.push_line(zp(to));
        self
    }

    fn curve_to(
        &mut self,
        control1: impl Into<zeno::Point>,
        control2: impl Into<zeno::Point>,
        to: impl Into<zeno::Point>,
    ) -> &mut Self {
        self.0.push_cubic(zp(control1), zp(control2), zp(to));
        self
    }

    fn quad_to(
        &mut self,
        control1: impl Into<zeno::Point>,
        to: impl Into<zeno::Point>,
    ) -> &mut Self {
        self.0.push_quad(zp(control1), zp(to));
        self
    }

    fn close(&mut self) -> &mut Self {
        self.0.push_close();
        self
    }
}

impl Path {
    /// An empty path.
    pub fn new() -> Self {
        Self::default()
    }

    // ---- internal mutation ------------------------------------------------

    fn current(&self) -> Point {
        self.subs
            .last()
            .map_or(Point::new(0.0, 0.0), SubPath::current)
    }

    /// The open subpath to append to, starting one at the current point if
    /// the last one is closed (SVG semantics).
    fn open_sub(&mut self) -> &mut SubPath {
        if self.subs.last().is_none_or(|s| s.closed) {
            let start = self.subs.last().map_or(Point::new(0.0, 0.0), |s| s.start);
            self.subs.push(SubPath {
                start,
                ..SubPath::default()
            });
        }
        let last = self.subs.len() - 1;
        &mut self.subs[last]
    }

    fn push_move(&mut self, to: Point) {
        if let Some(last) = self.subs.last_mut()
            && last.segs.is_empty()
            && !last.closed
        {
            last.start = to;
            return;
        }
        self.subs.push(SubPath {
            start: to,
            ..SubPath::default()
        });
    }

    fn push_line(&mut self, to: Point) {
        let sub = self.open_sub();
        let from = sub.current();
        sub.segs.push(line_cubic(from, to));
    }

    fn push_quad(&mut self, c: Point, to: Point) {
        let sub = self.open_sub();
        let from = sub.current();
        sub.segs.push(Cubic {
            c1: lerp_pt(from, c, 2.0 / 3.0),
            c2: lerp_pt(to, c, 2.0 / 3.0),
            to,
        });
    }

    fn push_cubic(&mut self, c1: Point, c2: Point, to: Point) {
        self.open_sub().segs.push(Cubic { c1, c2, to });
    }

    fn push_close(&mut self) {
        if let Some(sub) = self.subs.last_mut()
            && !sub.closed
        {
            let from = sub.current();
            if dist(from, sub.start) > 1e-4 {
                sub.segs.push(line_cubic(from, sub.start));
            }
            sub.closed = true;
        }
    }

    // ---- builder ----------------------------------------------------------

    /// Start a new subpath at `(x, y)`.
    #[must_use]
    pub fn move_to(mut self, x: f32, y: f32) -> Self {
        self.push_move(Point::new(x, y));
        self
    }

    /// Straight line to `(x, y)`.
    #[must_use]
    pub fn line_to(mut self, x: f32, y: f32) -> Self {
        self.push_line(Point::new(x, y));
        self
    }

    /// Quadratic Bézier through control `(cx, cy)` to `(x, y)`.
    #[must_use]
    pub fn quad_to(mut self, cx: f32, cy: f32, x: f32, y: f32) -> Self {
        self.push_quad(Point::new(cx, cy), Point::new(x, y));
        self
    }

    /// Cubic Bézier through controls `(c1x, c1y)`, `(c2x, c2y)` to `(x, y)`.
    #[must_use]
    pub fn cubic_to(mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> Self {
        self.push_cubic(Point::new(c1x, c1y), Point::new(c2x, c2y), Point::new(x, y));
        self
    }

    /// Close the current subpath with a straight line back to its start.
    #[must_use]
    pub fn close(mut self) -> Self {
        self.push_close();
        self
    }

    /// Append every subpath of `other`.
    #[must_use]
    pub fn append(mut self, other: &Path) -> Self {
        self.subs.extend(other.subs.iter().cloned());
        self
    }

    // ---- shapes -----------------------------------------------------------

    /// Parse SVG path data (`d` attribute). Unparseable trailing data is
    /// ignored, so check the result is non-empty when the input is untrusted.
    pub fn svg(data: &str) -> Self {
        let mut path = Path::new();
        zeno::PathData::copy_to(&data, &mut Sink(&mut path));
        path
    }

    // ---- queries ----------------------------------------------------------

    pub fn is_empty(&self) -> bool {
        self.subs.iter().all(|s| s.segs.is_empty())
    }

    /// Number of segments across all subpaths.
    pub fn segment_count(&self) -> usize {
        self.subs.iter().map(|s| s.segs.len()).sum()
    }

    /// Tight bounding box of the geometry (stroke width not included).
    pub fn bounds(&self) -> Rect {
        let mut min = Point::new(f32::INFINITY, f32::INFINITY);
        let mut max = Point::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for sub in &self.subs {
            if sub.segs.is_empty() {
                continue;
            }
            min.x = min.x.min(sub.start.x);
            min.y = min.y.min(sub.start.y);
            max.x = max.x.max(sub.start.x);
            max.y = max.y.max(sub.start.y);
            for (from, c) in sub.iter() {
                c.extend_bounds(from, &mut min, &mut max);
            }
        }
        if min.x > max.x {
            return Rect::default();
        }
        Rect::new(min.x, min.y, max.x - min.x, max.y - min.y)
    }

    /// Apply `f` to every point (end points and controls). Affine maps are
    /// exact; non-affine maps approximate.
    #[must_use]
    pub fn map(&self, mut f: impl FnMut(Point) -> Point) -> Path {
        Path {
            subs: self
                .subs
                .iter()
                .map(|s| SubPath {
                    start: f(s.start),
                    segs: s
                        .segs
                        .iter()
                        .map(|c| Cubic {
                            c1: f(c.c1),
                            c2: f(c.c2),
                            to: f(c.to),
                        })
                        .collect(),
                    closed: s.closed,
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn translated(&self, dx: f32, dy: f32) -> Path {
        self.map(|p| Point::new(p.x + dx, p.y + dy))
    }

    /// Scale about the origin.
    #[must_use]
    pub fn scaled(&self, sx: f32, sy: f32) -> Path {
        self.map(|p| Point::new(p.x * sx, p.y * sy))
    }

    pub(crate) fn hash_into(&self, h: &mut impl Hasher) {
        let pt = |h: &mut dyn Hasher, p: Point| {
            h.write_u32(p.x.to_bits());
            h.write_u32(p.y.to_bits());
        };
        self.subs.len().hash(h);
        for s in &self.subs {
            pt(h, s.start);
            h.write_u8(u8::from(s.closed));
            s.segs.len().hash(h);
            for c in &s.segs {
                pt(h, c.c1);
                pt(h, c.c2);
                pt(h, c.to);
            }
        }
    }

    /// Emit into a zeno builder (internal rasterization).
    pub(crate) fn emit(&self, out: &mut Vec<zeno::Command>) {
        use zeno::Command;
        let zpt = |p: Point| zeno::Point::new(p.x, p.y);
        for s in &self.subs {
            if s.segs.is_empty() {
                continue;
            }
            out.push(Command::MoveTo(zpt(s.start)));
            for c in &s.segs {
                out.push(Command::CurveTo(zpt(c.c1), zpt(c.c2), zpt(c.to)));
            }
            if s.closed {
                out.push(Command::Close);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_are_tight_for_curves() {
        let c = Path::svg("M60 50 A10 10 0 1 1 40 50 A10 10 0 1 1 60 50Z");
        let b = c.bounds();
        assert!((b.x - 40.0).abs() < 1e-3 && (b.w - 20.0).abs() < 1e-3);
        assert!((b.y - 40.0).abs() < 1e-3 && (b.h - 20.0).abs() < 1e-3);
    }

    #[test]
    fn svg_parses_relative_and_close() {
        let p = Path::svg("M10 10 h20 v20 h-20 z");
        assert_eq!(p.subs.len(), 1);
        assert!(p.subs[0].closed);
        assert_eq!(p.bounds().w, 20.0);
    }
}
