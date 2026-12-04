//! The wallpaper behind the lock and login screens, which no compositor blur
//! or dim reaches: blurred and tinted for the login screen, only dimmed for
//! the lock.

use std::path::Path;

use tracing::warn;
use triton_design::color::{Scheme, Variant};
use triton_engine::{
    Element, Gradient, ImageData, ImageFit, ImageId, ImageStore, ImageStyle, Rgba, box_, image,
};
use triton_kit::Theme;

use crate::theme::pipeline::scheme_from_seed;
use crate::theme::wallpaper::{COVER_4K, WallpaperImage};

const BLUR: f32 = 0.6;
/// How much of the surface colour lies over the picture.
const SHADE: f32 = 0.4;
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

    /// Lay the picture and its tint over `root`, which is `width` by `height`.
    pub(crate) fn under<M>(
        &self,
        root: Element<M>,
        scheme: &Scheme,
        width: f32,
        height: f32,
    ) -> Element<M> {
        let Self::Ready(id) = *self else {
            return root;
        };
        let style = ImageStyle {
            fit: ImageFit::Cover,
            blur: BLUR,
            ..ImageStyle::default()
        };
        root.child(
            image(id, style)
                .absolute()
                .inset_xy(0.0, 0.0)
                .size(width, height),
        )
        .child(
            box_()
                .absolute()
                .inset_xy(0.0, 0.0)
                .size(width, height)
                .bg(Rgba::from_color(scheme.surface).with_alpha(SHADE)),
        )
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
