//! Per-output wallpaper pipeline (#18).
//!
//! Owns wallpaper decoding (off the UI thread via [`WallpaperDecoder`]), WCAG
//! mean-luminance detection (`bright_backdrop` for adaptive Mica), the decoded
//! image registry shared with #19 `material-colors`, per-output [`Crossfade`]
//! state, and the `Layer::Background` view body.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;
use tracing::warn;
use triton_design::color::{self, Color};
use triton_design::material::Material;
use triton_design::motion::Motion;
use triton_design::shape::RADII;
use triton_engine::{
    Animator, Element, EventSender, ImageData, ImageId, ImageStore, ImageStyle, NodeKey,
};
use triton_kit::Theme;
use triton_kit::panel;

use crate::state::{OutputKey, ShellEvent};

/// Wallpaper crossfade duration under normal motion (design spec: 200 ms).
pub const CROSSFADE_DURATION: Duration = Duration::from_millis(200);

/// Mean relative luminance above which `bright_backdrop` engages adaptive
/// Mica alpha (`+0.08` dark / `+0.06` light).
pub const BRIGHT_BACKDROP_THRESHOLD: f32 = 0.6;

/// What decoding one picture may take; a 16K one needs most of this.
const MAX_DECODE_BYTES: u64 = 1536 * 1024 * 1024;
/// What a wallpaper is decoded to cover when the outputs are not known: 4K.
pub const COVER_4K: (u32, u32) = (3840, 2160);

/// Failures decoding a wallpaper file into GPU-ready RGBA8 pixels.
#[derive(Debug, Error)]
pub enum WallpaperError {
    /// Reading the wallpaper file failed.
    #[error("failed to read wallpaper {}: {source}", .path.display())]
    Io {
        /// Path that failed to read.
        path: PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// The file is corrupt or not a supported image format.
    #[error("failed to decode wallpaper {}: {source}", .path.display())]
    Decode {
        /// Path that failed to decode.
        path: PathBuf,
        /// Decoder error.
        source: image::ImageError,
    },
    /// Decoded pixels failed RGBA8 buffer validation.
    #[error("wallpaper {} decoded to invalid RGBA8 data", .path.display())]
    InvalidData {
        /// Path that produced invalid data.
        path: PathBuf,
    },
    /// The decoder panicked on the file.
    #[error("the decoder broke on wallpaper {}", .path.display())]
    Panicked {
        /// Path the decoder broke on.
        path: PathBuf,
    },
}

impl WallpaperError {
    /// The wallpaper path this error refers to.
    pub fn path(&self) -> &Path {
        match self {
            Self::Io { path, .. }
            | Self::Decode { path, .. }
            | Self::InvalidData { path }
            | Self::Panicked { path } => path,
        }
    }
}

/// A decoded wallpaper: GPU-ready straight RGBA8 pixels plus what the theme
/// takes from them.
///
/// The pixels travel from the decoder to [`WallpaperSet`], which hands them to
/// the GPU and keeps only the rest: a 4K picture is tens of megabytes.
#[derive(Debug, Clone, PartialEq)]
pub struct WallpaperImage {
    /// Source path the image was decoded from.
    pub path: PathBuf,
    /// Decoded straight RGBA8 pixels (`width * height * 4` bytes), empty once
    /// [`WallpaperSet`] has taken them for the GPU.
    pub data: ImageData,
    /// Mean relative luminance in `0.0..=1.0` (WCAG, alpha-weighted);
    /// values `> BRIGHT_BACKDROP_THRESHOLD` engage adaptive Mica alpha.
    pub mean_luminance: f32,
    /// The colour the theme is built from, found once as it is decoded, off
    /// the event loop.
    pub seed: Color,
}

impl WallpaperImage {
    /// Build a [`WallpaperImage`] from already-decoded RGBA8 pixels, computing
    /// [`Self::mean_luminance`] and [`Self::seed`].
    pub fn from_data(path: PathBuf, data: ImageData) -> Self {
        let mean_luminance = mean_relative_luminance(&data);
        let seed = crate::theme::pipeline::extract_source_color(&data);
        Self {
            path,
            data,
            mean_luminance,
            seed,
        }
    }

    /// Decode a wallpaper file (PNG, JPEG, WebP, GIF) into RGBA8 pixels.
    ///
    /// Blocking file I/O and pixel decoding — call off the UI thread (see
    /// [`WallpaperDecoder`]). A decoder that panics on the file fails it, and
    /// only it.
    /// It is kept no larger than covers `cover`, the largest output in pixels.
    pub fn decode(path: &Path, cover: (u32, u32)) -> Result<Self, WallpaperError> {
        crate::crash::contained(|| Self::read(path, cover)).unwrap_or_else(|| {
            Err(WallpaperError::Panicked {
                path: path.to_path_buf(),
            })
        })
    }

    fn read(path: &Path, cover: (u32, u32)) -> Result<Self, WallpaperError> {
        let path = path.to_path_buf();
        // By what is in the file: the login screen's copy has no extension.
        let mut reader = image::ImageReader::open(&path)
            .and_then(image::ImageReader::with_guessed_format)
            .map_err(|source| WallpaperError::Io {
                path: path.clone(),
                source,
            })?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(MAX_DECODE_BYTES);
        reader.limits(limits);
        let mut decoded = reader.decode().map_err(|source| WallpaperError::Decode {
            path: path.clone(),
            source,
        })?;
        // Keep only what still covers the largest output.
        let (width, height) = (decoded.width(), decoded.height());
        let scale = f64::max(
            f64::from(cover.0.max(1)) / f64::from(width),
            f64::from(cover.1.max(1)) / f64::from(height),
        );
        if scale < 1.0 {
            let fit = |side: u32| (f64::from(side) * scale).ceil() as u32;
            decoded = decoded.thumbnail_exact(fit(width), fit(height));
        }
        let rgba = decoded.into_rgba8();
        let (width, height) = rgba.dimensions();
        let data = ImageData::from_rgba(width, height, rgba.into_raw())
            .ok_or(WallpaperError::InvalidData { path: path.clone() })?;
        Ok(Self::from_data(path, data))
    }

    /// `true` when this wallpaper is bright enough to engage adaptive Mica alpha.
    pub fn is_bright_backdrop(&self) -> bool {
        self.mean_luminance > BRIGHT_BACKDROP_THRESHOLD
    }
}

/// Compute the alpha-weighted mean relative luminance (WCAG) of straight
/// RGBA8 pixels: each pixel's linear-light luminance scaled by its alpha, so
/// transparent regions count as the black backdrop beneath them.
#[must_use]
pub fn mean_relative_luminance(data: &ImageData) -> f32 {
    let pixels = data.rgba.len() / 4;
    if pixels == 0 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for px in data.rgba.as_chunks::<4>().0 {
        let lum = color::luminance(Color::from_rgb8(px[0], px[1], px[2]));
        sum += f64::from(lum) * (f64::from(px[3]) / 255.0);
    }
    (sum / pixels as f64) as f32
}

/// Single-worker latest-wins wallpaper decoder so rapid browsing through
/// wallpapers never spawns concurrent full-resolution decode threads.
#[derive(Debug, Default)]
pub struct WallpaperDecoder {
    shared: Option<Arc<(Mutex<DecodeQueue>, Condvar)>>,
}

#[derive(Debug, Default)]
struct DecodeQueue {
    active: Option<(PathBuf, (u32, u32))>,
    pending: Vec<(PathBuf, (u32, u32))>,
    closed: bool,
}

impl WallpaperDecoder {
    /// Replace any not-yet-started decode work with `jobs` (excluding whichever
    /// job is already actively decoding at a sufficient cover size). Starts the
    /// single background worker on first use.
    pub fn schedule(
        &mut self,
        jobs: Vec<(PathBuf, (u32, u32))>,
        sender: &EventSender<ShellEvent>,
    ) -> std::io::Result<()> {
        if jobs.is_empty() {
            if let Some(shared) = &self.shared
                && let Ok(mut guard) = shared.0.lock()
            {
                guard.pending.clear();
            }
            return Ok(());
        }
        let shared = match &self.shared {
            Some(shared) => Arc::clone(shared),
            None => {
                let shared = Arc::new((Mutex::new(DecodeQueue::default()), Condvar::new()));
                let worker_shared = Arc::clone(&shared);
                let worker_sender = sender.clone();
                thread::Builder::new()
                    .name("triton-wallpaper".to_owned())
                    .spawn(move || {
                        loop {
                            let next = {
                                let Ok(mut guard) = worker_shared.0.lock() else {
                                    return;
                                };
                                guard.active = None;
                                while guard.pending.is_empty() && !guard.closed {
                                    let Ok(g) = worker_shared.1.wait(guard) else {
                                        return;
                                    };
                                    guard = g;
                                }
                                if guard.closed {
                                    return;
                                }
                                let job = guard.pending.remove(0);
                                guard.active = Some(job.clone());
                                job
                            };
                            let (path, cover) = next;
                            match WallpaperImage::decode(&path, cover) {
                                Ok(image) => {
                                    if worker_sender
                                        .send(ShellEvent::WallpaperReady {
                                            image: Arc::new(image),
                                        })
                                        .is_err()
                                    {
                                        warn!(path = %path.display(), "wallpaper decoded but shell is gone");
                                        return;
                                    }
                                }
                                Err(err) => {
                                    if worker_sender
                                        .send(ShellEvent::WallpaperFailed {
                                            path: err.path().to_path_buf(),
                                            error: err.to_string(),
                                        })
                                        .is_err()
                                    {
                                        return;
                                    }
                                }
                            }
                        }
                    })?;
                self.shared = Some(Arc::clone(&shared));
                shared
            }
        };
        if let Ok(mut guard) = shared.0.lock() {
            let active = guard.active.clone();
            guard.pending = jobs
                .into_iter()
                .filter(|(p, c)| {
                    !active
                        .as_ref()
                        .is_some_and(|(ap, ac)| ap == p && ac.0 >= c.0 && ac.1 >= c.1)
                })
                .collect();
            if !guard.pending.is_empty() {
                shared.1.notify_one();
            }
        }
        Ok(())
    }
}

impl Drop for WallpaperDecoder {
    fn drop(&mut self) {
        if let Some(shared) = &self.shared
            && let Ok(mut guard) = shared.0.lock()
        {
            guard.closed = true;
            guard.pending.clear();
            shared.1.notify_all();
        }
    }
}

/// A crossfade between two GPU-resident wallpaper images. The blend itself
/// runs on the engine's [`Animator`] in [`view_background`] (with reduced
/// motion); this only keeps the outgoing texture alive until it is done.
#[derive(Debug, Clone, PartialEq)]
pub struct Crossfade {
    /// Texture shown at `t = 0` (the outgoing wallpaper).
    pub from: ImageId,
    /// Texture shown at `t = 1` (the incoming wallpaper).
    pub to: ImageId,
    /// When the fade began.
    pub start: Instant,
}

impl Crossfade {
    /// When the outgoing texture may go: the fade is over by then under
    /// either motion setting.
    pub fn deadline(&self) -> Instant {
        self.start + CROSSFADE_DURATION
    }

    /// The fade's own animation key: a new fade starts from 0.
    fn key(&self) -> NodeKey {
        NodeKey::named(&format!("wallpaper-fade-{}-{}", self.from.0, self.to.0))
    }
}

/// Decoded wallpaper entry in [`WallpaperSet`]: what the theme takes from it
/// and its GPU texture, kept while an output shows it, fades from it, or
/// wants it.
#[derive(Debug)]
struct Loaded {
    image: Arc<WallpaperImage>,
    id: Option<ImageId>,
    /// Output reference count across `current` and `Crossfade::from` slots.
    refs: usize,
    /// The size it was decoded to cover: a larger output decodes it again.
    cover: (u32, u32),
}

/// Decoded pixels queued for the next [`WallpaperSet::sync`] upload, the only
/// copy the CPU keeps.
#[derive(Debug)]
struct PendingUpload {
    path: PathBuf,
    data: ImageData,
    /// When the decoded image became available; seeds the crossfade start.
    ready_at: Instant,
}

/// Per-output wallpaper display state.
#[derive(Debug, Clone, PartialEq)]
struct OutputEntry {
    /// Latest requested path (what this output should end up showing).
    desired: PathBuf,
    /// The texture currently displayed, or the fade target while transitioning.
    current: Option<ImageId>,
    /// In-progress transition, if any. Invariant: `fade.to == current`.
    fade: Option<Crossfade>,
}

/// Decoded-wallpaper registry and per-output display/crossfade state.
///
/// Queues decoded pixels for GPU upload in [`Self::sync`], tracks which
/// [`ImageId`] each output displays or fades between with reference counting
/// (a texture shared by two outputs survives until both release it), and
/// lets a texture go once no output shows, fades from or wants it.
#[derive(Debug, Default)]
pub struct WallpaperSet {
    loaded: BTreeMap<PathBuf, Loaded>,
    outputs: BTreeMap<OutputKey, OutputEntry>,
    pending_uploads: Vec<PendingUpload>,
    pending_releases: Vec<ImageId>,
    /// Paths being decoded, and the size each is to cover.
    pending_decodes: BTreeMap<PathBuf, (u32, u32)>,
    /// The size a wallpaper is decoded to cover: the largest output's.
    cover: (u32, u32),
}

impl WallpaperSet {
    /// Record that `output` should display `path`, beginning the transition
    /// immediately when the image is already GPU-resident.
    pub fn request(&mut self, output: OutputKey, path: &Path, now: Instant) {
        {
            let entry = self.outputs.entry(output).or_insert(OutputEntry {
                desired: path.to_path_buf(),
                current: None,
                fade: None,
            });
            if entry.desired != path {
                entry.desired = path.to_path_buf();
            }
        }

        // Otherwise its pixels are on their way: `sync` starts the fade.
        if let Some(id) = self.loaded.get(path).and_then(|l| l.id) {
            self.begin_transition(output, id, now);
        }
    }

    /// Pre-seed a cached wallpaper before outputs connect so frame 1 renders
    /// the wallpaper immediately without a blank fallback frame.
    pub fn seed_cached(
        &mut self,
        image: Arc<WallpaperImage>,
        cover: (u32, u32),
        ready_at: Instant,
    ) {
        self.pending_decodes.insert(image.path.clone(), cover);
        self.on_decoded(image, ready_at);
    }

    /// Take a freshly decoded image's pixels for the GPU and keep the rest.
    pub fn on_decoded(&mut self, image: Arc<WallpaperImage>, ready_at: Instant) {
        let mut image = Arc::unwrap_or_clone(image);
        let empty = ImageData {
            width: image.data.width,
            height: image.data.height,
            rgba: Vec::new(),
        };
        let data = std::mem::replace(&mut image.data, empty);
        let path = image.path.clone();
        let cover = (self.pending_decodes.remove(&path)).unwrap_or((data.width, data.height));
        let image = Arc::new(image);
        self.loaded
            .entry(path.clone())
            .and_modify(|l| {
                l.image = Arc::clone(&image);
                l.cover = cover;
            })
            .or_insert(Loaded {
                image,
                id: None,
                refs: 0,
                cover,
            });
        self.pending_uploads.push(PendingUpload {
            path,
            data,
            ready_at,
        });
    }

    /// Decode wallpapers to cover `cover` pixels from now on; one already
    /// decoded smaller is decoded again.
    pub fn set_cover(&mut self, cover: (u32, u32)) {
        self.cover = cover;
    }

    /// The size the next decode is to cover.
    pub fn cover(&self) -> (u32, u32) {
        if self.cover == (0, 0) {
            COVER_4K
        } else {
            self.cover
        }
    }

    /// Mark `path` as having a decode worker in flight (dedups requests).
    pub fn mark_decoding(&mut self, path: &Path) {
        self.pending_decodes
            .insert(path.to_path_buf(), self.cover());
    }

    /// Mark `path` as having a decode in flight at an explicit `cover` size.
    pub fn mark_decoding_with(&mut self, path: &Path, cover: (u32, u32)) {
        self.pending_decodes.insert(path.to_path_buf(), cover);
    }

    /// Drop stale in-flight markers for paths no longer wanted by any output.
    pub fn prune_pending_decodes(&mut self) {
        let wanted: BTreeSet<&Path> = self.outputs.values().map(|e| e.desired.as_path()).collect();
        self.pending_decodes
            .retain(|path, _| wanted.contains(path.as_path()));
    }

    /// Clear the in-flight marker after a failed decode; outputs keep their
    /// previous wallpaper.
    pub fn on_decode_failed(&mut self, path: &Path) {
        self.pending_decodes.remove(path);
    }

    /// Desired output paths with no in-flight decode and nothing decoded,
    /// or decoded too small for the largest output.
    pub fn undecoded_desires(&self) -> Vec<PathBuf> {
        let (width, height) = self.cover();
        let mut paths = BTreeSet::new();
        for entry in self.outputs.values() {
            let covered = self
                .loaded
                .get(&entry.desired)
                .is_some_and(|l| l.cover.0 >= width && l.cover.1 >= height);
            if !covered && !self.pending_decodes.contains_key(&entry.desired) {
                paths.insert(entry.desired.clone());
            }
        }
        paths.into_iter().collect()
    }

    /// Desired output paths paired with the target pixel cover for that path
    /// (max of the outputs showing that path, falling back to [`Self::cover`]).
    /// Returns every desired path not yet loaded at a sufficient cover so the
    /// latest-wins worker queue always reflects the complete desired set.
    pub fn undecoded_desires_with_covers(
        &self,
        covers: &HashMap<PathBuf, (u32, u32)>,
    ) -> Vec<(PathBuf, (u32, u32))> {
        let fallback = self.cover();
        let mut needed: BTreeMap<PathBuf, (u32, u32)> = BTreeMap::new();
        for entry in self.outputs.values() {
            let cover = covers
                .get(&entry.desired)
                .copied()
                .filter(|&c| c != (0, 0))
                .unwrap_or(fallback);
            let covered = self
                .loaded
                .get(&entry.desired)
                .is_some_and(|l| l.cover.0 >= cover.0 && l.cover.1 >= cover.1);
            if !covered {
                needed.insert(entry.desired.clone(), cover);
            }
        }
        needed.into_iter().collect()
    }

    /// `true` if an output wants `path` while already displaying a texture,
    /// meaning its arrival will start a real crossfade.
    pub fn will_transition_to(&self, path: &Path) -> bool {
        self.outputs
            .values()
            .any(|e| e.desired == path && e.current.is_some())
    }

    /// `true` while any output has an unsettled crossfade.
    pub fn has_active_fades(&self) -> bool {
        self.outputs.values().any(|e| e.fade.is_some())
    }

    /// The active [`Crossfade`] on `output`, if any.
    pub fn fade_for(&self, output: OutputKey) -> Option<Crossfade> {
        self.outputs.get(&output).and_then(|e| e.fade.clone())
    }

    /// The texture `output` currently shows (or is fading toward).
    pub fn current_for(&self, output: OutputKey) -> Option<ImageId> {
        self.outputs.get(&output).and_then(|e| e.current)
    }

    /// The wallpaper path `output` is committed to showing.
    pub fn desired_path(&self, output: OutputKey) -> Option<PathBuf> {
        self.outputs.get(&output).map(|e| e.desired.clone())
    }

    /// Decoded image for `path`, when resident or on its way to the GPU.
    pub fn image_for_path(&self, path: &Path) -> Option<Arc<WallpaperImage>> {
        self.loaded.get(path).map(|l| Arc::clone(&l.image))
    }

    /// The decoded image `output` currently displays (its `current` texture).
    pub fn displayed_image(&self, output: OutputKey) -> Option<Arc<WallpaperImage>> {
        let id = self.outputs.get(&output).and_then(|e| e.current)?;
        self.loaded
            .values()
            .find(|l| l.id == Some(id))
            .map(|l| Arc::clone(&l.image))
    }

    /// Drop display state for outputs no longer connected, releasing their
    /// texture references.
    pub fn retain_outputs(&mut self, keep: impl Fn(&OutputKey) -> bool) {
        let removed: Vec<OutputKey> = self.outputs.keys().filter(|k| !keep(k)).copied().collect();
        for key in removed {
            if let Some(entry) = self.outputs.remove(&key) {
                if let Some(id) = entry.current {
                    self.unref(id);
                }
                if let Some(fade) = entry.fade {
                    self.unref(fade.from);
                }
            }
        }
    }

    /// What the background surface for `output` draws: its image, and the
    /// fade into it while one runs.
    pub(crate) fn shown(&self, output: OutputKey) -> Option<(ImageId, Option<&Crossfade>)> {
        let entry = self.outputs.get(&output)?;
        entry.current.map(|id| (id, entry.fade.as_ref()))
    }

    /// Drain queued uploads/releases into `store` and start crossfades whose
    /// pixels just became GPU-resident. Called by `ShellApp::sync_images`.
    pub fn sync(&mut self, store: &mut ImageStore) {
        self.prune();
        for id in self.pending_releases.drain(..) {
            store.remove(id);
        }
        for upload in std::mem::take(&mut self.pending_uploads) {
            let Some(loaded) = self.loaded.get_mut(&upload.path) else {
                continue;
            };
            // Decoded again for a larger output: new pixels, same texture.
            if let Some(id) = loaded.id {
                store.update(id, upload.data);
                continue;
            }
            let id = store.insert(upload.data);
            loaded.id = Some(id);
            let waiting: Vec<OutputKey> = self
                .outputs
                .iter()
                .filter(|(_, e)| e.desired == upload.path && e.current != Some(id))
                .map(|(k, _)| *k)
                .collect();
            for key in waiting {
                self.begin_transition(key, id, upload.ready_at);
            }
        }
    }

    /// Forget every wallpaper no output shows, fades from or wants, pixels and
    /// texture. Each one tried in the picker is decoded at up to 4K, so
    /// keeping them ran to hundreds of megabytes; going back to one decodes it
    /// again.
    fn prune(&mut self) {
        if self.outputs.is_empty() {
            return;
        }
        let wanted: BTreeSet<PathBuf> = self.outputs.values().map(|e| e.desired.clone()).collect();
        let releases = &mut self.pending_releases;
        self.loaded.retain(|path, loaded| {
            let keep = loaded.refs > 0 || wanted.contains(path);
            if !keep && let Some(id) = loaded.id.take() {
                releases.push(id);
            }
            keep
        });
        let loaded = &self.loaded;
        self.pending_uploads
            .retain(|upload| loaded.contains_key(&upload.path));
    }

    /// How many wallpapers are held decoded.
    #[cfg(test)]
    fn held(&self) -> usize {
        self.loaded.len()
    }

    /// Release fade sources whose deadline passed by `now`. Returns the
    /// remaining duration of the earliest still-running fade so the caller
    /// can re-arm the settle timer.
    pub fn settle(&mut self, now: Instant) -> Option<Duration> {
        let mut earliest: Option<Duration> = None;
        let mut released = Vec::new();
        for entry in self.outputs.values_mut() {
            if let Some(fade) = entry.fade.take() {
                if now >= fade.deadline() {
                    released.push(fade.from);
                } else {
                    let remaining = fade.deadline().saturating_duration_since(now);
                    earliest = Some(earliest.map_or(remaining, |e| e.min(remaining)));
                    entry.fade = Some(fade);
                }
            }
        }
        for id in released {
            self.unref(id);
        }
        earliest
    }

    /// Move `output`'s display slot to `to`, starting a crossfade from the
    /// previously displayed texture (or showing `to` directly when nothing
    /// was displayed).
    fn begin_transition(&mut self, output: OutputKey, to: ImageId, start: Instant) {
        let Some(entry) = self.outputs.get(&output) else {
            return;
        };
        let already_there =
            entry.current == Some(to) && entry.fade.as_ref().is_none_or(|f| f.to == to);
        if already_there {
            return;
        }
        let from = entry.current;

        // Mid-fade retarget: the old fade source is no longer shown anywhere.
        if let Some(old_fade) = self.outputs.get_mut(&output).and_then(|e| e.fade.take()) {
            self.unref(old_fade.from);
        }

        let Some(entry) = self.outputs.get_mut(&output) else {
            return;
        };
        entry.fade = from
            .filter(|&f| f != to)
            .map(|from| Crossfade { from, to, start });
        if entry.current != Some(to) {
            entry.current = Some(to);
            self.ref_id(to);
        }
    }

    fn ref_id(&mut self, id: ImageId) {
        if let Some(loaded) = self.loaded.values_mut().find(|l| l.id == Some(id)) {
            loaded.refs += 1;
        }
    }

    /// Drop one output reference to `id`; `prune` lets it go once no output
    /// wants it either.
    fn unref(&mut self, id: ImageId) {
        if let Some(loaded) = self.loaded.values_mut().find(|l| l.id == Some(id)) {
            loaded.refs = loaded.refs.saturating_sub(1);
        }
    }
}

/// Build the per-output `Layer::Background` view: the active wallpaper texture
/// (blended through [`Crossfade`]) filling the surface, or the Solid fallback
/// panel while no wallpaper is decoded yet.
pub fn view_background<M>(
    wallpapers: &WallpaperSet,
    output: OutputKey,
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    if let Some((id, fade)) = wallpapers.shown(output) {
        let style = match fade {
            Some(fade) => {
                let t = anim.animate_from(fade.key(), 0.0, 1.0, Motion::Fade(CROSSFADE_DURATION));
                if t < 1.0 {
                    let blend = ImageStyle {
                        crossfade_to: Some(fade.to),
                        crossfade_t: t,
                        ..ImageStyle::default()
                    };
                    return triton_engine::image(fade.from, blend).w_full().h_full();
                }
                ImageStyle::default()
            }
            None => ImageStyle::default(),
        };
        triton_engine::image(id, style).w_full().h_full()
    } else {
        panel(Material::Solid, RADII.tiled, theme).w_full().h_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_without_an_extension_is_known_by_its_content() {
        let dir = tempfile::tempdir().expect("temp dir");
        let named = dir.path().join("picture.png");
        image::RgbaImage::new(4, 2).save(&named).expect("save");
        let bare = dir.path().join("wallpaper");
        std::fs::rename(&named, &bare).expect("rename");
        let loaded = WallpaperImage::decode(&bare, COVER_4K).expect("decode");
        assert_eq!((loaded.data.width, loaded.data.height), (4, 2));
    }

    #[test]
    fn wallpapers_tried_and_left_are_forgotten() {
        let picture = |name: &str| {
            let data = ImageData::from_rgba(2, 2, vec![128; 16]).expect("pixels");
            Arc::new(WallpaperImage::from_data(PathBuf::from(name), data))
        };
        let mut set = WallpaperSet::default();
        let mut store = ImageStore::new();
        let output = OutputKey(1);
        let start = Instant::now();
        set.request(output, Path::new("/a"), start);
        set.on_decoded(picture("/a"), start);
        set.sync(&mut store);
        // Try three others on, one after the other, then go back.
        let mut now = start;
        for name in ["/b", "/c", "/d", "/a"] {
            now += Duration::from_secs(5);
            set.request(output, Path::new(name), now);
            if set.image_for_path(Path::new(name)).is_none() {
                set.on_decoded(picture(name), now);
            }
            set.sync(&mut store);
            now += Duration::from_secs(5);
            set.settle(now);
            set.sync(&mut store);
            assert_eq!(set.held(), 1, "only {name} is held");
        }
        assert!(set.image_for_path(Path::new("/a")).is_some());
    }
}
