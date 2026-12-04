//! [`Path`]: an immutable-feeling, cheaply rebuilt Bézier path.
//!
//! Every segment is stored as a cubic Bézier (lines and quadratics are
//! promoted exactly), which keeps measuring, trimming, sampling and morphing
//! one code path.

// Bézier math reads best in its textbook notation (t, u, a..d, p0..p3).

use std::hash::{Hash, Hasher};

use triton_design::shape::Point;
use zeno::{Angle, ArcSize, ArcSweep, PathBuilder};

use crate::style::Rect;

/// Samples per cubic used for arc-length measurement.
const LENGTH_STEPS: usize = 24;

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
/// use std::f32::consts::PI;
/// use triton_engine::Path;
///
/// // A wave built from commands…
/// let wave = Path::new()
///     .move_to(0.0, 20.0)
///     .cubic_to(10.0, 0.0, 30.0, 40.0, 40.0, 20.0)
///     .quad_to(50.0, 0.0, 60.0, 20.0);
/// assert!(wave.length() > 60.0);
///
/// // …shapes from helpers…
/// let gauge = Path::arc(32.0, 32.0, 28.0, 0.75 * PI, 1.5 * PI);
/// let half = gauge.trim(0.0, 0.5); // draw-on animations trim a path
/// assert!((half.length() - gauge.length() / 2.0).abs() < 0.5);
///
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

    fn derivative(&self, from: Point, t: f32) -> Point {
        let u = 1.0 - t;
        let (a, b, c) = (3.0 * u * u, 6.0 * u * t, 3.0 * t * t);
        let d = Point::new(
            a * (self.c1.x - from.x) + b * (self.c2.x - self.c1.x) + c * (self.to.x - self.c2.x),
            a * (self.c1.y - from.y) + b * (self.c2.y - self.c1.y) + c * (self.to.y - self.c2.y),
        );
        if d.x.abs() + d.y.abs() > 1e-6 {
            d
        } else {
            // Degenerate control points: fall back to the chord direction.
            Point::new(self.to.x - from.x, self.to.y - from.y)
        }
    }

    /// Split at parameter `t` into `(left, right)`; `right` starts at the
    /// split point.
    fn split(&self, from: Point, t: f32) -> (Cubic, Cubic) {
        let p01 = lerp_pt(from, self.c1, t);
        let p12 = lerp_pt(self.c1, self.c2, t);
        let p23 = lerp_pt(self.c2, self.to, t);
        let p012 = lerp_pt(p01, p12, t);
        let p123 = lerp_pt(p12, p23, t);
        let mid = lerp_pt(p012, p123, t);
        (
            Cubic {
                c1: p01,
                c2: p012,
                to: mid,
            },
            Cubic {
                c1: p123,
                c2: p23,
                to: self.to,
            },
        )
    }

    /// Cumulative arc length at `LENGTH_STEPS + 1` evenly spaced parameters.
    fn length_table(&self, from: Point) -> [f32; LENGTH_STEPS + 1] {
        let mut table = [0.0; LENGTH_STEPS + 1];
        let mut prev = from;
        for (i, slot) in table.iter_mut().enumerate().skip(1) {
            let p = self.eval(from, i as f32 / LENGTH_STEPS as f32);
            *slot = 0.0;
            *slot += dist(prev, p);
            prev = p;
        }
        for i in 1..=LENGTH_STEPS {
            table[i] += table[i - 1];
        }
        table
    }

    fn length(&self, from: Point) -> f32 {
        self.length_table(from)[LENGTH_STEPS]
    }

    /// Parameter `t` at which the arc length from `from` reaches `len`.
    fn t_at_length(&self, from: Point, len: f32) -> f32 {
        let table = self.length_table(from);
        let total = table[LENGTH_STEPS];
        if total <= 1e-6 || len <= 0.0 {
            return 0.0;
        }
        if len >= total {
            return 1.0;
        }
        let i = table.partition_point(|&l| l < len).clamp(1, LENGTH_STEPS);
        let (l0, l1) = (table[i - 1], table[i]);
        let f = if l1 > l0 { (len - l0) / (l1 - l0) } else { 0.0 };
        ((i - 1) as f32 + f) / LENGTH_STEPS as f32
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

    fn length(&self) -> f32 {
        self.iter().map(|(f, c)| c.length(f)).sum()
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

    /// SVG-style elliptical arc to `(x, y)` with radii `(rx, ry)`, ellipse
    /// rotation `x_rotation` (radians), and the SVG `large_arc` / `sweep`
    /// flags (`sweep = true` runs clockwise on screen).
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        reason = "mirrors the SVG arc command, whose flags are booleans"
    )]
    pub fn arc_to(
        mut self,
        rx: f32,
        ry: f32,
        x_rotation: f32,
        large_arc: bool,
        sweep: bool,
        x: f32,
        y: f32,
    ) -> Self {
        Sink(&mut self).arc_to(
            rx,
            ry,
            Angle::from_radians(x_rotation),
            if large_arc {
                ArcSize::Large
            } else {
                ArcSize::Small
            },
            if sweep {
                ArcSweep::Positive
            } else {
                ArcSweep::Negative
            },
            [x, y],
        );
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

    /// Straight segments through `points` (open).
    pub fn polyline(points: &[(f32, f32)]) -> Self {
        let mut path = Path::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 {
                path.push_move(Point::new(x, y));
            } else {
                path.push_line(Point::new(x, y));
            }
        }
        path
    }

    /// Closed polygon through `points`.
    pub fn polygon(points: &[(f32, f32)]) -> Self {
        Self::polyline(points).close()
    }

    /// Axis-aligned rectangle (clockwise from the top-left).
    pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self::polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
    }

    /// Rounded rectangle with uniform corner radius `r` (clamped to fit).
    pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Self {
        let r = r.clamp(0.0, w.min(h) * 0.5);
        if r <= 0.0 {
            return Self::rect(x, y, w, h);
        }
        Path::new()
            .move_to(x + r, y)
            .line_to(x + w - r, y)
            .arc_to(r, r, 0.0, false, true, x + w, y + r)
            .line_to(x + w, y + h - r)
            .arc_to(r, r, 0.0, false, true, x + w - r, y + h)
            .line_to(x + r, y + h)
            .arc_to(r, r, 0.0, false, true, x, y + h - r)
            .line_to(x, y + r)
            .arc_to(r, r, 0.0, false, true, x + r, y)
            .close()
    }

    /// Ellipse centred on `(cx, cy)`, starting at 3 o'clock, clockwise.
    pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Self {
        // Four quarter arcs with the standard 0.5523 handle ratio.
        const K: f32 = 0.552_284_8;
        let (kx, ky) = (rx * K, ry * K);
        Path::new()
            .move_to(cx + rx, cy)
            .cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry)
            .cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy)
            .cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry)
            .cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy)
            .close()
    }

    /// Circle centred on `(cx, cy)`, starting at 3 o'clock, clockwise.
    pub fn circle(cx: f32, cy: f32, r: f32) -> Self {
        Self::ellipse(cx, cy, r, r)
    }

    /// Open circular arc around `(cx, cy)` from angle `start` sweeping by
    /// `sweep` (radians; positive = clockwise on screen). Ideal for gauges,
    /// progress rings and spinners.
    pub fn arc(cx: f32, cy: f32, r: f32, start: f32, sweep: f32) -> Self {
        let mut path = Path::new();
        let pieces = ((sweep.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).max(1);
        let step = sweep / pieces as f32;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let at = |a: f32| Point::new(cx + r * a.cos(), cy + r * a.sin());
        path.push_move(at(start));
        for i in 0..pieces {
            let a0 = start + step * i as f32;
            let a1 = a0 + step;
            let (p0, p1) = (at(a0), at(a1));
            let c1 = Point::new(p0.x - k * r * a0.sin(), p0.y + k * r * a0.cos());
            let c2 = Point::new(p1.x + k * r * a1.sin(), p1.y - k * r * a1.cos());
            path.push_cubic(c1, c2, p1);
        }
        path
    }

    /// Closed pie wedge (arc plus two radii).
    pub fn pie(cx: f32, cy: f32, r: f32, start: f32, sweep: f32) -> Self {
        let mut path = Self::arc(cx, cy, r, start, sweep);
        path.push_line(Point::new(cx, cy));
        path.close()
    }

    /// Regular `points`-pointed star (outer radius `r`, inner `inner`), first
    /// point straight up.
    pub fn star(cx: f32, cy: f32, points: usize, r: f32, inner: f32) -> Self {
        let n = points.max(2) * 2;
        let pts: Vec<(f32, f32)> = (0..n)
            .map(|i| {
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / n as f32;
                let rr = if i % 2 == 0 { r } else { inner };
                (cx + rr * a.cos(), cy + rr * a.sin())
            })
            .collect();
        Self::polygon(&pts)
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

    /// Total arc length in path units.
    pub fn length(&self) -> f32 {
        self.subs.iter().map(SubPath::length).sum()
    }

    /// Point and tangent angle (radians) at fraction `t` (`0.0..=1.0`) of the
    /// total length. Use it for motion along a path: place an element at the
    /// point and rotate it by the angle.
    pub fn point_at(&self, t: f32) -> Option<(Point, f32)> {
        let total = self.length();
        let mut remaining = t.clamp(0.0, 1.0) * total;
        let mut last = None;
        for sub in &self.subs {
            for (from, c) in sub.iter() {
                let len = c.length(from);
                if remaining <= len || len <= 0.0 && remaining <= 0.0 {
                    let u = c.t_at_length(from, remaining);
                    let d = c.derivative(from, u);
                    return Some((c.eval(from, u), d.y.atan2(d.x)));
                }
                remaining -= len;
                last = Some((from, *c));
            }
        }
        last.map(|(from, c)| {
            let d = c.derivative(from, 1.0);
            (c.to, d.y.atan2(d.x))
        })
    }

    /// The part of the path between fractions `start` and `end` of its total
    /// length (`0.0..=1.0`). `trim(0.0, progress)` is a draw-on animation.
    /// Closed subpaths become open when cut.
    #[must_use]
    pub fn trim(&self, start: f32, end: f32) -> Path {
        let start = start.clamp(0.0, 1.0);
        let end = end.clamp(0.0, 1.0);
        if start <= 0.0 && end >= 1.0 {
            return self.clone();
        }
        let total = self.length();
        let (a, b) = (start * total, end * total);
        let mut out = Path::new();
        if b <= a {
            return out;
        }
        let mut pos = 0.0;
        for sub in &self.subs {
            let mut emitted = false;
            for (from, c) in sub.iter() {
                let len = c.length(from);
                let (s0, s1) = (pos, pos + len);
                pos = s1;
                if s1 <= a || s0 >= b || len <= 0.0 {
                    continue;
                }
                // Cut [max(a, s0), min(b, s1)] out of this segment.
                let t0 = if a > s0 {
                    c.t_at_length(from, a - s0)
                } else {
                    0.0
                };
                let t1 = if b < s1 {
                    c.t_at_length(from, b - s0)
                } else {
                    1.0
                };
                let (mut seg_from, mut seg) = (from, *c);
                if t0 > 0.0 {
                    let (left, right) = seg.split(seg_from, t0);
                    seg_from = left.to;
                    seg = right;
                }
                if t1 < 1.0 {
                    let local = if t0 < 1.0 {
                        (t1 - t0) / (1.0 - t0)
                    } else {
                        1.0
                    };
                    seg = seg.split(seg_from, local).0;
                }
                if !emitted {
                    out.subs.push(SubPath {
                        start: seg_from,
                        ..SubPath::default()
                    });
                    emitted = true;
                }
                if let Some(last) = out.subs.last_mut() {
                    last.segs.push(seg);
                }
            }
            if emitted
                && start <= 0.0
                && end >= 1.0
                && let Some(last) = out.subs.last_mut()
            {
                last.closed = sub.closed;
            }
        }
        out
    }

    // ---- transforms -------------------------------------------------------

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

    /// Rotate by `radians` (clockwise) about `(cx, cy)`.
    #[must_use]
    pub fn rotated(&self, radians: f32, cx: f32, cy: f32) -> Path {
        let (s, c) = radians.sin_cos();
        self.map(|p| {
            let (x, y) = (p.x - cx, p.y - cy);
            Point::new(cx + c * x - s * y, cy + s * x + c * y)
        })
    }

    // ---- morphing ---------------------------------------------------------

    /// Interpolate between two paths at `t` (`0.0` = `self`). Paths with a
    /// different structure are first normalized (matching subpath and segment
    /// counts by splitting the longest segments), so any two shapes morph.
    ///
    /// ```
    /// use triton_engine::Path;
    /// let a = Path::rect(0.0, 0.0, 20.0, 20.0);
    /// let b = Path::circle(10.0, 10.0, 10.0);
    /// let mid = a.morph(&b, 0.5);
    /// assert!(!mid.is_empty());
    /// assert_eq!(a.morph(&b, 0.0).bounds(), a.bounds());
    /// ```
    #[must_use]
    pub fn morph(&self, other: &Path, t: f32) -> Path {
        if t <= 0.0 {
            return self.clone();
        }
        if t >= 1.0 {
            return other.clone();
        }
        let (a, b) = normalize_pair(self, other);
        Path {
            subs: a
                .subs
                .iter()
                .zip(&b.subs)
                .map(|(sa, sb)| SubPath {
                    start: lerp_pt(sa.start, sb.start, t),
                    segs: sa
                        .segs
                        .iter()
                        .zip(&sb.segs)
                        .map(|(ca, cb)| Cubic {
                            c1: lerp_pt(ca.c1, cb.c1, t),
                            c2: lerp_pt(ca.c2, cb.c2, t),
                            to: lerp_pt(ca.to, cb.to, t),
                        })
                        .collect(),
                    closed: if t < 0.5 { sa.closed } else { sb.closed },
                })
                .collect(),
        }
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

/// Split the longest segment of `sub` until it has `n` segments.
fn subdivide_to(sub: &mut SubPath, n: usize) {
    if sub.segs.is_empty() {
        sub.segs.push(line_cubic(sub.start, sub.start));
    }
    while sub.segs.len() < n {
        let mut best = (0, -1.0);
        let mut from = sub.start;
        for (i, c) in sub.segs.iter().enumerate() {
            let l = c.length(from);
            if l > best.1 {
                best = (i, l);
            }
            from = c.to;
        }
        let i = best.0;
        let seg_from = if i == 0 {
            sub.start
        } else {
            sub.segs[i - 1].to
        };
        let (l, r) = sub.segs[i].split(seg_from, 0.5);
        sub.segs[i] = l;
        sub.segs.insert(i + 1, r);
    }
}

fn normalize_pair(a: &Path, b: &Path) -> (Path, Path) {
    let mut a = a.clone();
    let mut b = b.clone();
    // Match subpath counts with zero-length subpaths parked at the last
    // subpath's start, so extra contours grow out of / shrink into a point.
    let n = a.subs.len().max(b.subs.len());
    for p in [&mut a, &mut b] {
        let anchor = p.subs.last().map_or(Point::new(0.0, 0.0), |s| s.start);
        while p.subs.len() < n {
            p.subs.push(SubPath {
                start: anchor,
                segs: vec![line_cubic(anchor, anchor)],
                closed: false,
            });
        }
    }
    for (sa, sb) in a.subs.iter_mut().zip(b.subs.iter_mut()) {
        let n = sa.segs.len().max(sb.segs.len()).max(1);
        subdivide_to(sa, n);
        subdivide_to(sb, n);
    }
    (a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_and_circle_lengths() {
        let line = Path::new().move_to(0.0, 0.0).line_to(30.0, 40.0);
        assert!((line.length() - 50.0).abs() < 1e-3);
        let circle = Path::circle(0.0, 0.0, 10.0);
        assert!((circle.length() - std::f32::consts::TAU * 10.0).abs() < 0.1);
    }

    #[test]
    fn bounds_are_tight_for_curves() {
        let c = Path::circle(50.0, 50.0, 10.0);
        let b = c.bounds();
        assert!((b.x - 40.0).abs() < 1e-3 && (b.w - 20.0).abs() < 1e-3);
        assert!((b.y - 40.0).abs() < 1e-3 && (b.h - 20.0).abs() < 1e-3);
    }

    #[test]
    fn trim_halves_length_and_keeps_endpoints() {
        let p = Path::polyline(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)]);
        let h = p.trim(0.25, 0.75);
        assert!((h.length() - 100.0).abs() < 0.5);
        let (start, _) = h.point_at(0.0).unwrap();
        let (end, _) = h.point_at(1.0).unwrap();
        assert!((start.x - 50.0).abs() < 0.5 && start.y.abs() < 0.5);
        assert!((end.x - 100.0).abs() < 0.5 && (end.y - 50.0).abs() < 0.5);
        assert!(p.trim(0.6, 0.6).is_empty());
    }

    #[test]
    fn point_at_reports_tangent() {
        let p = Path::polyline(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        let (_, a0) = p.point_at(0.25).unwrap();
        let (_, a1) = p.point_at(0.75).unwrap();
        assert!(a0.abs() < 1e-3);
        assert!((a1 - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
    }

    #[test]
    fn svg_parses_relative_and_close() {
        let p = Path::svg("M10 10 h20 v20 h-20 z");
        assert_eq!(p.subs.len(), 1);
        assert!(p.subs[0].closed);
        assert!((p.length() - 80.0).abs() < 1e-3);
    }

    #[test]
    fn morph_endpoints_and_structure() {
        let a = Path::star(0.0, 0.0, 5, 10.0, 4.0);
        let b = Path::circle(0.0, 0.0, 8.0).append(&Path::circle(20.0, 0.0, 2.0));
        let m = a.morph(&b, 0.5);
        assert_eq!(m.subs.len(), 2);
        assert_eq!(m.subs[0].segs.len(), 10);
    }

    #[test]
    fn arc_quarter_is_exactish() {
        let a = Path::arc(0.0, 0.0, 10.0, 0.0, std::f32::consts::FRAC_PI_2);
        let (end, _) = a.point_at(1.0).unwrap();
        assert!(end.x.abs() < 1e-3 && (end.y - 10.0).abs() < 1e-3);
        assert!((a.length() - 5.0 * std::f32::consts::PI).abs() < 0.05);
    }
}
