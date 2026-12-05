//! Gradient ramp texture: one 256-texel premultiplied row per distinct
//! gradient stop list, LRU-recycled.

use std::collections::HashMap;

use glow::HasContext;

use crate::vector::Gradient;

pub(super) const RAMP_WIDTH: usize = 256;
/// Rows to start with; the texture doubles when one frame needs more.
const RAMP_ROWS: usize = 64;
/// Past this, a frame with more gradients than rows reuses one of its own.
const MAX_RAMP_ROWS: usize = 1024;

#[derive(Debug)]
pub(super) struct RampAtlas {
    pub tex: Option<glow::Texture>,
    pixels: Vec<u8>,
    rows: HashMap<u64, (u16, u64)>,
    /// Row index → owning stops hash (for LRU eviction).
    owners: Vec<Option<u64>>,
    dirty: bool,
    /// The texture is smaller than the rows: make it again.
    grown: bool,
    /// Bumped whenever an existing row is evicted and overwritten.
    pub reuse_gen: u64,
}

impl RampAtlas {
    pub fn new() -> Self {
        Self {
            tex: None,
            pixels: vec![0; RAMP_WIDTH * RAMP_ROWS * 4],
            rows: HashMap::new(),
            owners: vec![None; RAMP_ROWS],
            dirty: true,
            grown: false,
            reuse_gen: 0,
        }
    }

    fn rows_held(&self) -> usize {
        self.owners.len()
    }

    /// Twice the rows, the ones held kept where they are.
    fn grow(&mut self) -> Option<usize> {
        let held = self.rows_held();
        if held >= MAX_RAMP_ROWS {
            return None;
        }
        let rows = (held * 2).min(MAX_RAMP_ROWS);
        self.pixels.resize(RAMP_WIDTH * rows * 4, 0);
        self.owners.resize(rows, None);
        self.grown = true;
        tracing::debug!(rows, "gradient ramp texture grew");
        Some(held)
    }

    /// Row holding `g`'s ramp, baking it on first use this lifetime.
    pub fn row(&mut self, g: &Gradient, frame: u64) -> f32 {
        let key = g.stops_hash();
        if let Some(entry) = self.rows.get_mut(&key) {
            entry.1 = frame;
            return f32::from(entry.0);
        }
        let free = self.owners.iter().position(Option::is_none);
        let row = free.unwrap_or_else(|| {
            let (&victim, &(_, last)) = self
                .rows
                .iter()
                .min_by_key(|(_, (_, last))| *last)
                .expect("full ramp atlas has rows");
            // A row this frame has drawn with already would change colour
            // under it: grow instead, while there is room.
            if last == frame
                && let Some(row) = self.grow()
            {
                return row;
            }
            let (row, _) = self.rows.remove(&victim).expect("victim present");
            self.reuse_gen = self.reuse_gen.wrapping_add(1);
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

    #[allow(unsafe_code, reason = "GL texture upload")]
    pub fn upload(&mut self, gl: &glow::Context) {
        let w = i32::try_from(RAMP_WIDTH).unwrap_or(256);
        let h = i32::try_from(self.rows_held()).unwrap_or(64);
        // SAFETY: Valid GLES3 context is current on the calling thread.
        unsafe {
            if self.grown {
                self.grown = false;
                if let Some(old) = self.tex.take() {
                    gl.delete_texture(old);
                }
            }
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
