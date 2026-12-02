//! GLES3 (`glow`) SDF uber-quad + instanced glyph renderer.
//!
//! All primitives render in physical (buffer) pixel space with premultiplied
//! alpha compositing and scissor-aware batching so clipped containers (`ScrollArea`,
//! overflow bounds) preserve exact draw order without extra render passes.

#![allow(unsafe_code)] // GLES3 calls via `glow::HasContext`

pub(crate) mod corner_lut;
mod draw_list;
pub(crate) mod layer_cache;
mod shaders;

use std::collections::HashMap;

use draw_list::MAX_INSTANCE_ATTR;
pub use draw_list::{
    DrawBatch, DrawList, DrawMark, EdgeFade, GRADIENT_CONIC, GRADIENT_LINEAR, GRADIENT_RADIAL,
    GlyphInstance, IMAGE_CLIP_ROUNDED, IMAGE_CLIP_WAVE, ImageInstance, KIND_CAPSULE, KIND_FILL,
    KIND_SHADOW, KIND_TOP_HIGHLIGHT, KIND_WAVE, MASK_COLOR_BITMAP, MASK_GRADIENT_CONIC,
    MASK_GRADIENT_LINEAR, MASK_GRADIENT_RADIAL, MASK_SOLID, QuadInstance, RoundClip, ScissorRect,
};

use glow::HasContext;
use layer_cache::{LayerCache, attach_and_check_fbo, create_rgba8_texture};

use crate::damage::DamageRect;
use crate::error::EngineError;
use crate::image::{ImageData, ImageId, ImageStore};
use crate::style::Rgba;
use crate::text::{AtlasUpload, TextEngine};

/// Uploaded `RGBA8` texture backing one [`ImageId`].
#[derive(Debug)]
struct ImageTexture {
    tex: glow::Texture,
    width: u32,
    height: u32,
}

/// GLES3 shader programs and streaming instance buffers.
#[derive(Debug)]
pub struct Gpu {
    gl: glow::Context,
    quad_prog: glow::Program,
    glyph_prog: glow::Program,
    image_prog: glow::Program,
    vao: glow::VertexArray,
    unit_vbo: glow::Buffer,
    quad_bo: glow::Buffer,
    glyph_bo: glow::Buffer,
    image_bo: glow::Buffer,
    corner_lut_tex: glow::Texture,
    image_textures: HashMap<ImageId, ImageTexture>,
    layer_cache: LayerCache,
    view_loc_quad: Option<glow::UniformLocation>,
    corner_lut_loc: Option<glow::UniformLocation>,
    fade_rect_loc_quad: Option<glow::UniformLocation>,
    fade_widths_loc_quad: Option<glow::UniformLocation>,
    round_rect_loc_quad: Option<glow::UniformLocation>,
    round_radii_loc_quad: Option<glow::UniformLocation>,
    ramp_loc_quad: Option<glow::UniformLocation>,
    ramp_loc_glyph: Option<glow::UniformLocation>,
    view_loc_glyph: Option<glow::UniformLocation>,
    mask_loc: Option<glow::UniformLocation>,
    bitmap_loc: Option<glow::UniformLocation>,
    fade_rect_loc_glyph: Option<glow::UniformLocation>,
    fade_widths_loc_glyph: Option<glow::UniformLocation>,
    round_rect_loc_glyph: Option<glow::UniformLocation>,
    round_radii_loc_glyph: Option<glow::UniformLocation>,
    view_loc_image: Option<glow::UniformLocation>,
    tex0_loc: Option<glow::UniformLocation>,
    tex1_loc: Option<glow::UniformLocation>,
    has_tex1_loc: Option<glow::UniformLocation>,
    image_lut_loc: Option<glow::UniformLocation>,
    fade_rect_loc_image: Option<glow::UniformLocation>,
    fade_widths_loc_image: Option<glow::UniformLocation>,
    round_rect_loc_image: Option<glow::UniformLocation>,
    round_radii_loc_image: Option<glow::UniformLocation>,
}

impl Gpu {
    /// Compile GLES3 shaders and allocate unit quad + instance VBOs.
    /// Requires a current GLES3 context on the calling thread.
    pub fn new(gl: glow::Context) -> Result<Self, EngineError> {
        // SAFETY: Valid GLES3 context is current; all objects are checked for errors.
        unsafe {
            let (vs, fs) = shaders::quad();
            let quad_prog = compile_program(&gl, &vs, &fs)?;
            let (vs, fs) = shaders::glyph();
            let glyph_prog = compile_program(&gl, &vs, &fs)?;
            let (vs, fs) = shaders::image();
            let image_prog = compile_program(&gl, &vs, &fs)?;
            let vao = gl
                .create_vertex_array()
                .map_err(|e| EngineError::Gpu(format!("create_vertex_array: {e}")))?;
            let quad_bo = gl
                .create_buffer()
                .map_err(|e| EngineError::Gpu(format!("create quad_bo: {e}")))?;
            let glyph_bo = gl
                .create_buffer()
                .map_err(|e| EngineError::Gpu(format!("create glyph_bo: {e}")))?;
            let image_bo = gl
                .create_buffer()
                .map_err(|e| EngineError::Gpu(format!("create image_bo: {e}")))?;
            let unit_vbo = gl
                .create_buffer()
                .map_err(|e| EngineError::Gpu(format!("create unit_vbo: {e}")))?;

            let lut_data =
                corner_lut::bake_smooth_corner_lut(triton_design::shape::CORNER_SMOOTHING);
            let corner_lut_tex = gl
                .create_texture()
                .map_err(|e| EngineError::Gpu(format!("create corner_lut_tex: {e}")))?;
            gl.bind_texture(glow::TEXTURE_2D, Some(corner_lut_tex));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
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
            let lut_dim = i32::try_from(corner_lut::LUT_SIZE).unwrap_or(256);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::R8.cast_signed(),
                lut_dim,
                lut_dim,
                0,
                glow::RED,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&lut_data)),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);

            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(unit_vbo));
            let verts: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(&verts), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            gl.vertex_attrib_divisor(0, 0);
            gl.bind_vertex_array(None);

            Ok(Self {
                view_loc_quad: gl.get_uniform_location(quad_prog, "u_view"),
                corner_lut_loc: gl.get_uniform_location(quad_prog, "u_corner_lut"),
                fade_rect_loc_quad: gl.get_uniform_location(quad_prog, "u_fade_rect"),
                fade_widths_loc_quad: gl.get_uniform_location(quad_prog, "u_fade_widths"),
                round_rect_loc_quad: gl.get_uniform_location(quad_prog, "u_round_rect"),
                round_radii_loc_quad: gl.get_uniform_location(quad_prog, "u_round_radii"),
                ramp_loc_quad: gl.get_uniform_location(quad_prog, "u_ramp"),
                ramp_loc_glyph: gl.get_uniform_location(glyph_prog, "u_ramp"),
                view_loc_glyph: gl.get_uniform_location(glyph_prog, "u_view"),
                mask_loc: gl.get_uniform_location(glyph_prog, "u_mask"),
                bitmap_loc: gl.get_uniform_location(glyph_prog, "u_bitmap"),
                fade_rect_loc_glyph: gl.get_uniform_location(glyph_prog, "u_fade_rect"),
                fade_widths_loc_glyph: gl.get_uniform_location(glyph_prog, "u_fade_widths"),
                round_rect_loc_glyph: gl.get_uniform_location(glyph_prog, "u_round_rect"),
                round_radii_loc_glyph: gl.get_uniform_location(glyph_prog, "u_round_radii"),
                view_loc_image: gl.get_uniform_location(image_prog, "u_view"),
                tex0_loc: gl.get_uniform_location(image_prog, "u_tex0"),
                tex1_loc: gl.get_uniform_location(image_prog, "u_tex1"),
                has_tex1_loc: gl.get_uniform_location(image_prog, "u_has_tex1"),
                image_lut_loc: gl.get_uniform_location(image_prog, "u_corner_lut"),
                fade_rect_loc_image: gl.get_uniform_location(image_prog, "u_fade_rect"),
                fade_widths_loc_image: gl.get_uniform_location(image_prog, "u_fade_widths"),
                round_rect_loc_image: gl.get_uniform_location(image_prog, "u_round_rect"),
                round_radii_loc_image: gl.get_uniform_location(image_prog, "u_round_radii"),
                gl,
                quad_prog,
                glyph_prog,
                image_prog,
                vao,
                unit_vbo,
                quad_bo,
                glyph_bo,
                image_bo,
                corner_lut_tex,
                image_textures: HashMap::new(),
                layer_cache: LayerCache::new(),
            })
        }
    }

    /// Drain the [`ImageStore`]'s pending GPU deletions and uploads into
    /// `image_textures`. Same-size updates reuse the existing texture via
    /// `glTexSubImage2D` so live screencopy frames avoid reallocation.
    ///
    /// Requires a current GLES3 context on the calling thread.
    pub fn sync_images(&mut self, store: &mut ImageStore) {
        // SAFETY: Caller guarantees a current GLES3 context (same as `render`).
        unsafe {
            for id in store.drain_deletions() {
                if let Some(entry) = self.image_textures.remove(&id) {
                    self.gl.delete_texture(entry.tex);
                }
            }
            for (id, data) in store.drain_uploads() {
                self.upload_image(id, &data);
            }
        }
    }

    unsafe fn upload_image(&mut self, id: ImageId, data: &ImageData) {
        let gl = &self.gl;
        let w = data.width.max(1);
        let h = data.height.max(1);
        // SAFETY: Caller holds a current GLES3 context.
        unsafe {
            if let Some(&ImageTexture { tex, width, height }) = self.image_textures.get(&id) {
                if width == w && height == h {
                    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                    gl.tex_sub_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        0,
                        0,
                        i32::try_from(w).unwrap_or(1),
                        i32::try_from(h).unwrap_or(1),
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(&data.rgba)),
                    );
                    gl.bind_texture(glow::TEXTURE_2D, None);
                    return;
                }
                gl.delete_texture(tex);
                self.image_textures.remove(&id);
            }
            let tex = match gl.create_texture() {
                Ok(tex) => tex,
                Err(e) => {
                    tracing::error!(%e, "create image texture failed");
                    return;
                }
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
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
                i32::try_from(w).unwrap_or(1),
                i32::try_from(h).unwrap_or(1),
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&data.rgba)),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            self.image_textures.insert(
                id,
                ImageTexture {
                    tex,
                    width: w,
                    height: h,
                },
            );
        }
    }

    /// Execute a full frame's [`DrawList`] into the currently bound EGL surface,
    /// first draining pending [`ImageStore`] uploads/deletions to the GPU.
    ///
    /// `damage` is the buffer-age effective dirty rect in top-left physical px:
    /// `None` performs a full repaint, `Some` non-empty rect scissored-clips
    /// both `glClear` and every batch so undamaged backbuffer pixels survive,
    /// and `Some` empty rect skips clearing and drawing entirely.
    pub fn render(
        &mut self,
        w: u32,
        h: u32,
        draw_list: &DrawList,
        atlas: &mut AtlasUpload<'_>,
        images: &mut ImageStore,
        damage: Option<DamageRect>,
    ) {
        self.sync_images(images);
        self.layer_cache.begin_frame();
        let wi = i32::try_from(w.max(1)).unwrap_or(1);
        let hi = i32::try_from(h.max(1)).unwrap_or(1);
        let dmg = damage.map(|d| d.clamp_to_surface(wi, hi));
        if dmg.is_some_and(DamageRect::is_empty) {
            // Nothing to repaint: the backbuffer already holds this frame.
            // SAFETY: GLES3 context is current for this surface.
            unsafe { self.layer_cache.evict_stale(&self.gl) };
            return;
        }
        // Damage covering the whole surface degrades to a full repaint.
        let clip_damage = dmg
            .filter(|d| !(d.x <= 0 && d.y <= 0 && d.x + d.w >= wi && d.y + d.h >= hi))
            .map(|d| ScissorRect {
                x: d.x,
                y: d.y,
                w: d.w,
                h: d.h,
            });
        // SAFETY: Valid GLES3 context is current for this surface.
        unsafe {
            let gl = &self.gl;
            gl.viewport(0, 0, wi, hi);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            if clip_damage.is_some() {
                // With buffer-age partial damage the backbuffer still holds
                // pixels from `age` frames ago; only clear the damaged region
                // so undamaged content survives the swap.
                self.apply_scissor(hi, clip_damage);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.disable(glow::SCISSOR_TEST);
            } else {
                gl.clear(glow::COLOR_BUFFER_BIT);
            }

            // Upload any pending glyph updates once before executing batches.
            atlas.upload(gl);
        }

        self.render_batches(None, w, h, clip_damage, draw_list, atlas);

        // SAFETY: Valid GLES3 context is current for this surface.
        unsafe {
            let gl = &self.gl;
            gl.disable(glow::SCISSOR_TEST);
            self.layer_cache.evict_stale(gl);
        }
    }

    /// Render `draw_list` into an offscreen `RGBA8` FBO of physical size
    /// `(width, height)`, cleared to transparent, and read back straight
    /// (un-premultiplied) `RGBA8` pixels in top-to-bottom row order.
    ///
    /// Requires a current GLES3 context on the calling thread (for example via
    /// `Egl::headless`).
    pub fn render_to_rgba(
        &mut self,
        width: u32,
        height: u32,
        draw_list: &DrawList,
        text: &mut TextEngine,
        images: &mut ImageStore,
    ) -> Result<Vec<u8>, EngineError> {
        self.render_to_rgba_with_backdrop(width, height, Rgba::TRANSPARENT, draw_list, text, images)
    }

    /// Render `draw_list` into an offscreen `RGBA8` FBO cleared to `backdrop`
    /// and read back straight (un-premultiplied) `RGBA8` pixels in top-to-bottom
    /// row order.
    pub fn render_to_rgba_with_backdrop(
        &mut self,
        width: u32,
        height: u32,
        backdrop: Rgba,
        draw_list: &DrawList,
        text: &mut TextEngine,
        images: &mut ImageStore,
    ) -> Result<Vec<u8>, EngineError> {
        if width == 0 || height == 0 {
            return Err(EngineError::Gpu(
                "offscreen render target must have non-zero width and height".into(),
            ));
        }
        let wi = i32::try_from(width)
            .map_err(|_| EngineError::Gpu(format!("offscreen width overflows i32: {width}")))?;
        let hi = i32::try_from(height)
            .map_err(|_| EngineError::Gpu(format!("offscreen height overflows i32: {height}")))?;

        self.sync_images(images);
        self.layer_cache.begin_frame();

        // SAFETY: Caller guarantees a current GLES3 context on this thread.
        let (fbo, tex) = unsafe {
            let tex = create_rgba8_texture(&self.gl, width, height)?;
            let fbo = match self.gl.create_framebuffer() {
                Ok(fbo) => fbo,
                Err(e) => {
                    self.gl.delete_texture(tex);
                    return Err(EngineError::Gpu(format!("create_framebuffer: {e}")));
                }
            };
            if let Err(err) = attach_and_check_fbo(&self.gl, fbo, tex) {
                self.gl.delete_framebuffer(fbo);
                self.gl.delete_texture(tex);
                return Err(err);
            }
            (fbo, tex)
        };

        let mut atlas = text.atlas_upload();

        // SAFETY: `fbo` is complete and bound in the active GLES3 context.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.viewport(0, 0, wi, hi);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.clear_color(
                backdrop.r * backdrop.a,
                backdrop.g * backdrop.a,
                backdrop.b * backdrop.a,
                backdrop.a,
            );
            gl.clear(glow::COLOR_BUFFER_BIT);
            atlas.upload(gl);
        }

        self.render_batches(Some(fbo), width, height, None, draw_list, &mut atlas);

        let row_bytes = (width as usize).saturating_mul(4);
        let byte_len = row_bytes.saturating_mul(height as usize);
        let mut raw = vec![0u8; byte_len];

        // SAFETY: `fbo` is a valid RGBA8 framebuffer of size `(wi, hi)` and `raw`
        // holds exactly `width * height * 4` bytes with `PACK_ALIGNMENT = 1`.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.disable(glow::SCISSOR_TEST);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.read_pixels(
                0,
                0,
                wi,
                hi,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut raw)),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(fbo);
            gl.delete_texture(tex);
            self.layer_cache.evict_stale(gl);
        }

        // Flip rows vertically (GL bottom-left → top-left) and un-premultiply RGB.
        let mut out = vec![0u8; byte_len];
        for y in 0..height as usize {
            let src_row = (height as usize - 1 - y) * row_bytes;
            let dst_row = y * row_bytes;
            for x in 0..width as usize {
                let s = src_row + x * 4;
                let d = dst_row + x * 4;
                let a = raw[s + 3];
                if a == 0 {
                    out[d..d + 4].copy_from_slice(&[0, 0, 0, 0]);
                } else if a == 255 {
                    out[d..d + 4].copy_from_slice(&raw[s..s + 4]);
                } else {
                    let au = u32::from(a);
                    let unpremul =
                        |c: u8| -> u8 { ((u32::from(c) * 255 + au / 2) / au).min(255) as u8 };
                    out[d] = unpremul(raw[s]);
                    out[d + 1] = unpremul(raw[s + 1]);
                    out[d + 2] = unpremul(raw[s + 2]);
                    out[d + 3] = a;
                }
            }
        }
        Ok(out)
    }

    /// Execute `draw_list`'s batches into `target_fbo` (`None` = the default
    /// framebuffer of the current EGL surface) with viewport `(w, h)`.
    ///
    /// `clip_damage` intersects every batch's scissor for partial-damage
    /// repaints; offscreen FBO sub-renders always pass `None` (they repaint the
    /// full cached layer texture on a cache miss).
    fn render_batches(
        &mut self,
        target_fbo: Option<glow::Framebuffer>,
        w: u32,
        h: u32,
        clip_damage: Option<ScissorRect>,
        draw_list: &DrawList,
        atlas: &mut AtlasUpload<'_>,
    ) {
        let wi = i32::try_from(w.max(1)).unwrap_or(1);
        let hi = i32::try_from(h.max(1)).unwrap_or(1);
        // SAFETY: Valid GLES3 context is current and `target_fbo` is bound.
        unsafe {
            for batch in &draw_list.batches {
                match batch {
                    DrawBatch::Quads {
                        scissor,
                        edge_fade,
                        instances,
                    } if !instances.is_empty() => {
                        self.apply_scissor(hi, intersect_scissor(*scissor, clip_damage));
                        self.draw_quads_inner(w, h, *edge_fade, atlas, instances);
                    }
                    DrawBatch::Glyphs {
                        scissor,
                        edge_fade,
                        instances,
                    } if !instances.is_empty() => {
                        self.apply_scissor(hi, intersect_scissor(*scissor, clip_damage));
                        self.draw_glyphs_inner(w, h, *edge_fade, atlas, instances);
                    }
                    DrawBatch::Images {
                        image_id,
                        crossfade_to,
                        scissor,
                        edge_fade,
                        instances,
                    } if !instances.is_empty() => {
                        // Skip batches whose texture hasn't been uploaded yet
                        // (e.g. a view referencing an ImageId the app never
                        // inserted) without panicking or raising GL errors.
                        if let Some(entry) = self.image_textures.get(image_id) {
                            let tex0 = entry.tex;
                            let tex1 = crossfade_to
                                .and_then(|to| self.image_textures.get(&to))
                                .map(|e| e.tex);
                            self.apply_scissor(hi, intersect_scissor(*scissor, clip_damage));
                            self.draw_images_inner(w, h, *edge_fade, tex0, tex1, instances);
                        }
                    }
                    DrawBatch::CachedLayer {
                        key,
                        width,
                        height,
                        content_hash,
                        dst,
                        opacity,
                        rotation,
                        scissor,
                        edge_fade,
                        content,
                    } => {
                        if !self
                            .layer_cache
                            .is_valid(*key, *width, *height, *content_hash)
                        {
                            // SAFETY: `self.gl` is the active GLES3 context.
                            match self.layer_cache.acquire(
                                &self.gl,
                                *key,
                                *width,
                                *height,
                                *content_hash,
                            ) {
                                Ok(entry) => {
                                    // Grab the FBO handle before recursing so
                                    // the `&LayerEntry` borrow ends here.
                                    let fbo = entry.fbo;
                                    let fw = *width;
                                    let fh = *height;
                                    {
                                        let gl = &self.gl;
                                        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                                        gl.viewport(
                                            0,
                                            0,
                                            i32::try_from(fw.max(1)).unwrap_or(1),
                                            i32::try_from(fh.max(1)).unwrap_or(1),
                                        );
                                        gl.disable(glow::SCISSOR_TEST);
                                        gl.clear(glow::COLOR_BUFFER_BIT);
                                    }
                                    self.render_batches(Some(fbo), fw, fh, None, content, atlas);
                                    // Restore the outer target + viewport.
                                    let gl = &self.gl;
                                    gl.bind_framebuffer(glow::FRAMEBUFFER, target_fbo);
                                    gl.viewport(0, 0, wi, hi);
                                }
                                Err(e) => {
                                    tracing::error!(key, %e, "layer acquire failed");
                                }
                            }
                        }
                        if let Some(entry) = self.layer_cache.get(*key) {
                            let tex = entry.tex;
                            self.apply_scissor(hi, intersect_scissor(*scissor, clip_damage));
                            // Composite the premultiplied FBO texture. uv0's
                            // negative vh flips Y: OpenGL FBO row 0 (v=0) is
                            // the logical bottom of our top-left-origin frame.
                            let inst = ImageInstance {
                                dst: *dst,
                                radii: [0.0; 4],
                                uv0: [0.0, 1.0, 1.0, -1.0],
                                uv1: [0.0, 0.0, 1.0, 1.0],
                                border: [0.0; 4],
                                misc: [IMAGE_CLIP_ROUNDED, 0.0, 0.0, *opacity],
                                fx: [0.0, 0.0, 0.0, 1.0],
                                xf: [*rotation, 0.0, 0.0, 0.0],
                            };
                            self.draw_images_inner(
                                w,
                                h,
                                *edge_fade,
                                tex,
                                None,
                                std::slice::from_ref(&inst),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    unsafe fn apply_scissor(&self, viewport_h: i32, scissor: Option<ScissorRect>) {
        let gl = &self.gl;
        // SAFETY: Caller holds a current GLES3 context.
        unsafe {
            if let Some(sc) = scissor {
                gl.enable(glow::SCISSOR_TEST);
                // Convert top-left origin to GL bottom-left origin.
                let gl_y = viewport_h - (sc.y + sc.h);
                gl.scissor(sc.x, gl_y, sc.w.max(0), sc.h.max(0));
            } else {
                gl.disable(glow::SCISSOR_TEST);
            }
        }
    }

    unsafe fn draw_quads_inner(
        &self,
        w: u32,
        h: u32,
        edge_fade: Option<EdgeFade>,
        atlas: &AtlasUpload<'_>,
        quads: &[QuadInstance],
    ) {
        let gl = &self.gl;
        let ef = edge_fade.unwrap_or_default();
        // SAFETY: Caller holds a current GLES3 context and `quads` is non-empty.
        unsafe {
            gl.use_program(Some(self.quad_prog));
            if let Some(loc) = &self.view_loc_quad {
                gl.uniform_2_f32(Some(loc), w as f32, h as f32);
            }
            if let Some(loc) = &self.corner_lut_loc {
                gl.uniform_1_i32(Some(loc), 2);
            }
            if let Some(loc) = &self.round_rect_loc_quad {
                let r = ef.round.rect;
                gl.uniform_4_f32(Some(loc), r[0], r[1], r[2], r[3]);
            }
            if let Some(loc) = &self.round_radii_loc_quad {
                let r = ef.round.radii;
                gl.uniform_4_f32(Some(loc), r[0], r[1], r[2], r[3]);
            }
            if let Some(loc) = &self.fade_rect_loc_quad {
                gl.uniform_4_f32(Some(loc), ef.rect[0], ef.rect[1], ef.rect[2], ef.rect[3]);
            }
            if let Some(loc) = &self.fade_widths_loc_quad {
                gl.uniform_4_f32(
                    Some(loc),
                    ef.widths[0],
                    ef.widths[1],
                    ef.widths[2],
                    ef.widths[3],
                );
            }
            if let Some(loc) = &self.ramp_loc_quad {
                gl.uniform_1_i32(Some(loc), 3);
            }
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.corner_lut_tex));
            gl.active_texture(glow::TEXTURE3);
            gl.bind_texture(glow::TEXTURE_2D, atlas.ramp_tex());
            gl.bind_vertex_array(Some(self.vao));
            self.bind_instance_attribs(
                self.quad_bo,
                as_bytes(quads),
                std::mem::size_of::<QuadInstance>(),
                1,
                6,
            );
            gl.draw_arrays_instanced(
                glow::TRIANGLE_STRIP,
                0,
                4,
                i32::try_from(quads.len()).unwrap_or(0),
            );
            gl.bind_vertex_array(None);
        }
    }

    unsafe fn draw_glyphs_inner(
        &self,
        w: u32,
        h: u32,
        edge_fade: Option<EdgeFade>,
        atlas: &AtlasUpload<'_>,
        glyphs: &[GlyphInstance],
    ) {
        let gl = &self.gl;
        let ef = edge_fade.unwrap_or_default();
        // SAFETY: Caller holds a current GLES3 context and `glyphs` is non-empty.
        unsafe {
            gl.use_program(Some(self.glyph_prog));
            if let Some(loc) = &self.view_loc_glyph {
                gl.uniform_2_f32(Some(loc), w as f32, h as f32);
            }
            if let Some(loc) = &self.mask_loc {
                gl.uniform_1_i32(Some(loc), 0);
            }
            if let Some(loc) = &self.bitmap_loc {
                gl.uniform_1_i32(Some(loc), 1);
            }
            if let Some(loc) = &self.round_rect_loc_glyph {
                let r = ef.round.rect;
                gl.uniform_4_f32(Some(loc), r[0], r[1], r[2], r[3]);
            }
            if let Some(loc) = &self.round_radii_loc_glyph {
                let r = ef.round.radii;
                gl.uniform_4_f32(Some(loc), r[0], r[1], r[2], r[3]);
            }
            if let Some(loc) = &self.fade_rect_loc_glyph {
                gl.uniform_4_f32(Some(loc), ef.rect[0], ef.rect[1], ef.rect[2], ef.rect[3]);
            }
            if let Some(loc) = &self.fade_widths_loc_glyph {
                gl.uniform_4_f32(
                    Some(loc),
                    ef.widths[0],
                    ef.widths[1],
                    ef.widths[2],
                    ef.widths[3],
                );
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, atlas.mask_tex());
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, atlas.bitmap_tex());
            if let Some(loc) = &self.ramp_loc_glyph {
                gl.uniform_1_i32(Some(loc), 3);
            }
            gl.active_texture(glow::TEXTURE3);
            gl.bind_texture(glow::TEXTURE_2D, atlas.ramp_tex());
            gl.bind_vertex_array(Some(self.vao));
            self.bind_instance_attribs(
                self.glyph_bo,
                as_bytes(glyphs),
                std::mem::size_of::<GlyphInstance>(),
                1,
                4,
            );
            gl.draw_arrays_instanced(
                glow::TRIANGLE_STRIP,
                0,
                4,
                i32::try_from(glyphs.len()).unwrap_or(0),
            );
            gl.bind_vertex_array(None);
        }
    }

    /// Draw `images` from `tex0`, crossfading into `tex1` where there is one.
    unsafe fn draw_images_inner(
        &self,
        w: u32,
        h: u32,
        edge_fade: Option<EdgeFade>,
        tex0: glow::Texture,
        tex1: Option<glow::Texture>,
        images: &[ImageInstance],
    ) {
        let gl = &self.gl;
        let ef = edge_fade.unwrap_or_default();
        // SAFETY: Caller holds a current GLES3 context and `images` is non-empty.
        unsafe {
            gl.use_program(Some(self.image_prog));
            if let Some(loc) = &self.view_loc_image {
                gl.uniform_2_f32(Some(loc), w as f32, h as f32);
            }
            if let Some(loc) = &self.tex0_loc {
                gl.uniform_1_i32(Some(loc), 0);
            }
            if let Some(loc) = &self.tex1_loc {
                gl.uniform_1_i32(Some(loc), 1);
            }
            if let Some(loc) = &self.has_tex1_loc {
                gl.uniform_1_f32(Some(loc), if tex1.is_some() { 1.0 } else { 0.0 });
            }
            if let Some(loc) = &self.image_lut_loc {
                gl.uniform_1_i32(Some(loc), 2);
            }
            if let Some(loc) = &self.round_rect_loc_image {
                let r = ef.round.rect;
                gl.uniform_4_f32(Some(loc), r[0], r[1], r[2], r[3]);
            }
            if let Some(loc) = &self.round_radii_loc_image {
                let r = ef.round.radii;
                gl.uniform_4_f32(Some(loc), r[0], r[1], r[2], r[3]);
            }
            if let Some(loc) = &self.fade_rect_loc_image {
                gl.uniform_4_f32(Some(loc), ef.rect[0], ef.rect[1], ef.rect[2], ef.rect[3]);
            }
            if let Some(loc) = &self.fade_widths_loc_image {
                gl.uniform_4_f32(
                    Some(loc),
                    ef.widths[0],
                    ef.widths[1],
                    ef.widths[2],
                    ef.widths[3],
                );
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex0));
            gl.active_texture(glow::TEXTURE1);
            // Something must be bound to the sampler even when unused.
            gl.bind_texture(glow::TEXTURE_2D, Some(tex1.unwrap_or(tex0)));
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.corner_lut_tex));
            gl.bind_vertex_array(Some(self.vao));
            self.bind_instance_attribs(
                self.image_bo,
                as_bytes(images),
                std::mem::size_of::<ImageInstance>(),
                1,
                8,
            );
            gl.draw_arrays_instanced(
                glow::TRIANGLE_STRIP,
                0,
                4,
                i32::try_from(images.len()).unwrap_or(0),
            );
            gl.bind_vertex_array(None);
        }
    }

    unsafe fn bind_instance_attribs(
        &self,
        bo: glow::Buffer,
        data: &[u8],
        stride: usize,
        first_attr: u32,
        count: u32,
    ) {
        let gl = &self.gl;
        let stride_i32 = i32::try_from(stride).unwrap_or(0);
        // SAFETY: `self.vao` is bound; `stride` and `count` match the instance
        // struct (`QuadInstance` / `GlyphInstance` / `ImageInstance`).
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(bo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, data, glow::STREAM_DRAW);
            for i in 0..count {
                let attr = first_attr + i;
                let offset = i.cast_signed() * 16;
                gl.enable_vertex_attrib_array(attr);
                gl.vertex_attrib_pointer_f32(attr, 4, glow::FLOAT, false, stride_i32, offset);
                gl.vertex_attrib_divisor(attr, 1);
            }
            // Disable any higher instance attribs left enabled by a previous
            // program (e.g. IMAGE's 7..=8) so stale buffer references can never
            // trip draw-time validation or leak into another pass's VAO state.
            for attr in (first_attr + count)..=MAX_INSTANCE_ATTR {
                gl.disable_vertex_attrib_array(attr);
            }
        }
    }
}

/// Intersect two optional scissor rects (top-left origin physical px).
fn intersect_scissor(a: Option<ScissorRect>, b: Option<ScissorRect>) -> Option<ScissorRect> {
    match (a, b) {
        (Some(a), Some(b)) => {
            let x0 = a.x.max(b.x);
            let y0 = a.y.max(b.y);
            let x1 = a.x.saturating_add(a.w).min(b.x.saturating_add(b.w));
            let y1 = a.y.saturating_add(a.h).min(b.y.saturating_add(b.h));
            Some(ScissorRect {
                x: x0,
                y: y0,
                w: (x1 - x0).max(0),
                h: (y1 - y0).max(0),
            })
        }
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: Best-effort cleanup of GL objects when the engine shuts down.
        unsafe {
            self.layer_cache.clear(&self.gl);
            for (_, entry) in self.image_textures.drain() {
                self.gl.delete_texture(entry.tex);
            }
            self.gl.delete_texture(self.corner_lut_tex);
            self.gl.delete_buffer(self.unit_vbo);
            self.gl.delete_buffer(self.quad_bo);
            self.gl.delete_buffer(self.glyph_bo);
            self.gl.delete_buffer(self.image_bo);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.quad_prog);
            self.gl.delete_program(self.glyph_prog);
            self.gl.delete_program(self.image_prog);
        }
    }
}

unsafe fn compile_program(
    gl: &glow::Context,
    vs_src: &str,
    fs_src: &str,
) -> Result<glow::Program, EngineError> {
    // SAFETY: Caller holds a current GLES3 context.
    unsafe {
        let compile = |kind, src| -> Result<glow::Shader, EngineError> {
            let shader = gl
                .create_shader(kind)
                .map_err(|e| EngineError::Gpu(format!("create_shader: {e}")))?;
            gl.shader_source(shader, src);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let log = gl.get_shader_info_log(shader);
                gl.delete_shader(shader);
                return Err(EngineError::Gpu(format!("shader compile failed: {log}")));
            }
            Ok(shader)
        };
        let vs = compile(glow::VERTEX_SHADER, vs_src)?;
        let fs = compile(glow::FRAGMENT_SHADER, fs_src)?;
        let prog = gl
            .create_program()
            .map_err(|e| EngineError::Gpu(format!("create_program: {e}")))?;
        gl.attach_shader(prog, vs);
        gl.attach_shader(prog, fs);
        gl.link_program(prog);
        let linked = gl.get_program_link_status(prog);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        if !linked {
            let log = gl.get_program_info_log(prog);
            gl.delete_program(prog);
            return Err(EngineError::Gpu(format!("program link failed: {log}")));
        }
        Ok(prog)
    }
}

fn as_bytes<T>(slice: &[T]) -> &[u8] {
    // SAFETY: Used strictly for `#[repr(C)]` plain-old-data f32 structs/arrays with no padding.
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}
