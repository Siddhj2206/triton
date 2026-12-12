//! [`Animatable`]: values the [`super::Animator`] can drive channel by channel.

use triton_design::shape::Point;

use crate::style::{Corners, Rect, Rgba, SubtreeTransform};

/// Most channels any [`Animatable`] type may use.
pub const MAX_CHANNELS: usize = 8;

/// A value that animates as a fixed number of independent `f32` channels.
///
/// Every channel runs its own spring or tween, so interrupted animations stay
/// continuous per channel. Implement it for your own types to animate them
/// with [`super::Animator::animate`].
///
/// ```
/// use triton_engine::anim::Animatable;
///
/// #[derive(Debug, Clone, Copy, PartialEq)]
/// struct Gauge { angle: f32, glow: f32 }
///
/// impl Animatable for Gauge {
///     const CHANNELS: usize = 2;
///     fn write(self, out: &mut [f32]) {
///         out[0] = self.angle;
///         out[1] = self.glow;
///     }
///     fn read(ch: &[f32]) -> Self {
///         Gauge { angle: ch[0], glow: ch[1].clamp(0.0, 1.0) }
///     }
/// }
/// ```
pub trait Animatable: Copy + 'static {
    /// Number of channels (`1..=8`).
    const CHANNELS: usize;
    /// Write the value's channels into `out[..CHANNELS]`.
    fn write(self, out: &mut [f32]);
    /// Rebuild a value from `ch[..CHANNELS]` (clamp invalid ranges here).
    fn read(ch: &[f32]) -> Self;
    /// Settle threshold for `channel`, in that channel's units.
    fn epsilon(_channel: usize) -> f32 {
        0.01
    }

    /// Straight interpolation between `a` and `b` at `t` (`0.0` = `a`).
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        let mut ca = [0.0; MAX_CHANNELS];
        let mut cb = [0.0; MAX_CHANNELS];
        a.write(&mut ca);
        b.write(&mut cb);
        for i in 0..Self::CHANNELS {
            ca[i] += (cb[i] - ca[i]) * t;
        }
        Self::read(&ca[..Self::CHANNELS])
    }
}

impl Animatable for f32 {
    const CHANNELS: usize = 1;
    fn write(self, out: &mut [f32]) {
        out[0] = self;
    }
    fn read(ch: &[f32]) -> Self {
        ch[0]
    }
}

impl Animatable for (f32, f32) {
    const CHANNELS: usize = 2;
    fn write(self, out: &mut [f32]) {
        out[0] = self.0;
        out[1] = self.1;
    }
    fn read(ch: &[f32]) -> Self {
        (ch[0], ch[1])
    }
    fn epsilon(_: usize) -> f32 {
        0.5
    }
}

impl<const N: usize> Animatable for [f32; N] {
    const CHANNELS: usize = {
        assert!(
            N >= 1 && N <= MAX_CHANNELS,
            "[f32; N] animates 1..=8 channels"
        );
        N
    };
    fn write(self, out: &mut [f32]) {
        out[..N].copy_from_slice(&self);
    }
    fn read(ch: &[f32]) -> Self {
        let mut v = [0.0; N];
        v.copy_from_slice(&ch[..N]);
        v
    }
}

impl Animatable for Point {
    const CHANNELS: usize = 2;
    fn write(self, out: &mut [f32]) {
        out[0] = self.x;
        out[1] = self.y;
    }
    fn read(ch: &[f32]) -> Self {
        Point::new(ch[0], ch[1])
    }
    fn epsilon(_: usize) -> f32 {
        0.5
    }
}

impl Animatable for Rgba {
    const CHANNELS: usize = 4;
    fn write(self, out: &mut [f32]) {
        out[..4].copy_from_slice(&self.to_array());
    }
    fn read(ch: &[f32]) -> Self {
        Rgba::from_rgba(
            ch[0].clamp(0.0, 1.0),
            ch[1].clamp(0.0, 1.0),
            ch[2].clamp(0.0, 1.0),
            ch[3].clamp(0.0, 1.0),
        )
    }
    fn epsilon(_: usize) -> f32 {
        0.002
    }
}

impl Animatable for Corners {
    const CHANNELS: usize = 4;
    fn write(self, out: &mut [f32]) {
        out[..4].copy_from_slice(&self.0);
    }
    fn read(ch: &[f32]) -> Self {
        Corners([
            ch[0].max(0.0),
            ch[1].max(0.0),
            ch[2].max(0.0),
            ch[3].max(0.0),
        ])
    }
    fn epsilon(_: usize) -> f32 {
        0.25
    }
}

impl Animatable for Rect {
    const CHANNELS: usize = 4;
    fn write(self, out: &mut [f32]) {
        out[..4].copy_from_slice(&[self.x, self.y, self.w, self.h]);
    }
    fn read(ch: &[f32]) -> Self {
        Rect::new(ch[0], ch[1], ch[2].max(0.0), ch[3].max(0.0))
    }
    fn epsilon(_: usize) -> f32 {
        0.5
    }
}

impl Animatable for SubtreeTransform {
    const CHANNELS: usize = 5;
    fn write(self, out: &mut [f32]) {
        out[..5].copy_from_slice(&[
            self.translate_x,
            self.translate_y,
            self.scale,
            self.opacity,
            self.rotate,
        ]);
    }
    fn read(ch: &[f32]) -> Self {
        SubtreeTransform {
            translate_x: ch[0],
            translate_y: ch[1],
            scale: ch[2].max(0.0),
            opacity: ch[3].clamp(0.0, 1.0),
            rotate: ch[4],
            origin: SubtreeTransform::IDENTITY.origin,
        }
    }
    fn epsilon(channel: usize) -> f32 {
        match channel {
            0 | 1 => 0.5,
            2 | 3 => 0.002,
            _ => 0.001,
        }
    }
}
