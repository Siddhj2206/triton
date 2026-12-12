//! The wallpaper behind the lock and login screens, dimmed, which no
//! compositor dim reaches.
//!
//! Both screens open over the shell's wallpaper and in its colours from their
//! first frame. The shell keeps what that takes for them ([`keep_picture`],
//! [`keep_accent`]): the picture already decoded to the size of the screens,
//! and the colour its theme grows from. Reading those back is quick enough
//! to do before the first frame; decoding the wallpaper is not.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ::image::ImageEncoder as _;
use tracing::warn;
use triton_design::color::{Color, Variant};
use triton_engine::{
    Element, Gradient, ImageData, ImageFit, ImageId, ImageStore, ImageStyle, Rgba,
    SubtreeTransform, box_, image,
};
use triton_kit::Theme;

use crate::theme::pipeline::scheme_from_seed;
use crate::theme::wallpaper::{COVER_4K, WallpaperImage};
use crate::util::fs_util;

/// The kept picture: a line saying what it was made from, then QOI.
pub(crate) const PICTURE: &str = "backdrop";
/// The kept colour, as `#rrggbb`.
pub(crate) const ACCENT: &str = "accent";
/// What the login screen, which cannot read a home directory, is given.
pub(crate) const GREETER_DIR: &str = "/var/lib/triton-greeter";
const MAGIC_V1: &str = "triton-backdrop 1";
const MAGIC_V2: &str = "triton-backdrop 2";
/// What darkens the picture under the date and the clock.
const NIGHT: Rgba = Rgba::from_color(triton_design::swatch::LOCK_NIGHT);

/// A wallpaper restored from the kept QOI cache alongside the pixel cover it
/// was decoded for.
pub(crate) struct KeptWallpaper {
    pub image: WallpaperImage,
    pub cover: (u32, u32),
}

#[derive(Debug, Default)]
pub(crate) enum Backdrop {
    #[default]
    None,
    Pending(ImageData),
    Ready(ImageId),
}

impl Backdrop {
    /// Hand a decoded picture to the engine.
    pub(crate) fn sync(&mut self, images: &mut ImageStore) {
        if let Self::Pending(data) = self {
            let data = std::mem::replace(
                data,
                ImageData {
                    width: 0,
                    height: 0,
                    rgba: Vec::new(),
                },
            );
            *self = Self::Ready(images.insert(data));
        }
    }

    /// Lay the sharp picture over `root`, darkened by `dim` and a little more
    /// along the left and top, where text sits on it.
    pub(crate) fn dimmed<M>(
        &self,
        root: Element<M>,
        dim: f32,
        width: f32,
        height: f32,
    ) -> Element<M> {
        self.dimmed_scaled(root, dim, width, height, 1.0)
    }

    /// Like [`Self::dimmed`], scaling the wallpaper about the viewport centre
    /// inside a clipped container for staged lock/unlock depth transitions.
    pub(crate) fn dimmed_scaled<M>(
        &self,
        root: Element<M>,
        dim: f32,
        width: f32,
        height: f32,
        scale: f32,
    ) -> Element<M> {
        let Self::Ready(id) = *self else {
            return root;
        };
        dimmed_image_scaled(root, id, dim, width, height, scale)
    }
}

/// Lay `id` over `root` with the exact lock/greeter dim, edge vignettes, and
/// an explicit wallpaper depth `scale` (`1.0` at rest) clipped to `(width, height)`,
/// so the shell's pre-lock bridge and the lock/greeter surfaces match pixel for
/// pixel.
pub(crate) fn dimmed_image_scaled<M>(
    root: Element<M>,
    id: ImageId,
    dim: f32,
    width: f32,
    height: f32,
    scale: f32,
) -> Element<M> {
    let style = ImageStyle {
        fit: ImageFit::Cover,
        ..ImageStyle::default()
    };
    let layer = || box_().absolute().inset_xy(0.0, 0.0).size(width, height);
    let fade = |angle: f32, strength: f32, end: f32| {
        Gradient::linear(angle)
            .stop(0.0, NIGHT.with_alpha(strength))
            .stop(end, NIGHT.with_alpha(0.0))
            .stop(1.0, NIGHT.with_alpha(0.0))
    };
    let mut pic = image(id, style).size(width, height);
    if (scale - 1.0).abs() > 1e-4 {
        pic = pic.transform(SubtreeTransform::scaling(scale));
    }
    root.child(layer().clip().child(pic))
        .child(layer().bg(Rgba::new(0.0, 0.0, 0.0, dim)))
        .child(layer().bg_gradient(fade(0.0, 0.3, 0.35)))
        .child(layer().bg_gradient(fade(std::f32::consts::FRAC_PI_2, 0.25, 0.12)))
}

/// Read the picture at `path` and take dark colours from it. Blocking.
pub(crate) fn decode(path: &Path) -> Option<(ImageData, Theme)> {
    match WallpaperImage::decode(path, COVER_4K) {
        Ok(image) => {
            let theme = Theme {
                scheme: scheme_from_seed(image.seed, Variant::Dark),
                variant: Variant::Dark,
            };
            Some((image.data, theme))
        }
        Err(err) => {
            warn!(%err, "no picture behind the screen");
            None
        }
    }
}

/// The lock and login screens' colours, grown from `seed`.
pub(crate) fn theme_from(seed: Color) -> Theme {
    Theme {
        scheme: scheme_from_seed(seed, Variant::Dark),
        variant: Variant::Dark,
    }
}

/// What a kept picture was made from: the wallpaper as it was on disk, and
/// the size it was asked to cover.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    path: PathBuf,
    len: u64,
    modified: u128,
    cover: (u32, u32),
}

impl Source {
    fn of(path: &Path, cover: (u32, u32)) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            path: path.to_path_buf(),
            len: meta.len(),
            modified: modified.as_nanos(),
            cover,
        })
    }

    fn covers(&self, expected: &Self) -> bool {
        self.path == expected.path
            && self.len == expected.len
            && self.modified == expected.modified
            && self.cover.0 >= expected.cover.0
            && self.cover.1 >= expected.cover.1
    }

    fn line_v2(&self, seed: Color, mean_luminance: f32) -> Option<String> {
        let path = self.path.to_str().filter(|p| !p.contains('\n'))?;
        let (width, height) = self.cover;
        let hex = crate::theme::pipeline::hex6(seed);
        Some(format!(
            "{MAGIC_V2}\t{width}x{height}\t{}\t{}\t{hex}\t{mean_luminance:.6}\t{path}\n",
            self.len, self.modified
        ))
    }

    fn parse(line: &str) -> Option<(Self, Option<(Color, f32)>)> {
        let (magic, rest) = line.split_once('\t')?;
        match magic {
            MAGIC_V1 => {
                let mut words = rest.splitn(4, '\t');
                let (width, height) = words.next()?.split_once('x')?;
                let source = Self {
                    cover: (width.parse().ok()?, height.parse().ok()?),
                    len: words.next()?.parse().ok()?,
                    modified: words.next()?.parse().ok()?,
                    path: PathBuf::from(words.next()?),
                };
                Some((source, None))
            }
            MAGIC_V2 => {
                let mut words = rest.splitn(6, '\t');
                let (width, height) = words.next()?.split_once('x')?;
                let len = words.next()?.parse().ok()?;
                let modified = words.next()?.parse().ok()?;
                let seed = parse_hex6(words.next()?)?;
                let mean_luminance = words.next()?.parse().ok()?;
                let path = PathBuf::from(words.next()?);
                let source = Self {
                    cover: (width.parse().ok()?, height.parse().ok()?),
                    len,
                    modified,
                    path,
                };
                Some((source, Some((seed, mean_luminance))))
            }
            _ => None,
        }
    }
}

fn parse_hex6(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#').filter(|h| h.len() == 6)?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some(Color::from_rgb8(r, g, b))
}

/// What the kept picture in `dir` says it was made from (only current v2 caches
/// count as fresh so older v1 files upgrade on the next write).
fn kept_source(dir: &Path) -> Option<Source> {
    use std::io::BufRead as _;
    let file = std::fs::File::open(dir.join(PICTURE)).ok()?;
    let mut line = String::new();
    std::io::BufReader::new(file).read_line(&mut line).ok()?;
    let (source, meta) = Source::parse(line.strip_suffix('\n')?)?;
    meta.map(|_| source)
}

/// `bytes` into `dir/name` with `0o644` applied before `rename` so the login
/// screen (`greetd`) never sees a restrictive mode. Blocking.
fn keep(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let file = dir.join(name);
    fs_util::atomic_write_bytes_with_mode(&file, bytes, name, Some(0o644))
        .map_err(|(op, path, err)| format!("{op} {}: {err}", path.display()))
}

/// Partition `dirs` into directories that already hold an up-to-date v2 cache
/// covering `source` and directories that still need to be written.
fn partition_dirs<'a>(
    dirs: &'a [PathBuf],
    source: &Source,
) -> (Option<&'a PathBuf>, Vec<&'a PathBuf>) {
    let mut fresh = None;
    let mut stale = Vec::new();
    for dir in dirs {
        if kept_source(dir).is_some_and(|kept| kept.covers(source)) {
            if fresh.is_none() {
                fresh = Some(dir);
            }
        } else {
            stale.push(dir);
        }
    }
    (fresh, stale)
}

/// Keep an already-decoded `decoded` wallpaper in each of `dirs`, where what is
/// there was not already made from it. Blocking (encodes QOI, no PNG/JPEG
/// re-decode).
pub(crate) fn keep_decoded_picture(
    wallpaper: &Path,
    cover: (u32, u32),
    decoded: &WallpaperImage,
    dirs: &[PathBuf],
    wanted: &dyn Fn() -> bool,
) -> Result<(), String> {
    let source = Source::of(wallpaper, cover)
        .ok_or_else(|| format!("cannot read {}", wallpaper.display()))?;
    let (fresh, stale) = partition_dirs(dirs, &source);
    if stale.is_empty() || !wanted() {
        return Ok(());
    }
    if let Some(src_dir) = fresh
        && let Ok(bytes) = std::fs::read(src_dir.join(PICTURE))
    {
        if !wanted() {
            return Ok(());
        }
        return keep_in_each(stale.into_iter(), PICTURE, &bytes);
    }
    let line = source
        .line_v2(decoded.seed, decoded.mean_luminance)
        .ok_or_else(|| format!("{} cannot be named in a line", wallpaper.display()))?;
    let data = &decoded.data;
    let mut bytes = line.into_bytes();
    ::image::codecs::qoi::QoiEncoder::new(&mut bytes)
        .write_image(
            &data.rgba,
            data.width,
            data.height,
            ::image::ExtendedColorType::Rgba8,
        )
        .map_err(|err| err.to_string())?;
    if !wanted() {
        return Ok(());
    }
    keep_in_each(stale.into_iter(), PICTURE, &bytes)
}

/// Keep `wallpaper` in each of `dirs`, decoded to cover `cover`, where what
/// is there was not already made from it. Blocking: it decodes (unless another
/// directory in `dirs` already holds a fresh v2 copy, which is copied directly).
/// Nothing is written once `wanted` says a newer picture has been asked for.
pub(crate) fn keep_picture(
    wallpaper: &Path,
    cover: (u32, u32),
    dirs: &[PathBuf],
    wanted: &dyn Fn() -> bool,
) -> Result<(), String> {
    let source = Source::of(wallpaper, cover)
        .ok_or_else(|| format!("cannot read {}", wallpaper.display()))?;
    let (fresh, stale) = partition_dirs(dirs, &source);
    if stale.is_empty() || !wanted() {
        return Ok(());
    }
    if let Some(src_dir) = fresh
        && let Ok(bytes) = std::fs::read(src_dir.join(PICTURE))
    {
        if !wanted() {
            return Ok(());
        }
        return keep_in_each(stale.into_iter(), PICTURE, &bytes);
    }
    let decoded = WallpaperImage::decode(wallpaper, cover).map_err(|err| err.to_string())?;
    keep_decoded_picture(wallpaper, cover, &decoded, dirs, wanted)
}

/// The picture kept in `dir`, decoded along with its seed, luminance, and cover
/// size. With `wallpaper`, only one made from that file as it is now. Blocking,
/// and quick (QOI decode, no re-quantization for v2 caches).
pub(crate) fn kept_wallpaper(dir: &Path, wallpaper: Option<&Path>) -> Option<KeptWallpaper> {
    let file = dir.join(PICTURE);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                warn!(%err, path = %file.display(), "cannot read kept picture");
            }
            return None;
        }
    };
    let end = bytes.iter().position(|&b| b == b'\n')?;
    let (source, meta) = Source::parse(std::str::from_utf8(&bytes[..end]).ok()?)?;
    if let Some(wallpaper) = wallpaper
        && Source::of(wallpaper, source.cover).as_ref() != Some(&source)
    {
        return None;
    }
    let decoded =
        ::image::load_from_memory_with_format(&bytes[end + 1..], ::image::ImageFormat::Qoi)
            .map_err(|err| warn!(%err, dir = %dir.display(), "the kept picture is broken"))
            .ok()?
            .into_rgba8();
    let (width, height) = decoded.dimensions();
    let data = ImageData::from_rgba(width, height, decoded.into_raw())?;
    let path = wallpaper
        .map(Path::to_path_buf)
        .unwrap_or_else(|| source.path.clone());
    let image = match meta {
        Some((seed, mean_luminance)) => WallpaperImage {
            path,
            data,
            mean_luminance,
            seed,
        },
        None => WallpaperImage::from_data(path, data),
    };
    Some(KeptWallpaper {
        image,
        cover: source.cover,
    })
}

/// Keep `seed`, the colour the shell's theme grows from, in each of `dirs`.
pub(crate) fn keep_accent(seed: Color, dirs: &[PathBuf]) -> Result<(), String> {
    let text = format!("{}\n", crate::theme::pipeline::hex6(seed));
    keep_in_each(dirs.iter(), ACCENT, text.as_bytes())
}

/// `bytes` into `name` in each of `dirs`: one that cannot be written leaves
/// the others to be. The first failure is told.
fn keep_in_each<'a>(
    dirs: impl Iterator<Item = &'a PathBuf>,
    name: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let mut failed = Ok(());
    for dir in dirs {
        if let Err(err) = keep(dir, name, bytes) {
            failed = failed.and(Err(err));
        }
    }
    failed
}

/// The accent seed colour kept in `dir`.
pub(crate) fn kept_seed(dir: &Path) -> Option<Color> {
    let file = dir.join(ACCENT);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                warn!(%err, path = %file.display(), "cannot read kept accent");
            }
            return None;
        }
    };
    parse_hex6(&text)
}

/// The colours kept in `dir`.
pub(crate) fn kept_theme(dir: &Path) -> Option<Theme> {
    kept_seed(dir).map(theme_from)
}

/// Use the first saved accent independently of the wallpaper cache. Lock
/// screens require a matching choice. A greeter may use any kept wallpaper.
pub(crate) fn initial(
    dirs: &[&Path],
    path: Option<&Path>,
    require_choice: bool,
) -> (Option<Theme>, Backdrop) {
    let accent = dirs.iter().find_map(|dir| kept_theme(dir));
    if require_choice && path.is_none() {
        return (accent, Backdrop::None);
    }
    let expected = if require_choice { path } else { None };
    if let Some(kept) = dirs.iter().find_map(|dir| kept_wallpaper(dir, expected)) {
        return (
            accent.or_else(|| Some(theme_from(kept.image.seed))),
            Backdrop::Pending(kept.image.data),
        );
    }
    if let Some((image, theme)) = path.and_then(decode) {
        return (accent.or(Some(theme)), Backdrop::Pending(image));
    }
    (accent, Backdrop::None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(dir: &Path) -> PathBuf {
        let path = dir.join("wall.png");
        let pixels = ::image::RgbaImage::from_fn(64, 32, |x, y| {
            ::image::Rgba([(x * 4) as u8, (y * 8) as u8, 200, 255])
        });
        pixels.save(&path).expect("save");
        path
    }

    #[test]
    fn a_kept_picture_comes_back_only_for_the_wallpaper_it_was_made_from() {
        let dir = tempfile::tempdir().expect("tempdir");
        let wall = picture(dir.path());
        let kept = dir.path().join("kept");
        keep_picture(&wall, (16, 8), std::slice::from_ref(&kept), &|| true).expect("kept");

        let kept_wall = kept_wallpaper(&kept, Some(&wall)).expect("comes back");
        assert_eq!(
            (kept_wall.image.data.width, kept_wall.image.data.height),
            (16, 8)
        );
        assert_eq!(kept_wall.cover, (16, 8));
        assert!(kept_wallpaper(&kept, None).is_some());
        assert!(kept_wallpaper(&kept, Some(&dir.path().join("other.png"))).is_none());

        // Changed on disk: no longer what was kept.
        ::image::RgbaImage::new(8, 8).save(&wall).expect("save");
        assert!(kept_wallpaper(&kept, Some(&wall)).is_none());
    }

    #[test]
    fn kept_decoded_wallpaper_round_trips_seed_and_luminance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let wall = picture(dir.path());
        let kept = dir.path().join("kept");
        let decoded = WallpaperImage::decode(&wall, (16, 8)).expect("decode");
        keep_decoded_picture(
            &wall,
            (16, 8),
            &decoded,
            std::slice::from_ref(&kept),
            &|| true,
        )
        .expect("kept");

        let restored = kept_wallpaper(&kept, Some(&wall)).expect("restored");
        assert_eq!(restored.cover, (16, 8));
        assert_eq!(restored.image.seed, decoded.seed);
        assert!((restored.image.mean_luminance - decoded.mean_luminance).abs() < 1e-4);
    }

    #[test]
    fn the_kept_colour_comes_back_as_the_same_theme() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let seed = Color::from_rgb8(0x33, 0x66, 0x99);
        keep_accent(seed, &[dir.path().to_path_buf()]).expect("kept");
        assert_eq!(kept_theme(dir.path()), Some(theme_from(seed)));
        let mode = std::fs::metadata(dir.path().join(ACCENT))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    #[test]
    fn keep_picture_copies_fresh_v2_cache_to_greeter_dir_with_world_read_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let wall = picture(dir.path());
        let user_dir = dir.path().join("state");
        let greeter_dir = dir.path().join("greeter");
        std::fs::create_dir_all(&user_dir).expect("state dir");
        std::fs::create_dir_all(&greeter_dir).expect("greeter dir");

        keep_picture(&wall, (32, 16), std::slice::from_ref(&user_dir), &|| true).expect("first");
        let user_bytes = std::fs::read(user_dir.join(PICTURE)).expect("user bytes");

        // Requesting a smaller cover copies the already-sufficient v2 cache
        // verbatim into the greeter directory with 0o644 permissions.
        keep_picture(
            &wall,
            (16, 8),
            &[user_dir.clone(), greeter_dir.clone()],
            &|| true,
        )
        .expect("synced");

        let greeter_bytes = std::fs::read(greeter_dir.join(PICTURE)).expect("greeter bytes");
        assert_eq!(greeter_bytes, user_bytes);
        let mode = std::fs::metadata(greeter_dir.join(PICTURE))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644);
    }
}
