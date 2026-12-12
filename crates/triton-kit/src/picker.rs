//! Rows and discs shared by keyboard-driven pickers.

use crate::Theme;
use crate::metric::picker as m;
use crate::surface::row_inks;
use crate::theme::StateLayerExt;
use triton_design::shape::CORNER_SMOOTHING;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, NodeKey, Rgba, box_, col, row, text};

/// A round holder for an app icon, a picture or a glyph.
pub fn picker_disc<M>(size: f32, content: Element<M>, theme: &Theme) -> Element<M> {
    box_()
        .size(size, size)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .pill(size)
        .bg(theme.veil())
        .child(content)
}

/// Content and behavior of a [`picker_row`].
#[derive(Debug)]
pub struct PickerRow<M> {
    pub key: NodeKey,
    /// Usually a [`picker_disc`].
    pub leading: Element<M>,
    pub title: String,
    /// What sits under the title: text, or the row's actions.
    pub below: Option<Element<M>>,
    pub selected: bool,
    /// A marker or key hint at the far end.
    pub trailing: Option<Element<M>>,
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> Default for PickerRow<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            leading: triton_engine::box_(),
            title: String::new(),
            below: None,
            selected: false,
            trailing: None,
            on_click: None,
        }
    }
}
/// One result of a picker: the bare style of the kit's selectable row, where
/// [`list_row`](crate::list_row) is the grouped one. Bare at rest; the
/// selection is filled. Inks come from [`row_inks`].
pub fn picker_row<M: 'static>(theme: &Theme, spec: PickerRow<M>) -> Element<M> {
    crate::require_key(spec.key, "picker_row");
    let (ink, _) = row_inks(spec.selected, theme);
    let fill = if spec.selected {
        Rgba::from_color(theme.scheme.secondary_container)
    } else {
        Rgba::TRANSPARENT
    };
    let mut el = row()
        .id(spec.key)
        .w_full()
        .h(m::ROW)
        .flex_shrink(0.0)
        .px(m::PAD)
        .gap(m::GAP)
        .items_center()
        .rounded(m::RADIUS)
        .smoothing(CORNER_SMOOTHING)
        .bg(fill)
        .child(spec.leading)
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .child(text(spec.title, TypeStyle::LABEL_L, ink).truncate())
                .child_opt(spec.below),
        )
        .child_opt(spec.trailing);
    if let Some(click) = spec.on_click {
        el = el.state_layers(fill, ink).on_click(click);
    }
    el
}
