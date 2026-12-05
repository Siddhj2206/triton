//! Small bitmaps the surfaces draw (cover art, icons), decoded off the UI
//! thread and handed to the engine's [`ImageStore`] on its next sync.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use tracing::warn;

use triton_engine::{ImageData, ImageId, ImageStore};
use triton_services::{NotificationImage, TrayIcon, TrayItem, icons};

/// Longest side kept after decoding; enough for any in-panel use at 2×.
const MAX_SIDE: u32 = 128;
/// Icons are only ever drawn small.
const ICON_SIDE: u32 = 80;
/// Longest side kept for a clipboard preview.
const PREVIEW_SIDE: u32 = 768;
/// Longest side of a wallpaper thumbnail: its width at twice the scale.
const THUMB_SIDE: u32 = 320;
/// Longest side of the wallpaper on the Appearance page, at twice the scale.
const HERO_SIDE: u32 = 1440;
/// Longest side of the screenshot card's picture.
const SHOT_SIDE: u32 = 640;
/// Refuse to decode absurd inputs.
const MAX_SOURCE_SIDE: u32 = 8192;
/// Wallpapers come larger than anything else.
const MAX_WALLPAPER_SIDE: u32 = 20_000;
const MAX_SVG_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PictureKey {
    File(PathBuf),
    /// A themed application icon name, or an absolute path.
    Icon(String),
    /// The image sent inside a notification: its id and arrival, so an update
    /// is a new picture.
    Pixels(u32, u64),
    /// The image of a clipboard entry.
    Clip(u64),
    /// An icon a background app keeps in a directory of its own.
    AppIcon {
        name: String,
        theme_path: PathBuf,
    },
    /// The pixels a background app sent: its id and what they hash to.
    TrayPixels(String, u64),
    /// The screenshot just taken.
    Shot(PathBuf),
    /// The wallpaper in use, shown wide in Settings.
    Hero(PathBuf),
    /// A wallpaper on the picker's shelf.
    Thumbnail(PathBuf),
    /// A stand-in wallpaper of the fake backend, drawn rather than read.
    Sample(usize),
}

/// The picture of a background app's icon, if it has one.
pub(crate) fn tray_key(app: &TrayItem) -> Option<PictureKey> {
    match &app.icon {
        TrayIcon::Named {
            name,
            theme_path: Some(dir),
        } => Some(PictureKey::AppIcon {
            name: name.clone(),
            theme_path: PathBuf::from(dir),
        }),
        TrayIcon::Named { name, .. } => Some(PictureKey::Icon(name.clone())),
        TrayIcon::Pixels(NotificationImage::Pixels { rgba, .. }) => {
            let mut hasher = DefaultHasher::new();
            rgba.hash(&mut hasher);
            Some(PictureKey::TrayPixels(app.id.clone(), hasher.finish()))
        }
        _ => None,
    }
}

/// The result of one decode; `data` is `None` when the file could not be read.
#[derive(Debug)]
pub struct Decoded {
    pub key: PictureKey,
    pub data: Option<ImageData>,
}

#[derive(Debug, Clone)]
enum Slot {
    Loading,
    Pending(ImageData),
    Ready(ImageId),
    Failed,
}

/// Every picture currently wanted by some surface.
#[derive(Debug, Clone, Default)]
pub struct Pictures {
    slots: HashMap<PictureKey, Slot>,
    releases: Vec<ImageId>,
    has_pending: bool,
}

impl Pictures {
    /// The engine handle, once uploaded.
    pub fn get(&self, key: &PictureKey) -> Option<ImageId> {
        match self.slots.get(key) {
            Some(Slot::Ready(id)) => Some(*id),
            _ => None,
        }
    }

    /// Keep `wanted`, plus every icon already loaded: they are small and wanted
    /// again at the next keystroke. Returns the keys that now need decoding.
    pub fn retain(&mut self, wanted: HashSet<PictureKey>) -> Vec<PictureKey> {
        let releases = &mut self.releases;
        self.slots.retain(|key, slot| {
            let keep = matches!(key, PictureKey::Icon(_)) || wanted.contains(key);
            if !keep && let Slot::Ready(id) = slot {
                releases.push(*id);
            }
            keep
        });
        wanted
            .into_iter()
            .filter(|key| {
                let new = !self.slots.contains_key(key);
                if new {
                    self.slots.insert(key.clone(), Slot::Loading);
                }
                new
            })
            .collect()
    }

    /// Drop every icon, to be looked up again in another theme.
    pub fn forget_icons(&mut self) {
        let releases = &mut self.releases;
        self.slots.retain(|key, slot| {
            let icon = matches!(key, PictureKey::Icon(_));
            if icon && let Slot::Ready(id) = slot {
                releases.push(*id);
            }
            !icon
        });
    }

    /// Store a decode result, if that picture is still wanted. Returns `true`
    /// when new pixels were accepted for a tracked slot.
    pub fn finish(&mut self, decoded: Decoded) -> bool {
        let Some(slot) = self.slots.get_mut(&decoded.key) else {
            return false;
        };
        match decoded.data {
            Some(data) => {
                *slot = Slot::Pending(data);
                self.has_pending = true;
                true
            }
            None => {
                *slot = Slot::Failed;
                false
            }
        }
    }

    /// Upload what arrived and free what is no longer wanted.
    pub fn sync(&mut self, store: &mut ImageStore) {
        for id in self.releases.drain(..) {
            store.remove(id);
        }
        if !self.has_pending {
            return;
        }
        self.has_pending = false;
        for slot in self.slots.values_mut() {
            if let Slot::Pending(data) = slot {
                let data = std::mem::replace(
                    data,
                    ImageData {
                        width: 0,
                        height: 0,
                        rgba: Vec::new(),
                    },
                );
                *slot = Slot::Ready(store.insert(data));
            }
        }
    }
}

/// A picture file, read and scaled. A decoder that panics on a bad file
/// fails this one picture, not the shell.
fn load(path: &Path, max_side: u32) -> Option<ImageData> {
    crate::crash::contained(|| read(path, max_side)).flatten()
}

fn read(path: &Path, max_side: u32) -> Option<ImageData> {
    if path.extension().is_some_and(|e| e == "svg") {
        return render_svg(path, max_side);
    }
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    let most = if max_side >= THUMB_SIDE {
        MAX_WALLPAPER_SIDE
    } else {
        MAX_SOURCE_SIDE
    };
    if width > most || height > most {
        return None;
    }
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1536 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if width > max_side || height > max_side {
        image = image.thumbnail(max_side, max_side);
    }
    let rgba = image.into_rgba8();
    ImageData::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
}

/// Rasterize an SVG to fit a `side` square.
fn render_svg(path: &Path, side: u32) -> Option<ImageData> {
    use resvg::tiny_skia::{Pixmap, Transform};
    use resvg::usvg::{Options, Tree};

    if std::fs::metadata(path).ok()?.len() > MAX_SVG_BYTES {
        return None;
    }
    let tree = Tree::from_data(&std::fs::read(path).ok()?, &Options::default()).ok()?;
    let size = tree.size();
    let scale = side as f32 / size.width().max(size.height());
    let width = (size.width() * scale).round().max(1.0) as u32;
    let height = (size.height() * scale).round().max(1.0) as u32;
    let mut pixmap = Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia premultiplies; the engine wants straight alpha.
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    ImageData::from_rgba(width, height, rgba)
}

/// A wallpaper's thumbnail: from `cache` when it was made before, else
/// decoded from the whole picture and kept there. Blocking.
pub(crate) fn thumbnail(path: &Path, cache: Option<&Path>) -> Option<ImageData> {
    let meta = std::fs::metadata(path).ok()?;
    let kept = cache.map(|dir| {
        let mut hasher = DefaultHasher::new();
        (path, meta.len(), meta.modified().ok()).hash(&mut hasher);
        dir.join(format!("{:016x}.png", hasher.finish()))
    });
    if let Some(data) = kept.as_deref().and_then(|kept| load(kept, THUMB_SIDE)) {
        return Some(data);
    }
    let data = load(path, THUMB_SIDE)?;
    if let Some(kept) = kept {
        keep(&kept, &data);
    }
    Some(data)
}

/// Save a thumbnail for next time; a cache that cannot be written is skipped.
fn keep(file: &Path, data: &ImageData) {
    let Some(dir) = file.parent() else { return };
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let tmp = file.with_extension("tmp");
    // Fast to write: a thumbnail is small whatever the compression.
    let encode = |out: std::fs::File| {
        PngEncoder::new_with_quality(out, CompressionType::Fast, FilterType::Adaptive).write_image(
            &data.rgba,
            data.width,
            data.height,
            image::ExtendedColorType::Rgba8,
        )
    };
    let saved = std::fs::create_dir_all(dir).is_ok()
        && std::fs::File::create(&tmp).is_ok_and(|out| encode(out).is_ok())
        && std::fs::rename(&tmp, file).is_ok();
    if !saved {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// A two-tone gradient, a different pair for each sample.
pub(crate) fn sample(index: usize) -> Option<ImageData> {
    const PAIRS: [([u8; 3], [u8; 3]); 7] = [
        ([4, 8, 18], [90, 104, 130]),
        ([20, 14, 52], [64, 70, 190]),
        ([232, 138, 74], [120, 48, 22]),
        ([160, 224, 222], [20, 74, 100]),
        ([16, 22, 60], [192, 84, 52]),
        ([10, 20, 48], [36, 88, 200]),
        ([240, 242, 250], [204, 212, 230]),
    ];
    let (top, bottom) = PAIRS[index % PAIRS.len()];
    let (width, height) = (160u32, 96u32);
    let rgba = (0..height)
        .flat_map(|y| {
            let t = f32::from(y as u16) / f32::from(height as u16 - 1);
            let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8;
            let pixel = [
                mix(top[0], bottom[0]),
                mix(top[1], bottom[1]),
                mix(top[2], bottom[2]),
                255,
            ];
            std::iter::repeat_n(pixel, width as usize)
        })
        .flatten()
        .collect();
    ImageData::from_rgba(width, height, rgba)
}

/// Decode `key`. Blocking: run it off the UI thread.
pub(crate) fn decode(key: PictureKey) -> Decoded {
    let data = match &key {
        PictureKey::File(path) => load(path, MAX_SIDE),
        PictureKey::Icon(name) => icons::Theme::current()
            .lookup(name, ICON_SIDE)
            .and_then(|path| load(&path, ICON_SIDE)),
        PictureKey::Hero(path) => load(path, HERO_SIDE),
        PictureKey::Thumbnail(path) => load(path, THUMB_SIDE),
        PictureKey::Shot(path) => load(path, SHOT_SIDE),
        PictureKey::Sample(index) => sample(*index),
        // The app's own directory first: flat, then laid out as a theme.
        PictureKey::AppIcon { name, theme_path } => {
            let mut theme = icons::Theme::current();
            theme.roots.insert(0, theme_path.clone());
            ["svg", "png"]
                .iter()
                .map(|ext| theme_path.join(format!("{name}.{ext}")))
                .find(|path| !name.contains('/') && path.is_file())
                .or_else(|| theme.lookup(name, ICON_SIDE))
                .and_then(|path| load(&path, ICON_SIDE))
        }
        // Handed over by `from_pixels`; there is no file to read.
        PictureKey::Pixels(..) | PictureKey::Clip(_) | PictureKey::TrayPixels(..) => None,
    };
    Decoded { key, data }
}

/// A PNG held in memory. Blocking: run it off the UI thread.
pub(crate) fn from_png(key: PictureKey, png: &[u8]) -> Decoded {
    let reader =
        || image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    let sane = reader()
        .into_dimensions()
        .is_ok_and(|(w, h)| w <= MAX_SOURCE_SIDE && h <= MAX_SOURCE_SIDE);
    let data = sane
        .then(|| crate::crash::contained(|| reader().decode().ok()).flatten())
        .flatten()
        .and_then(|full| {
            let small = if full.width() > PREVIEW_SIDE || full.height() > PREVIEW_SIDE {
                full.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE)
            } else {
                full
            }
            .into_rgba8();
            ImageData::from_rgba(small.width(), small.height(), small.into_raw())
        });
    Decoded { key, data }
}

/// Pixels already in memory, downscaled like any other picture.
pub(crate) fn from_pixels(key: PictureKey, image: &NotificationImage) -> Decoded {
    let data = match image {
        NotificationImage::Pixels {
            width,
            height,
            rgba,
        } => image::RgbaImage::from_raw(*width, *height, rgba.to_vec()).and_then(|full| {
            let full = image::DynamicImage::ImageRgba8(full);
            let small = if full.width() > MAX_SIDE || full.height() > MAX_SIDE {
                full.thumbnail(MAX_SIDE, MAX_SIDE)
            } else {
                full
            }
            .into_rgba8();
            ImageData::from_rgba(small.width(), small.height(), small.into_raw())
        }),
        NotificationImage::Named(_) => None,
    };
    Decoded { key, data }
}

/// How many pictures decode at once.
const DECODERS: usize = 2;

type Job = Box<dyn FnOnce() + Send>;

/// A couple of threads that decode pictures in turn, so a burst of
/// notification or launcher icons queues rather than starting a thread each.
/// The threads end when this is dropped.
#[derive(Debug)]
pub(crate) struct Decoders {
    jobs: mpsc::Sender<Job>,
}

impl Decoders {
    /// `None` when no thread could be started.
    pub(crate) fn start() -> Option<Self> {
        let (jobs, queue) = mpsc::channel::<Job>();
        let queue = Arc::new(Mutex::new(queue));
        let mut started = 0;
        for _ in 0..DECODERS {
            let queue = Arc::clone(&queue);
            let spawned = thread::Builder::new()
                .name("triton-picture".to_owned())
                .spawn(move || {
                    loop {
                        // The lock is held only while waiting for a job.
                        let job = match queue.lock() {
                            Ok(queue) => queue.recv(),
                            Err(_) => return,
                        };
                        match job {
                            Ok(job) => job(),
                            Err(_) => return,
                        }
                    }
                });
            match spawned {
                Ok(_) => started += 1,
                Err(err) => warn!(%err, "failed to start a picture decoder"),
            }
        }
        (started > 0).then_some(Self { jobs })
    }

    /// Queue `job`; `false` when every decoder has gone.
    pub(crate) fn run(&self, job: impl FnOnce() + Send + 'static) -> bool {
        self.jobs.send(Box::new(job)).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_of_pictures_shares_two_decoders() {
        let decoders = Decoders::start().expect("decoders");
        let (done, finished) = mpsc::channel();
        for n in 0..20 {
            let done = done.clone();
            assert!(decoders.run(move || {
                let me = thread::current();
                let _ = done.send((n, me.id(), me.name().map(str::to_owned)));
            }));
        }
        drop(done);
        let ran: Vec<_> = finished.iter().collect();
        assert_eq!(ran.len(), 20);
        assert!(
            ran.iter()
                .all(|(_, _, name)| name.as_deref() == Some("triton-picture"))
        );
        let threads: HashSet<_> = ran.iter().map(|(_, id, _)| *id).collect();
        assert!(threads.len() <= DECODERS, "{threads:?}");
    }

    fn key(name: &str) -> PictureKey {
        PictureKey::File(PathBuf::from(name))
    }

    #[test]
    fn requests_once_uploads_and_frees() {
        let mut pictures = Pictures::default();
        let mut store = ImageStore::default();
        let wanted = || HashSet::from([key("a")]);
        assert_eq!(pictures.retain(wanted()), vec![key("a")]);
        assert_eq!(pictures.retain(wanted()), vec![], "already loading");
        pictures.finish(Decoded {
            key: key("a"),
            data: ImageData::from_rgba(1, 1, vec![0; 4]),
        });
        assert_eq!(pictures.get(&key("a")), None, "not uploaded yet");
        pictures.sync(&mut store);
        let id = pictures.get(&key("a")).expect("uploaded");
        assert_eq!(store.dimensions(id), Some((1, 1)));
        pictures.retain(HashSet::new());
        pictures.sync(&mut store);
        assert_eq!(store.dimensions(id), None);
    }

    #[test]
    fn a_thumbnail_is_made_once_and_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let picture = dir.path().join("wide.png");
        image::RgbaImage::new(1280, 640)
            .save(&picture)
            .expect("write");
        let cache = dir.path().join("cache");
        let made = thumbnail(&picture, Some(&cache)).expect("made");
        assert_eq!((made.width, made.height), (THUMB_SIDE, THUMB_SIDE / 2));
        let kept: Vec<_> = std::fs::read_dir(&cache)
            .expect("cache")
            .flatten()
            .collect();
        assert_eq!(kept.len(), 1, "one file, no temp left");
        // The next one comes from the cache, whatever is in it.
        image::RgbaImage::new(4, 2)
            .save_with_format(kept[0].path(), image::ImageFormat::Png)
            .expect("swap");
        let again = thumbnail(&picture, Some(&cache)).expect("kept");
        assert_eq!((again.width, again.height), (4, 2));
    }

    #[test]
    fn large_files_are_downscaled_and_bad_ones_fail() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("big.png");
        image::RgbaImage::new(640, 320).save(&path).expect("write");
        let data = decode(PictureKey::File(path)).data.expect("decoded");
        assert_eq!((data.width, data.height), (128, 64));
        assert!(decode(key("/nonexistent")).data.is_none());
    }
}
