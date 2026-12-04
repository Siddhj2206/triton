//! The wrong-password shake the lock screen, the login screen and the
//! password prompts share.

use std::time::Duration;

use triton_design::motion::Easing;
use triton_engine::{Element, Keyframes, NodeKey, SubtreeTransform, ViewContext};
use triton_kit::PASSWORD_SHAKE_AMPLITUDE;

/// How far a password field is moved sideways now: one shake for each of
/// the `failures`, none under reduced motion.
pub(crate) fn shake(key: &str, failures: u64, ctx: &mut ViewContext<'_>) -> f32 {
    if failures == 0 {
        return 0.0;
    }
    let a = PASSWORD_SHAKE_AMPLITUDE;
    let ms = triton_design::metric::shake::MS as u64;
    let frames = Keyframes::new(Duration::from_millis(ms), 0.0_f32)
        .at(0.2, -a, Easing::OUT_STRONG)
        .at(0.45, a, Easing::OUT_STRONG)
        .at(0.7, -a * 0.5, Easing::OUT_STRONG)
        .at(1.0, 0.0, Easing::OUT_STRONG);
    ctx.anim
        .keyframes_with_trigger(NodeKey::named(key), &frames, failures)
}

/// Shake `field` once for each of the `failures`.
pub(crate) fn shaken<M>(field: Element<M>, failures: u32, ctx: &mut ViewContext<'_>) -> Element<M> {
    let x = shake("signin-shake", failures.into(), ctx);
    field.transform(SubtreeTransform {
        translate_x: x,
        ..SubtreeTransform::IDENTITY
    })
}
