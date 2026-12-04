//! The offscreen `RGBA8` render target `Gpu::render_to_rgba_with_backdrop` draws into.

#![allow(
    unsafe_code,
    reason = "GLES3 FBO and texture calls via `glow::HasContext`"
)]

use glow::HasContext;

use crate::error::EngineError;

/// Allocates an uninitialized `RGBA8` 2D texture with `LINEAR` filtering and
/// `CLAMP_TO_EDGE` wrapping.
///
/// # Safety
///
/// `gl` must be an active GLES3 context.
pub(crate) unsafe fn create_rgba8_texture(
    gl: &glow::Context,
    width: u32,
    height: u32,
) -> Result<glow::Texture, EngineError> {
    let gl_w = i32::try_from(width.max(1)).unwrap_or(1);
    let gl_h = i32::try_from(height.max(1)).unwrap_or(1);

    // SAFETY: caller guarantees `gl` is an active GLES3 context.
    unsafe {
        let tex = gl
            .create_texture()
            .map_err(|e| EngineError::Gpu(format!("create offscreen texture: {e}")))?;
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR.cast_signed(),
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR.cast_signed(),
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE.cast_signed(),
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE.cast_signed(),
        );
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8.cast_signed(),
            gl_w,
            gl_h,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        Ok(tex)
    }
}

/// Attaches `tex` to `fbo` at `COLOR_ATTACHMENT0`, verifies framebuffer
/// completeness, and restores the default framebuffer binding (`None`).
///
/// # Safety
///
/// `gl` must be an active GLES3 context owning `fbo` and `tex`.
pub(crate) unsafe fn attach_and_check_fbo(
    gl: &glow::Context,
    fbo: glow::Framebuffer,
    tex: glow::Texture,
) -> Result<(), EngineError> {
    // SAFETY: caller guarantees `gl` is an active GLES3 context owning `fbo` and `tex`.
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(tex),
            0,
        );
        let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        if status != glow::FRAMEBUFFER_COMPLETE {
            return Err(EngineError::Gpu(format!(
                "offscreen framebuffer incomplete: status 0x{status:x}"
            )));
        }
        Ok(())
    }
}
