//! The wallpaper behind the lock and login screens: blurred here, since no
//! compositor blur reaches a session lock, and tinted.

use std::path::Path;

use tracing::warn;
use triton_design::color::{Scheme, Variant};
use triton_engine::{
    Element, ImageData, ImageFit, ImageId, ImageStore, ImageStyle, Rgba, Theme, box_, image,
};

use crate::theme_pipeline::extract_scheme;
use crate::wallpaper::WallpaperImage;

const BLUR: f32 = 0.6;
/// How much of the surface colour lies over the picture.
const SHADE: f32 = 0.4;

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
}

/// Read the picture at `path` and take dark colours from it. Blocking.
pub(crate) fn decode(path: &Path) -> Option<(ImageData, Theme)> {
    match WallpaperImage::decode(path) {
        Ok(image) => {
            let theme = Theme {
                scheme: extract_scheme(&image.data, Variant::Dark),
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
