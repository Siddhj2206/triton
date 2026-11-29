//! Rows and discs shared by keyboard-driven pickers.

use triton_design::color::STATE_LAYER;
use triton_design::metric::picker as m;
use triton_design::typography::TypeStyle;
use triton_engine::{Element, NodeKey, Rgba, Theme, box_, col, row, text};

/// A round holder for an app icon, a picture or a glyph.
pub fn disc<M>(size: f32, content: Element<M>, theme: &Theme) -> Element<M> {
    box_()
        .size(size, size)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .rounded(size * 0.5)
        .smoothing(0.0)
        .bg(theme.veil())
        .child(content)
}

/// Content and behavior of a [`picker_row`].
pub struct PickerRow<M> {
    pub key: NodeKey,
    /// Usually a [`disc`].
    pub leading: Element<M>,
    pub title: String,
    /// What sits under the title: text, or the row's actions.
    pub below: Option<Element<M>>,
    pub selected: bool,
    /// A marker or key hint at the far end.
    pub trailing: Option<Element<M>>,
    pub on_click: Box<dyn Fn() -> M>,
}

impl<M> std::fmt::Debug for PickerRow<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickerRow")
            .field("title", &self.title)
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

/// The text colors of a row or card by selection: `(title, subtitle)`.
pub fn picker_inks(selected: bool, theme: &Theme) -> (Rgba, Rgba) {
    let s = &theme.scheme;
    if selected {
        let ink = Rgba::from_color(s.on_secondary_container);
        (ink, ink)
    } else {
        (
            Rgba::from_color(s.on_surface),
            Rgba::from_color(s.on_surface_variant),
        )
    }
}

/// One result of a picker. Bare at rest; the selection is filled.
pub fn picker_row<M: 'static>(spec: PickerRow<M>, theme: &Theme) -> Element<M> {
    let (ink, _) = picker_inks(spec.selected, theme);
    let fill = if spec.selected {
        Rgba::from_color(theme.scheme.secondary_container)
    } else {
        Rgba::TRANSPARENT
    };
    let on_click = spec.on_click;
    row()
        .id(spec.key)
        .w_full()
        .h(m::ROW)
        .flex_shrink(0.0)
        .px(m::PAD)
        .gap(m::GAP)
        .items_center()
        .rounded(m::RADIUS)
        .bg(fill)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(on_click)
        .child(spec.leading)
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .clip()
                .child(text(spec.title, TypeStyle::LABEL_L, ink))
                .child_opt(spec.below),
        )
        .child_opt(spec.trailing)
}
