//! Text shaping (`cosmic-text`) and rasterized glyph atlas (`swash`).
//!
//! Features generation-based LRU eviction / atlas reset so long-running desktop
//! sessions and animated panels never exhaust glyph atlas space, plus a bounded
//! shaped-run cache and cursor-offset measurement for `TextInput`.
//!
//! Font glyphs and vector path masks live in separate R8 atlases, so charts
//! that re-rasterize every tick never evict text glyphs.
//!
//! The live runtime starts on [`TextEngine::embedded_only`] (Triton's own
//! fonts, no system scan) and swaps in the full system database with
//! [`TextEngine::install_font_system`] once a background thread has built it.

#![allow(
    unsafe_code,
    reason = "GL texture creation/upload via `glow::HasContext`"
)]

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FeatureTag, FontFeatures, FontSystem, Metrics, PhysicalGlyph,
    Shaping, SwashCache, SwashContent, Weight,
};
use etagere::{AllocId, AtlasAllocator, size2};
use glow::HasContext;

use crate::gpu::GlyphInstance;
use crate::style::{FontSpec, Rgba};
use crate::vector::Gradient;

mod ramp;

/// Atlas cache key: a font glyph or a rasterized vector path mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AtlasKey {
    Glyph(CacheKey),
    Path(u64),
}

/// Largest path mask (texels per side) that fits the path atlas with padding.
pub const MAX_PATH_MASK: u32 = PATH_ATLAS_SIZE - 2 * ATLAS_PAD;

/// A rasterized coverage mask placed in the path mask atlas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskSlot {
    /// Normalized atlas UV rect `[u, v, w, h]`.
    pub uv: [f32; 4],
    /// Mask origin relative to the rasterization origin, in texels.
    pub left: i32,
    pub top: i32,
    /// Mask size in texels.
    pub width: u32,
    pub height: u32,
}

const MASK_ATLAS_SIZE: u32 = 1024;
const BITMAP_ATLAS_SIZE: u32 = 512;
/// Vector path masks (icons, charts): their own atlas, apart from text.
const PATH_ATLAS_SIZE: u32 = 1024;
const ATLAS_PAD: u32 = 1;
/// Shaped runs and ellipsized strings kept, each, before trimming.
const MAX_CACHED_RUNS: usize = 512;
/// Frames an entry may go unused before a trim drops it first.
const RUN_IDLE_FRAMES: u64 = 120;
/// Glyphs known to have no pixels (spaces) kept before the set is cleared.
const MAX_BLANK_GLYPHS: usize = 4096;

/// Metrics returned for a shaped text run.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
}

struct CachedRun {
    buffer: Buffer,
    width: f32,
    height: f32,
    last_frame: u64,
}

/// An [`TextEngine::ellipsize`] result and the frame that last used it.
#[derive(Debug)]
struct CachedEllipsis {
    text: String,
    last_frame: u64,
}

impl std::fmt::Debug for CachedRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedRun")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("last_frame", &self.last_frame)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
struct GlyphSlot {
    alloc_id: AllocId,
    texel: [u32; 4],
    left: i32,
    top: i32,
    is_color: bool,
    last_frame: u64,
}

/// Where and how [`TextEngine::layout_glyphs`] draws a run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphPen {
    /// Top-left of the text box, logical px.
    pub origin: (f32, f32),
    /// Logical to buffer pixels.
    pub scale: f32,
    pub color: Rgba,
    pub opacity: f32,
}

struct GlyphAtlas {
    size: u32,
    bpp: usize,
    tex: Option<glow::Texture>,
    pixels: Vec<u8>,
    allocator: AtlasAllocator,
    slots: HashMap<AtlasKey, GlyphSlot>,
    dirty: Vec<[u32; 4]>,
    full_upload_needed: bool,
    /// Number of times this atlas reset after filling up (useful for telemetry/tests).
    resets: u64,
    /// Bumped whenever an existing slot is evicted or the atlas resets, so
    /// damage diffing cannot treat a reused UV rect with new pixels as identical.
    reuse_gen: u64,
    /// Full of glyphs the frame in progress uses: reset before the next one,
    /// never under this one, whose earlier glyphs point into it.
    reset_pending: bool,
    /// Reset at the start of this frame: another reset would not help.
    fresh: bool,
}

impl std::fmt::Debug for GlyphAtlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlyphAtlas")
            .field("size", &self.size)
            .field("bpp", &self.bpp)
            .field("tex", &self.tex)
            .field("slots", &self.slots.len())
            .field("dirty", &self.dirty.len())
            .field("full_upload_needed", &self.full_upload_needed)
            .field("resets", &self.resets)
            .field("reset_pending", &self.reset_pending)
            .finish_non_exhaustive()
    }
}

impl GlyphAtlas {
    fn new(size: u32, bpp: usize) -> Self {
        let size_i32 = size.cast_signed();
        Self {
            size,
            bpp,
            tex: None,
            pixels: vec![0; (size * size) as usize * bpp],
            allocator: AtlasAllocator::new(size2(size_i32, size_i32)),
            slots: HashMap::new(),
            dirty: Vec::new(),
            full_upload_needed: true,
            resets: 0,
            reuse_gen: 0,
            reset_pending: false,
            fresh: false,
        }
    }

    /// Before a frame: the reset a full atlas asked for.
    fn begin_frame(&mut self) {
        self.fresh = std::mem::take(&mut self.reset_pending);
        if self.fresh {
            self.reset();
        }
    }

    fn alloc(&mut self, w: u32, h: u32) -> Option<(AllocId, [u32; 4])> {
        if w == 0 || h == 0 || w + 2 * ATLAS_PAD > self.size || h + 2 * ATLAS_PAD > self.size {
            return None;
        }
        let alloc_w = (w + 2 * ATLAS_PAD).cast_signed();
        let alloc_h = (h + 2 * ATLAS_PAD).cast_signed();
        let alloc = self.allocator.allocate(size2(alloc_w, alloc_h))?;
        let pad_x = alloc.rectangle.min.x.cast_unsigned();
        let pad_y = alloc.rectangle.min.y.cast_unsigned();
        let pad_rect = [pad_x, pad_y, w + 2 * ATLAS_PAD, h + 2 * ATLAS_PAD];
        let rect = [pad_x + ATLAS_PAD, pad_y + ATLAS_PAD, w, h];
        self.clear_rect(pad_rect);
        self.dirty.push(pad_rect);
        Some((alloc.id, rect))
    }

    fn clear_rect(&mut self, [rx, ry, rw, rh]: [u32; 4]) {
        let aw = self.size as usize;
        let bpp = self.bpp;
        for row in 0..rh {
            let di = (((ry + row) as usize) * aw + rx as usize) * bpp;
            self.pixels[di..di + (rw as usize) * bpp].fill(0);
        }
    }

    /// Allocate space for a glyph, trying targeted LRU eviction of cold slots
    /// (`last_frame < current_frame`) in batches. When every glyph left is in
    /// use this frame, the glyph is left out and the atlas resets before the
    /// next frame, which [`TextEngine::wants_another_frame`] asks for.
    fn alloc_with_eviction(
        &mut self,
        w: u32,
        h: u32,
        current_frame: u64,
        is_color: bool,
    ) -> Option<(AllocId, [u32; 4])> {
        if let Some(res) = self.alloc(w, h) {
            return Some(res);
        }

        // Targeted LRU eviction: collect cold slots sorted oldest-first and evict
        // in 25% batches until allocation succeeds or no cold slots remain.
        let mut cold: Vec<(AtlasKey, u64)> = self
            .slots
            .iter()
            .filter(|(_, slot)| slot.last_frame < current_frame)
            .map(|(&key, slot)| (key, slot.last_frame))
            .collect();
        cold.sort_unstable_by_key(|&(_, last_frame)| last_frame);

        if !cold.is_empty() {
            let batch_size = (cold.len() / 4).max(1);
            let mut evicted = 0usize;
            for chunk in cold.chunks(batch_size) {
                for &(key, _) in chunk {
                    if let Some(slot) = self.slots.remove(&key) {
                        self.allocator.deallocate(slot.alloc_id);
                        evicted += 1;
                    }
                }
                if evicted > 0 {
                    self.reuse_gen = self.reuse_gen.wrapping_add(1);
                }
                if let Some(res) = self.alloc(w, h) {
                    tracing::debug!(
                        is_color,
                        evicted,
                        remaining = self.slots.len(),
                        "evicted cold glyphs from atlas"
                    );
                    return Some(res);
                }
            }
        }

        // Fragmentation, or every slot is used in `current_frame`. A frame that
        // fills a fresh atlas alone would only fill it again.
        if !self.fresh {
            tracing::debug!(
                is_color,
                "glyph atlas full; resetting before the next frame"
            );
            self.reset_pending = true;
        }
        None
    }

    /// Clear all slots and reset the atlas allocator. Keeps the GL texture
    /// allocation intact and marks it for a clean re-upload.
    fn reset(&mut self) {
        self.pixels.fill(0);
        self.allocator.clear();
        self.slots.clear();
        self.dirty.clear();
        self.full_upload_needed = true;
        self.resets += 1;
        self.reuse_gen = self.reuse_gen.wrapping_add(1);
    }

    fn write_pixels(&mut self, rect: [u32; 4], data: &[u8], is_color: bool) {
        let [rx, ry, rw, rh] = rect;
        let aw = self.size as usize;
        if is_color {
            for row in 0..rh {
                for col in 0..rw {
                    let si = ((row * rw + col) * 4) as usize;
                    let di = (((ry + row) as usize) * aw + (rx + col) as usize) * 4;
                    // swash Color content is BGRA -> convert to RGBA
                    self.pixels[di] = data[si + 2];
                    self.pixels[di + 1] = data[si + 1];
                    self.pixels[di + 2] = data[si];
                    self.pixels[di + 3] = data[si + 3];
                }
            }
        } else {
            for row in 0..rh {
                let si = (row * rw) as usize;
                let di = ((ry + row) as usize) * aw + rx as usize;
                self.pixels[di..di + rw as usize].copy_from_slice(&data[si..si + rw as usize]);
            }
        }
    }

    fn upload(&mut self, gl: &glow::Context, unit: u32) {
        let (internal, format) = if self.bpp == 1 {
            (glow::R8.cast_signed(), glow::RED)
        } else {
            (glow::RGBA8.cast_signed(), glow::RGBA)
        };
        let size_i32 = self.size.cast_signed();
        // SAFETY: Valid GLES3 context is current on the calling thread.
        unsafe {
            if self.tex.is_none() {
                // A lost context or no memory: no text this frame, not a
                // dead shell. The next upload tries again.
                let Ok(t) = gl.create_texture() else {
                    tracing::error!("create glyph atlas texture failed");
                    return;
                };
                gl.active_texture(unit);
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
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
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    internal,
                    size_i32,
                    size_i32,
                    0,
                    format,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&self.pixels)),
                );
                self.full_upload_needed = false;
                self.tex = Some(t);
            }
            let Some(tex) = self.tex else {
                return;
            };

            gl.active_texture(unit);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);

            if self.full_upload_needed {
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    size_i32,
                    size_i32,
                    format,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&self.pixels)),
                );
                self.full_upload_needed = false;
                self.dirty.clear();
                return;
            }

            // One call per dirty rect: UNPACK_ROW_LENGTH strides the CPU
            // mirror so the rect uploads straight out of `pixels`.
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, size_i32);
            for [x, y, w, h] in self.dirty.drain(..) {
                let bpp = self.bpp;
                let off = ((y * self.size + x) as usize) * bpp;
                let end = off + (((h - 1) * self.size + w) as usize) * bpp;
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    x.cast_signed(),
                    y.cast_signed(),
                    w.cast_signed(),
                    h.cast_signed(),
                    format,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&self.pixels[off..end])),
                );
            }
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
        }
    }
}

/// Handle handed to [`crate::gpu::Gpu::render`] for uploading dirty glyph tiles.
pub struct AtlasUpload<'a> {
    text: &'a mut TextEngine,
}

impl std::fmt::Debug for AtlasUpload<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad("AtlasUpload { .. }")
    }
}

impl AtlasUpload<'_> {
    pub fn mask_tex(&self) -> Option<glow::Texture> {
        self.text.mask.tex
    }

    pub fn bitmap_tex(&self) -> Option<glow::Texture> {
        self.text.bitmap.tex
    }

    /// Vector path mask atlas (sampled like the text mask, on unit 0).
    pub fn path_mask_tex(&self) -> Option<glow::Texture> {
        self.text.path_mask.tex
    }

    /// Gradient ramp texture (bound on texture unit 3).
    pub fn ramp_tex(&self) -> Option<glow::Texture> {
        self.text.ramps.tex
    }

    pub fn upload(&mut self, gl: &glow::Context) {
        self.text.mask.upload(gl, glow::TEXTURE0);
        self.text.bitmap.upload(gl, glow::TEXTURE1);
        self.text.path_mask.upload(gl, glow::TEXTURE0);
        self.text.ramps.upload(gl);
    }
}

/// Text shaping, font database, and LRU/resettable glyph atlas.
#[derive(Debug)]
pub struct TextEngine {
    font_system: FontSystem,
    swash: SwashCache,
    runs: HashMap<u64, CachedRun>,
    /// `ellipsize` results keyed by run hash and width.
    ellipsized: HashMap<u64, CachedEllipsis>,
    /// Glyphs that rasterize to nothing (spaces, unsupported content), so
    /// they skip `swash` after the first try.
    blank_glyphs: HashSet<CacheKey>,
    mask: GlyphAtlas,
    bitmap: GlyphAtlas,
    /// Vector path masks, apart from `mask` so they never evict text.
    path_mask: GlyphAtlas,
    ramps: ramp::RampAtlas,
    frame_gen: u64,
    /// Reused per-run glyph staging buffer (avoids a per-text allocation).
    physical_scratch: Vec<(PhysicalGlyph, f32, Option<cosmic_text::Color>)>,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    /// Create a text engine with the system fonts and Triton's embedded fonts
    /// (Jost, Google Sans Flex, JetBrains Mono, Triton Symbols Regular, Bold &
    /// Filled). Scanning the system fonts takes a few hundred ms; see
    /// [`Self::embedded_only`] for a start that cannot wait on it.
    pub fn new() -> Self {
        Self::with_font_system(Self::build_full_font_system())
    }

    /// Create a text engine with only Triton's embedded fonts: no system font
    /// scan, so it is ready at once. Text the embedded fonts cannot show
    /// (other scripts, emoji) waits for [`Self::install_font_system`].
    pub fn embedded_only() -> Self {
        let mut db = cosmic_text::fontdb::Database::new();
        load_embedded_fonts(&mut db);
        Self::with_font_system(FontSystem::new_with_locale_and_db(env_locale(), db))
    }

    /// The system fonts and Triton's embedded fonts, for
    /// [`Self::install_font_system`]. Slow (a full system font scan): build
    /// it off the UI thread.
    pub fn build_full_font_system() -> FontSystem {
        let mut font_system = FontSystem::new();
        load_embedded_fonts(font_system.db_mut());
        font_system
    }

    /// Shape with `font_system` from now on. Every shaped run, ellipsized
    /// string and rasterized glyph is dropped, since font ids differ between
    /// databases; the next frame shapes and rasterizes them again. Path masks
    /// and gradient ramps do not depend on fonts and stay.
    pub fn install_font_system(&mut self, font_system: FontSystem) {
        self.font_system = font_system;
        self.swash = SwashCache::new();
        self.runs.clear();
        self.ellipsized.clear();
        self.blank_glyphs.clear();
        self.mask.reset();
        self.bitmap.reset();
    }

    fn with_font_system(font_system: FontSystem) -> Self {
        Self {
            font_system,
            swash: SwashCache::new(),
            runs: HashMap::new(),
            ellipsized: HashMap::new(),
            blank_glyphs: HashSet::new(),
            mask: GlyphAtlas::new(MASK_ATLAS_SIZE, 1),
            bitmap: GlyphAtlas::new(BITMAP_ATLAS_SIZE, 4),
            path_mask: GlyphAtlas::new(PATH_ATLAS_SIZE, 1),
            ramps: ramp::RampAtlas::new(),
            frame_gen: 1,
            physical_scratch: Vec::new(),
        }
    }

    /// Advance the frame generation counter and trim cold cache entries.
    pub fn begin_frame(&mut self) {
        self.frame_gen = self.frame_gen.wrapping_add(1).max(1);
        self.mask.begin_frame();
        self.bitmap.begin_frame();
        self.path_mask.begin_frame();
        trim_lru(&mut self.runs, self.frame_gen, |r| r.last_frame);
        trim_lru(&mut self.ellipsized, self.frame_gen, |e| e.last_frame);
        if self.blank_glyphs.len() > MAX_BLANK_GLYPHS {
            self.blank_glyphs.clear();
        }
    }

    /// Number of cached shaped runs.
    pub fn cached_run_count(&self) -> usize {
        self.runs.len()
    }

    /// Number of cached [`Self::ellipsize`] results.
    pub fn cached_ellipsis_count(&self) -> usize {
        self.ellipsized.len()
    }

    /// The longest prefix of the single-line `text` that fits `max_width`
    /// logical px together with a trailing `…`, cut on a glyph cluster
    /// boundary. Returns `text` unchanged when it already fits. Cached.
    pub fn ellipsize(&mut self, text: &str, spec: &FontSpec, max_width: f32) -> String {
        let key = {
            let mut h = DefaultHasher::new();
            run_hash(text, spec, None).hash(&mut h);
            max_width.to_bits().hash(&mut h);
            h.finish()
        };
        if let Some(e) = self.ellipsized.get_mut(&key) {
            e.last_frame = self.frame_gen;
            return e.text.clone();
        }
        let full = self.measure(text, spec, None).width;
        let out = if full <= max_width + 0.5 {
            text.to_owned()
        } else {
            let ellipsis_w = self.measure("\u{2026}", spec, None).width;
            let budget = max_width - ellipsis_w;
            let prepared = if spec.uppercase {
                text.to_uppercase()
            } else {
                text.to_owned()
            };
            let run_key = self.ensure_shaped(&prepared, spec, None);
            // Glyphs sit in visual order, which in right-to-left text runs
            // from the logical end; the prefix is summed in logical order.
            let mut cut = 0usize;
            if let Some(run) = self.runs.get(&run_key)
                && let Some(line) = run.buffer.layout_runs().next()
            {
                let mut glyphs: Vec<(usize, usize, f32)> =
                    line.glyphs.iter().map(|g| (g.start, g.end, g.w)).collect();
                glyphs.sort_by_key(|&(start, end, _)| (start, end));
                let mut used = 0.0;
                for (_, end, w) in glyphs {
                    if used + w > budget {
                        break;
                    }
                    used += w;
                    cut = cut.max(end);
                }
            }
            let mut cut = cut.min(prepared.len());
            loop {
                while cut > 0 && !prepared.is_char_boundary(cut) {
                    cut -= 1;
                }
                let mut s = prepared[..cut].trim_end().to_owned();
                s.push('\u{2026}');
                // Shaping a shorter run can widen it (joined letters part);
                // step back until it fits.
                if cut == 0 || self.measure(&s, spec, None).width <= max_width + 0.5 {
                    break s;
                }
                cut -= 1;
            }
        };
        self.ellipsized.insert(
            key,
            CachedEllipsis {
                text: out.clone(),
                last_frame: self.frame_gen,
            },
        );
        out
    }

    /// Borrow an [`AtlasUpload`] view for the GPU renderer.
    pub fn atlas_upload(&mut self) -> AtlasUpload<'_> {
        AtlasUpload { text: self }
    }

    /// Monotonic counter bumped whenever any atlas evicts a slot or resets.
    pub fn atlas_reuse_gen(&self) -> u64 {
        self.mask
            .reuse_gen
            .wrapping_add(self.bitmap.reuse_gen)
            .wrapping_add(self.path_mask.reuse_gen)
            .wrapping_add(self.ramps.reuse_gen)
    }

    /// A glyph was left out of the frame just built for want of atlas room;
    /// the next frame has it.
    pub fn wants_another_frame(&self) -> bool {
        self.mask.reset_pending || self.bitmap.reset_pending || self.path_mask.reset_pending
    }

    /// Number of times the mask glyph atlas compacted/reset.
    pub fn mask_atlas_resets(&self) -> u64 {
        self.mask.resets
    }

    /// Number of cached glyphs in the mask atlas.
    pub fn mask_glyph_count(&self) -> usize {
        self.mask.slots.len()
    }

    /// Number of times the vector path mask atlas reset.
    pub fn path_mask_atlas_resets(&self) -> u64 {
        self.path_mask.resets
    }

    /// Number of cached vector path masks.
    pub fn path_mask_count(&self) -> usize {
        self.path_mask.slots.len()
    }

    /// Measure `text` at `spec` within optional `max_width` (logical px).
    pub fn measure(&mut self, text: &str, spec: &FontSpec, max_width: Option<f32>) -> TextMetrics {
        let prepared;
        let s = if spec.uppercase {
            prepared = text.to_uppercase();
            prepared.as_str()
        } else {
            text
        };
        let key = self.ensure_shaped(s, spec, max_width);
        self.runs
            .get(&key)
            .map_or(TextMetrics::default(), |r| TextMetrics {
                width: r.width,
                height: r.height,
            })
    }

    /// Measure the x-advance of the prefix `text[..byte_index]` in logical px.
    /// Used by `TextInput` to place the text caret accurately.
    pub fn measure_caret_x(&mut self, text: &str, byte_index: usize, spec: &FontSpec) -> f32 {
        let clamped = byte_index.min(text.len());
        let mut idx = clamped;
        while idx > 0 && !text.is_char_boundary(idx) {
            idx -= 1;
        }
        if idx == 0 {
            return 0.0;
        }
        self.measure(&text[..idx], spec, None).width
    }

    /// Emit [`GlyphInstance`]s for `text` where and how `pen` says, and return
    /// its size. A glyph with no atlas room this frame is left out; see
    /// [`Self::wants_another_frame`].
    pub fn layout_glyphs(
        &mut self,
        text: &str,
        spec: &FontSpec,
        max_width: Option<f32>,
        pen: GlyphPen,
        out: &mut Vec<GlyphInstance>,
    ) -> TextMetrics {
        let GlyphPen {
            origin: (ox, oy),
            scale,
            color,
            opacity,
        } = pen;
        if text.is_empty() {
            return TextMetrics::default();
        }
        let prepared;
        let s = if spec.uppercase {
            prepared = text.to_uppercase();
            prepared.as_str()
        } else {
            text
        };
        let key = self.ensure_shaped(s, spec, max_width);
        let Some(run) = self.runs.get(&key) else {
            return TextMetrics::default();
        };
        let metrics = TextMetrics {
            width: run.width,
            height: run.height,
        };

        // Quantize the rasterization scale slightly (0.125 steps) during animated
        // scale transitions so springs don't thrash the glyph atlas, while exact
        // glyph positions still use true `scale`.
        let raster_scale = ((scale * 8.0).round() / 8.0).max(0.5);
        let pos_ratio = scale / raster_scale;

        let mut physical = std::mem::take(&mut self.physical_scratch);
        physical.clear();
        for layout_run in run.buffer.layout_runs() {
            for g in layout_run.glyphs {
                let p = g.physical((0.0, 0.0), raster_scale);
                physical.push((p, layout_run.line_y, g.color_opt));
            }
        }

        let color_arr = color.to_array();
        for &(ref p, line_y, color_opt) in &physical {
            let Some(slot) = self.acquire_slot(p.cache_key) else {
                continue;
            };
            let uv_scale = if slot.is_color {
                1.0 / BITMAP_ATLAS_SIZE as f32
            } else {
                1.0 / MASK_ATLAS_SIZE as f32
            };
            let [tx, ty, tw, th] = slot.texel;
            let gx = (ox * scale + (p.x as f32 + slot.left as f32) * pos_ratio).round();
            let gy =
                (oy * scale + line_y * scale + (p.y as f32 - slot.top as f32) * pos_ratio).round();
            out.push(GlyphInstance {
                dst: [gx, gy, tw as f32 * pos_ratio, th as f32 * pos_ratio],
                uv: [
                    tx as f32 * uv_scale,
                    ty as f32 * uv_scale,
                    tw as f32 * uv_scale,
                    th as f32 * uv_scale,
                ],
                color: color_opt.map_or(color_arr, |c| {
                    [
                        f32::from(c.r()) / 255.0,
                        f32::from(c.g()) / 255.0,
                        f32::from(c.b()) / 255.0,
                        f32::from(c.a()) / 255.0 * color_arr[3],
                    ]
                }),
                misc: [f32::from(u8::from(slot.is_color)), opacity, 0.0, 0.0],
            });
        }
        self.physical_scratch = physical;
        metrics
    }

    fn ensure_shaped(&mut self, text: &str, spec: &FontSpec, max_width: Option<f32>) -> u64 {
        let key = run_hash(text, spec, max_width);
        if let Some(run) = self.runs.get_mut(&key) {
            run.last_frame = self.frame_gen;
            return key;
        }
        let metrics = Metrics::new(spec.size.max(1.0), spec.line_height.max(1.0));
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_size(&mut self.font_system, max_width, None);
        let mut attrs = Attrs::new()
            .family(Family::Name(spec.family))
            .weight(Weight(spec.weight));
        if spec.letter_spacing.abs() > 0.01 {
            attrs = attrs.letter_spacing(spec.letter_spacing / spec.size.max(1.0));
        }
        if spec.tabular {
            let mut features = FontFeatures::new();
            features.enable(FeatureTag::new(b"tnum"));
            attrs = attrs.font_features(features);
        }
        buffer.set_text(&mut self.font_system, text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut width = 0.0f32;
        let mut height = 0.0f32;
        let mut line_count = 0usize;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            height += run.line_height;
            line_count += 1;
        }
        if line_count == 0 {
            height = spec.line_height;
        }

        self.runs.insert(
            key,
            CachedRun {
                buffer,
                width,
                height,
                last_frame: self.frame_gen,
            },
        );
        key
    }

    /// Ramp-texture row for `gradient` (baked on first use).
    pub fn gradient_ramp(&mut self, gradient: &Gradient) -> f32 {
        self.ramps.row(gradient, self.frame_gen)
    }

    /// Fetch (or rasterize via `raster`) a vector coverage mask cached under
    /// `key`. `raster` returns R8 coverage plus `(width, height, left, top)`;
    /// masks larger than [`MAX_PATH_MASK`] or empty ones are rejected.
    pub fn path_mask(
        &mut self,
        key: u64,
        raster: impl FnOnce() -> Option<(Vec<u8>, u32, u32, i32, i32)>,
    ) -> Option<MaskSlot> {
        let akey = AtlasKey::Path(key);
        let atlas = &mut self.path_mask;
        let slot = if let Some(slot) = atlas.slots.get_mut(&akey) {
            slot.last_frame = self.frame_gen;
            *slot
        } else {
            let (data, w, h, left, top) = raster()?;
            if w == 0 || h == 0 || w > MAX_PATH_MASK || h > MAX_PATH_MASK {
                return None;
            }
            let (alloc_id, texel) = atlas.alloc_with_eviction(w, h, self.frame_gen, false)?;
            atlas.write_pixels(texel, &data, false);
            let slot = GlyphSlot {
                alloc_id,
                texel,
                left,
                top,
                is_color: false,
                last_frame: self.frame_gen,
            };
            atlas.slots.insert(akey, slot);
            slot
        };
        let inv = 1.0 / PATH_ATLAS_SIZE as f32;
        let [tx, ty, tw, th] = slot.texel;
        Some(MaskSlot {
            uv: [
                tx as f32 * inv,
                ty as f32 * inv,
                tw as f32 * inv,
                th as f32 * inv,
            ],
            left: slot.left,
            top: slot.top,
            width: tw,
            height: th,
        })
    }

    fn acquire_slot(&mut self, cache_key: CacheKey) -> Option<GlyphSlot> {
        let key = AtlasKey::Glyph(cache_key);
        if let Some(slot) = self.mask.slots.get_mut(&key) {
            slot.last_frame = self.frame_gen;
            return Some(*slot);
        }
        if let Some(slot) = self.bitmap.slots.get_mut(&key) {
            slot.last_frame = self.frame_gen;
            return Some(*slot);
        }
        if self.blank_glyphs.contains(&cache_key) {
            return None;
        }

        let image = self
            .swash
            .get_image_uncached(&mut self.font_system, cache_key);
        let Some(image) = image.filter(|i| {
            i.placement.width > 0
                && i.placement.height > 0
                && !matches!(i.content, SwashContent::SubpixelMask)
        }) else {
            // Nothing to draw, and nothing different next frame.
            self.blank_glyphs.insert(cache_key);
            return None;
        };
        let w = image.placement.width;
        let h = image.placement.height;
        let is_color = matches!(image.content, SwashContent::Color);
        let atlas = if is_color {
            &mut self.bitmap
        } else {
            &mut self.mask
        };

        let (alloc_id, texel) = atlas.alloc_with_eviction(w, h, self.frame_gen, is_color)?;

        atlas.write_pixels(texel, &image.data, is_color);
        let slot = GlyphSlot {
            alloc_id,
            texel,
            left: image.placement.left,
            top: image.placement.top,
            is_color,
            last_frame: self.frame_gen,
        };
        atlas.slots.insert(key, slot);
        Some(slot)
    }
}

fn load_embedded_fonts(db: &mut cosmic_text::fontdb::Database) {
    for data in triton_design::fonts::ALL {
        // Read where the binary holds them, not copied to the heap.
        db.load_font_source(cosmic_text::fontdb::Source::Binary(std::sync::Arc::new(
            data,
        )));
    }
}

/// The user's locale as a BCP 47 tag (`en-US`), from the same variables
/// `FontSystem::new` reads, for fallback order.
fn env_locale() -> String {
    let from_env = std::env::var("LANGUAGE")
        .ok()
        .and_then(|v| v.split(':').next().map(str::to_owned))
        .into_iter()
        .chain(
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .filter_map(|k| std::env::var(k).ok()),
        )
        .find_map(|v| posix_to_bcp47(&v));
    from_env.unwrap_or_else(|| "en-US".to_owned())
}

/// `en_US.UTF-8@euro` to `en-US`; `None` for empty, `C` and `POSIX`.
fn posix_to_bcp47(posix: &str) -> Option<String> {
    let tag = posix.split(['.', '@']).next().unwrap_or_default();
    if tag.is_empty() || tag == "C" || tag == "POSIX" {
        return None;
    }
    Some(tag.replace('_', "-"))
}

/// Keep `map` within [`MAX_CACHED_RUNS`]: drop entries idle for
/// [`RUN_IDLE_FRAMES`], then, if still over, the least recently used down to
/// half, so the entries in use stay cached instead of all going at once.
fn trim_lru<V>(map: &mut HashMap<u64, V>, frame_gen: u64, last_frame: impl Fn(&V) -> u64) {
    if map.len() <= MAX_CACHED_RUNS {
        return;
    }
    let cutoff = frame_gen.saturating_sub(RUN_IDLE_FRAMES);
    map.retain(|_, v| last_frame(v) >= cutoff);
    if map.len() <= MAX_CACHED_RUNS {
        return;
    }
    let excess = map.len() - MAX_CACHED_RUNS / 2;
    let mut by_age: Vec<(u64, u64)> = map.iter().map(|(&k, v)| (last_frame(v), k)).collect();
    by_age.select_nth_unstable(excess - 1);
    for &(_, key) in &by_age[..excess] {
        map.remove(&key);
    }
}

fn run_hash(text: &str, spec: &FontSpec, max_width: Option<f32>) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    spec.family.hash(&mut h);
    spec.size.to_bits().hash(&mut h);
    spec.line_height.to_bits().hash(&mut h);
    spec.weight.hash(&mut h);
    spec.letter_spacing.to_bits().hash(&mut h);
    spec.uppercase.hash(&mut h);
    spec.tabular.hash(&mut h);
    max_width.map(f32::to_bits).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_key(id: u16) -> AtlasKey {
        AtlasKey::Glyph(
            CacheKey::new(
                cosmic_text::fontdb::ID::dummy(),
                id,
                16.0,
                (0.0, 0.0),
                Weight::NORMAL,
                cosmic_text::CacheKeyFlags::empty(),
            )
            .0,
        )
    }

    #[test]
    fn lru_eviction_frees_cold_glyphs_without_reset() {
        let mut atlas = GlyphAtlas::new(64, 1);

        // Fill the atlas across frames 1..=N so all existing glyphs are cold in frame 100.
        let mut initial_count = 0u16;
        while let Some((alloc_id, texel)) = atlas.alloc(16, 16) {
            let key = synthetic_key(initial_count);
            atlas.slots.insert(
                key,
                GlyphSlot {
                    alloc_id,
                    texel,
                    left: 0,
                    top: 0,
                    is_color: false,
                    last_frame: u64::from(initial_count) + 1,
                },
            );
            initial_count += 1;
        }
        assert!(initial_count > 0, "atlas should fit at least one glyph");

        // Advance to a new frame: all existing glyphs are cold (last_frame < 100).
        // Allocating new glyphs should evict cold slots without triggering a full reset.
        let current_frame = 100;
        let (alloc_id, texel) = atlas
            .alloc_with_eviction(16, 16, current_frame, false)
            .expect("eviction should free space for a new glyph");
        let new_key = synthetic_key(1000);
        atlas.slots.insert(
            new_key,
            GlyphSlot {
                alloc_id,
                texel,
                left: 0,
                top: 0,
                is_color: false,
                last_frame: current_frame,
            },
        );

        assert_eq!(atlas.resets, 0, "cold eviction must not reset the atlas");
        // The oldest glyph (frame 1) must have been evicted.
        assert!(!atlas.slots.contains_key(&synthetic_key(0)));
        // The newly allocated glyph must be present.
        assert!(atlas.slots.contains_key(&new_key));
    }

    #[test]
    fn hot_atlas_resets_before_the_next_frame() {
        let mut atlas = GlyphAtlas::new(64, 1);
        let current_frame = 10;

        // Fill the atlas with glyphs all hot in `current_frame`.
        let mut count = 0u16;
        while let Some((alloc_id, texel)) = atlas.alloc(16, 16) {
            let key = synthetic_key(count);
            atlas.slots.insert(
                key,
                GlyphSlot {
                    alloc_id,
                    texel,
                    left: 0,
                    top: 0,
                    is_color: false,
                    last_frame: current_frame,
                },
            );
            count += 1;
        }
        assert!(count > 0);
        assert_eq!(atlas.resets, 0);

        // Another glyph in the same frame has no cold slots to evict, and the
        // glyphs already drawn must keep their places.
        assert!(
            atlas
                .alloc_with_eviction(16, 16, current_frame, false)
                .is_none()
        );
        assert_eq!(atlas.resets, 0, "no reset under the frame in progress");
        assert_eq!(atlas.slots.len(), usize::from(count));
        assert!(atlas.reset_pending);

        // The next frame starts empty and has room.
        atlas.begin_frame();
        let (alloc_id, texel) = atlas
            .alloc_with_eviction(16, 16, current_frame + 1, false)
            .expect("room after the reset");
        atlas.slots.insert(
            synthetic_key(999),
            GlyphSlot {
                alloc_id,
                texel,
                left: 0,
                top: 0,
                is_color: false,
                last_frame: current_frame,
            },
        );
        assert!(atlas.resets >= 1);
        assert_eq!(atlas.slots.len(), 1);
    }

    fn pen() -> GlyphPen {
        GlyphPen {
            origin: (0.0, 0.0),
            scale: 1.0,
            color: Rgba::WHITE,
            opacity: 1.0,
        }
    }

    #[test]
    fn embedded_only_shapes_and_install_upgrades() {
        let mut text = TextEngine::embedded_only();
        let spec = FontSpec::ui(16.0);
        let embedded_faces = text.font_system.db().len();
        assert!(embedded_faces >= triton_design::fonts::ALL.len());

        let mut glyphs = Vec::new();
        text.begin_frame();
        let before = text.layout_glyphs("Triton", &spec, None, pen(), &mut glyphs);
        assert!(before.width > 10.0, "embedded fonts shape Triton's UI face");
        assert_eq!(glyphs.len(), 6);
        assert!(text.mask_glyph_count() > 0);
        text.ellipsize("Triton shell", &spec, 30.0);
        // A path mask survives the swap: it does not depend on fonts.
        text.path_mask(7, || Some((vec![255; 16], 4, 4, 0, 0)))
            .expect("path mask");

        let full = TextEngine::build_full_font_system();
        assert!(full.db().len() >= embedded_faces);
        text.install_font_system(full);
        assert_eq!(text.cached_run_count(), 0);
        assert_eq!(text.cached_ellipsis_count(), 0);
        assert_eq!(text.mask_glyph_count(), 0, "old font ids leave the atlas");
        assert_eq!(text.path_mask_count(), 1);

        glyphs.clear();
        text.begin_frame();
        let after = text.layout_glyphs("Triton", &spec, None, pen(), &mut glyphs);
        assert_eq!(glyphs.len(), 6, "glyphs rasterize again from the new fonts");
        assert!(
            (after.width - before.width).abs() < 0.01,
            "same face either way"
        );
    }

    /// Frames and cold entries per frame that overflow the caches inside
    /// the idle window, where only the least-recently-used pass can trim.
    const BURST_FRAMES: usize = 100;
    const COLD_PER_FRAME: usize = 8;

    #[test]
    fn hot_runs_survive_cache_trims() {
        let mut text = TextEngine::embedded_only();
        let spec = FontSpec::ui(14.0);
        let hot_key = run_hash("hot", &spec, None);
        let mut trimmed = false;
        for frame in 0..BURST_FRAMES {
            let before = text.cached_run_count();
            text.begin_frame();
            let after = text.cached_run_count();
            assert!(after <= MAX_CACHED_RUNS);
            if after < before {
                trimmed = true;
                assert!(after >= MAX_CACHED_RUNS / 2, "trimmed to half, not wiped");
            }
            text.measure("hot", &spec, None);
            for i in 0..COLD_PER_FRAME {
                text.measure(&format!("cold {frame} {i}"), &spec, None);
            }
            assert!(
                text.runs.contains_key(&hot_key),
                "frame {frame}: the run used every frame stays cached"
            );
        }
        assert!(trimmed, "the burst overflowed the cache");
        let newest = format!("cold {} 0", BURST_FRAMES - 1);
        assert!(text.runs.contains_key(&run_hash(&newest, &spec, None)));
    }

    #[test]
    fn hot_ellipses_survive_cache_trims() {
        let mut text = TextEngine::embedded_only();
        let spec = FontSpec::ui(14.0);
        let label = "A rather long window title that will not fit";
        let hot = text.ellipsize(label, &spec, 60.0);
        assert!(hot.ends_with('\u{2026}'));
        let mut trimmed = false;
        for frame in 0..BURST_FRAMES {
            let before = text.cached_ellipsis_count();
            text.begin_frame();
            let after = text.cached_ellipsis_count();
            assert!(after <= MAX_CACHED_RUNS);
            if after < before {
                trimmed = true;
                assert!(after >= MAX_CACHED_RUNS / 2, "trimmed to half, not wiped");
            }
            assert_eq!(text.ellipsize(label, &spec, 60.0), hot);
            for i in 0..COLD_PER_FRAME {
                let width = 61.0 + (frame * COLD_PER_FRAME + i) as f32 * 0.25;
                text.ellipsize(label, &spec, width);
            }
        }
        assert!(trimmed, "the burst overflowed the cache");
        let hot_key = {
            let mut h = DefaultHasher::new();
            run_hash(label, &spec, None).hash(&mut h);
            60.0f32.to_bits().hash(&mut h);
            h.finish()
        };
        assert!(text.ellipsized.contains_key(&hot_key));
    }

    #[test]
    fn trim_lru_drops_oldest_to_half() {
        // 513 entries over frames 0..=64, all inside the idle window.
        let mut map: HashMap<u64, u64> = (0..=MAX_CACHED_RUNS as u64).map(|k| (k, k / 8)).collect();
        trim_lru(&mut map, 64, |&f| f);
        assert_eq!(map.len(), MAX_CACHED_RUNS / 2);
        assert!(map.keys().all(|&k| k >= 256), "only the oldest went");
        // Under the limit, nothing is touched.
        let mut small: HashMap<u64, u64> = (0..10).map(|k| (k, 0)).collect();
        trim_lru(&mut small, 10_000, |&f| f);
        assert_eq!(small.len(), 10);
    }

    #[test]
    fn blank_glyphs_are_not_rasterized_twice() {
        let mut text = TextEngine::embedded_only();
        let spec = FontSpec::ui(16.0);
        let mut glyphs = Vec::new();
        text.begin_frame();
        text.layout_glyphs("a b", &spec, None, pen(), &mut glyphs);
        assert_eq!(glyphs.len(), 2, "the space draws nothing");
        assert_eq!(
            text.blank_glyphs.len(),
            1,
            "the space is remembered as blank"
        );
        let cached = text.mask_glyph_count();
        glyphs.clear();
        text.begin_frame();
        text.layout_glyphs("a b", &spec, None, pen(), &mut glyphs);
        assert_eq!(glyphs.len(), 2);
        assert_eq!(text.blank_glyphs.len(), 1);
        assert_eq!(text.mask_glyph_count(), cached);
    }

    #[test]
    fn path_masks_never_evict_text_glyphs() {
        let mut text = TextEngine::embedded_only();
        let spec = FontSpec::ui(16.0);
        let mut glyphs = Vec::new();
        text.begin_frame();
        text.layout_glyphs("Triton glyphs", &spec, None, pen(), &mut glyphs);
        let text_glyphs = text.mask_glyph_count();
        assert!(text_glyphs > 0);

        // A chart redrawn with new data every tick: big masks, never reused,
        // far more than one atlas holds over the run.
        let side = 300u32;
        for frame in 0..40u64 {
            text.begin_frame();
            for i in 0..4u64 {
                let key = frame * 4 + i;
                let slot = text.path_mask(key, || {
                    Some((vec![200; (side * side) as usize], side, side, 0, 0))
                });
                assert!(slot.is_some(), "frame {frame} mask {i} placed");
            }
            glyphs.clear();
            text.layout_glyphs("Triton glyphs", &spec, None, pen(), &mut glyphs);
        }
        assert!(text.path_mask_count() <= 9, "path atlas stays bounded");
        assert_eq!(text.mask_atlas_resets(), 0, "text atlas never resets");
        assert_eq!(
            text.mask_glyph_count(),
            text_glyphs,
            "no text glyph evicted"
        );
        assert!(!text.wants_another_frame());
    }

    #[test]
    fn posix_locales_become_bcp47() {
        assert_eq!(posix_to_bcp47("en_US.UTF-8").as_deref(), Some("en-US"));
        assert_eq!(posix_to_bcp47("de_DE@euro").as_deref(), Some("de-DE"));
        assert_eq!(posix_to_bcp47("fr").as_deref(), Some("fr"));
        assert_eq!(posix_to_bcp47("C.UTF-8"), None);
        assert_eq!(posix_to_bcp47("POSIX"), None);
        assert_eq!(posix_to_bcp47(""), None);
    }

    #[test]
    fn measure_and_caret_advance() {
        let mut text = TextEngine::new();
        let spec = FontSpec::ui(16.0);
        let full = text.measure("Triton", &spec, None);
        assert!(full.width > 10.0);
        let mid = text.measure_caret_x("Triton", 3, &spec);
        assert!(mid > 0.0 && mid < full.width);
        assert_eq!(text.measure_caret_x("Triton", 0, &spec), 0.0);
    }

    #[test]
    fn glyph_atlas_clears_padding_border_on_slot_reuse() {
        let mut atlas = GlyphAtlas::new(32, 1);
        let (id1, r1) = atlas.alloc(20, 20).expect("initial alloc");
        atlas.write_pixels(r1, &vec![255u8; 20 * 20], false);
        atlas.dirty.clear();
        atlas.allocator.deallocate(id1);

        // Allocate a smaller slot in the same region and verify its 1px border is zeroed.
        let (_, r2) = atlas.alloc(8, 8).expect("reused alloc");
        let [rx, ry, rw, rh] = r2;
        assert_eq!(
            atlas.dirty.last().copied(),
            Some([
                rx - ATLAS_PAD,
                ry - ATLAS_PAD,
                rw + 2 * ATLAS_PAD,
                rh + 2 * ATLAS_PAD
            ])
        );
        let aw = atlas.size as usize;
        for col in (rx - 1)..=(rx + rw) {
            assert_eq!(atlas.pixels[((ry - 1) as usize) * aw + col as usize], 0);
            assert_eq!(atlas.pixels[((ry + rh) as usize) * aw + col as usize], 0);
        }
        for row in (ry - 1)..=(ry + rh) {
            assert_eq!(atlas.pixels[(row as usize) * aw + (rx - 1) as usize], 0);
            assert_eq!(atlas.pixels[(row as usize) * aw + (rx + rw) as usize], 0);
        }
    }

    #[test]
    fn ramp_atlas_eviction_bumps_atlas_reuse_gen() {
        let mut text = TextEngine::embedded_only();
        let before = text.atlas_reuse_gen();
        // Fill all 64 initial ramp rows across separate frames so the next one evicts an LRU row.
        for i in 0..70u32 {
            text.begin_frame();
            let c = (i as f32) / 70.0;
            let g = Gradient::linear(0.0).colors([Rgba::from_rgba(c, 0.0, 0.0, 1.0), Rgba::WHITE]);
            let _ = text.gradient_ramp(&g);
        }
        assert!(
            text.atlas_reuse_gen() > before,
            "evicting a gradient ramp row must bump atlas_reuse_gen"
        );
    }
}
