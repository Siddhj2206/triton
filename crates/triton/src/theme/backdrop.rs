//! The wallpaper behind the lock and login screens, dimmed, which no
//! compositor dim reaches.
//!
//! Both screens open over the shell's wallpaper and in its colours from their
//! first frame. The shell keeps what that takes for them ([`keep_picture`],
//! [`keep_accent`]): the picture already decoded to the size of the screens,
//! and the colour its theme grows from. Reading those back is quick enough
//! to do before the first frame; decoding the wallpaper is not.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ::image::ImageEncoder as _;
use tracing::warn;
use triton_design::color::{Color, Variant};
use triton_engine::{
    Element, Gradient, ImageData, ImageFit, ImageId, ImageStore, ImageStyle, Rgba, box_, image,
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
const MAGIC: &str = "triton-backdrop 1";
/// What darkens the picture under the date and the clock.
const NIGHT: Rgba = Rgba::from_color(triton_design::swatch::LOCK_NIGHT);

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
        let Self::Ready(id) = *self else {
            return root;
        };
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
        root.child(
            image(id, style)
                .absolute()
                .inset_xy(0.0, 0.0)
                .size(width, height),
        )
        .child(layer().bg(Rgba::new(0.0, 0.0, 0.0, dim)))
        .child(layer().bg_gradient(fade(0.0, 0.3, 0.35)))
        .child(layer().bg_gradient(fade(std::f32::consts::FRAC_PI_2, 0.25, 0.12)))
    }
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

    fn line(&self) -> Option<String> {
        let path = self.path.to_str().filter(|p| !p.contains('\n'))?;
        let (width, height) = self.cover;
        Some(format!(
            "{MAGIC}\t{width}x{height}\t{}\t{}\t{path}\n",
            self.len, self.modified
        ))
    }

    fn parse(line: &str) -> Option<Self> {
        let mut words = line.splitn(5, '\t');
        if words.next()? != MAGIC {
            return None;
        }
        let (width, height) = words.next()?.split_once('x')?;
        Some(Self {
            cover: (width.parse().ok()?, height.parse().ok()?),
            len: words.next()?.parse().ok()?,
            modified: words.next()?.parse().ok()?,
            path: PathBuf::from(words.next()?),
        })
    }
}

/// What the kept picture in `dir` says it was made from.
fn kept_source(dir: &Path) -> Option<Source> {
    use std::io::BufRead as _;
    let file = std::fs::File::open(dir.join(PICTURE)).ok()?;
    let mut line = String::new();
    std::io::BufReader::new(file).read_line(&mut line).ok()?;
    Source::parse(line.strip_suffix('\n')?)
}

/// `bytes` into `dir/name`, for the login screen to read as well. Blocking.
fn keep(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let file = dir.join(name);
    fs_util::atomic_write_bytes(&file, bytes, name)
        .map_err(|(op, path, err)| format!("{op} {}: {err}", path.display()))?;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))
        .map_err(|err| format!("{}: {err}", file.display()))
}

/// Keep `wallpaper` in each of `dirs`, decoded to cover `cover`, where what
/// is there was not already made from it. Blocking: it decodes. Nothing is
/// written once `wanted` says a newer picture has been asked for.
pub(crate) fn keep_picture(
    wallpaper: &Path,
    cover: (u32, u32),
    dirs: &[PathBuf],
    wanted: &dyn Fn() -> bool,
) -> Result<(), String> {
    let source = Source::of(wallpaper, cover)
        .ok_or_else(|| format!("cannot read {}", wallpaper.display()))?;
    let stale: Vec<&PathBuf> = (dirs.iter())
        .filter(|dir| kept_source(dir).as_ref() != Some(&source))
        .collect();
    if stale.is_empty() || !wanted() {
        return Ok(());
    }
    let line = source
        .line()
        .ok_or_else(|| format!("{} cannot be named in a line", wallpaper.display()))?;
    let decoded = WallpaperImage::decode(wallpaper, cover).map_err(|err| err.to_string())?;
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

/// The picture kept in `dir`, decoded. With `wallpaper`, only one made from
/// that file as it is now. Blocking, and quick.
pub(crate) fn kept_picture(dir: &Path, wallpaper: Option<&Path>) -> Option<ImageData> {
    let bytes = std::fs::read(dir.join(PICTURE)).ok()?;
    let end = bytes.iter().position(|&b| b == b'\n')?;
    let source = Source::parse(std::str::from_utf8(&bytes[..end]).ok()?)?;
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
    ImageData::from_rgba(width, height, decoded.into_raw())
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

/// The colours kept in `dir`.
pub(crate) fn kept_theme(dir: &Path) -> Option<Theme> {
    let text = std::fs::read_to_string(dir.join(ACCENT)).ok()?;
    let hex = text.trim().strip_prefix('#').filter(|h| h.len() == 6)?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some(theme_from(Color::from_rgb8(r, g, b)))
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

        let image = kept_picture(&kept, Some(&wall)).expect("comes back");
        assert_eq!((image.width, image.height), (16, 8));
        assert!(kept_picture(&kept, None).is_some());
        assert!(kept_picture(&kept, Some(&dir.path().join("other.png"))).is_none());

        // Changed on disk: no longer what was kept.
        ::image::RgbaImage::new(8, 8).save(&wall).expect("save");
        assert!(kept_picture(&kept, Some(&wall)).is_none());
    }

    #[test]
    fn the_kept_colour_comes_back_as_the_same_theme() {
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
}
