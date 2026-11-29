//! Gradient ramp texture: one 256-texel premultiplied row per distinct
//! gradient stop list, LRU-recycled.

use std::collections::HashMap;

use glow::HasContext;

use crate::vector::Gradient;

pub(super) const RAMP_WIDTH: usize = 256;
pub(super) const RAMP_ROWS: usize = 64;

#[derive(Debug)]
pub(super) struct RampAtlas {
    pub tex: Option<glow::Texture>,
    pixels: Vec<u8>,
    rows: HashMap<u64, (u16, u64)>,
    /// Row index → owning stops hash (for LRU eviction).
    owners: Vec<Option<u64>>,
    dirty: bool,
}

impl RampAtlas {
    pub fn new() -> Self {
        Self {
            tex: None,
            pixels: vec![0; RAMP_WIDTH * RAMP_ROWS * 4],
            rows: HashMap::new(),
            owners: vec![None; RAMP_ROWS],
            dirty: true,
        }
    }

    /// Row holding `g`'s ramp, baking it on first use this lifetime.
    pub fn row(&mut self, g: &Gradient, frame: u64) -> f32 {
        let key = g.stops_hash();
        if let Some(entry) = self.rows.get_mut(&key) {
            entry.1 = frame;
            return f32::from(entry.0);
        }
        let row = self
            .owners
            .iter()
            .position(Option::is_none)
            .unwrap_or_else(|| {
                // Evict the least recently used row (possibly one used this
                // frame if more than RAMP_ROWS gradients are live: rare and
                // only miscolors until the next frame).
                let (&victim, _) = self
                    .rows
                    .iter()
                    .min_by_key(|(_, (_, last))| *last)
                    .expect("full ramp atlas has rows");
                let (row, _) = self.rows.remove(&victim).expect("victim present");
                usize::from(row)
            });
        let start = row * RAMP_WIDTH * 4;
        g.bake_ramp(&mut self.pixels[start..start + RAMP_WIDTH * 4]);
        self.owners[row] = Some(key);
        let row16 = u16::try_from(row).unwrap_or(0);
        self.rows.insert(key, (row16, frame));
        self.dirty = true;
        f32::from(row16)
    }

    #[allow(unsafe_code)]
    pub fn upload(&mut self, gl: &glow::Context) {
        let w = i32::try_from(RAMP_WIDTH).unwrap_or(256);
        let h = i32::try_from(RAMP_ROWS).unwrap_or(64);
        // SAFETY: Valid GLES3 context is current on the calling thread.
        unsafe {
            if self.tex.is_none() {
                let Ok(t) = gl.create_texture() else {
                    tracing::error!("create gradient ramp texture failed");
                    return;
                };
                gl.active_texture(glow::TEXTURE3);
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                for (p, v) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, p, v.cast_signed());
                }
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8.cast_signed(),
                    w,
                    h,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&self.pixels)),
                );
                self.tex = Some(t);
                self.dirty = false;
                return;
            }
            if !self.dirty {
                return;
            }
            gl.active_texture(glow::TEXTURE3);
            gl.bind_texture(glow::TEXTURE_2D, self.tex);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                w,
                h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&self.pixels)),
            );
            self.dirty = false;
        }
    }
}
