//! Dense tables: a [`table_header`] of sortable column heads over
//! [`table_row`]s, for lists of many figures (processes, readings) where a
//! [`crate::list_row`] would be too tall.
//!
//! The first column flexes and is start-aligned; every other column has a
//! fixed width and is end-aligned, so figures line up under their heads.

use crate::Theme;
use crate::surface::row_inks;
use crate::theme::StateLayerExt;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::style::{Edges, FontSpec, Rgba};
use triton_engine::ui::{ClickHandler, Element, NodeKey, col, icon, row, text};

/// How tall a table's rows are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TableDensity {
    /// A window's table: rows `table.row` tall, and two-line heads with the
    /// column's total under its name.
    #[default]
    Regular,
    /// A popout's table: rows `table.row_compact` tall, one-line heads.
    Compact,
}

impl TableDensity {
    fn row(self) -> f32 {
        match self {
            Self::Regular => metric::table::ROW,
            Self::Compact => metric::table::ROW_COMPACT,
        }
    }
}

/// Which way a column is sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDir {
    Ascending,
    Descending,
}

/// One column's head in a [`table_header`].
pub struct TableColumn<M> {
    pub label: String,
    /// `None` for the flexible first column, else its fixed width.
    pub width: Option<f32>,
    /// Set on the column the rows are sorted by: its head is lit and shows
    /// the direction.
    pub sorted: Option<SortDir>,
    /// A second line under the name (the machine's share of the column); only
    /// [`TableDensity::Regular`] shows it.
    pub total: Option<String>,
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> Default for TableColumn<M> {
    fn default() -> Self {
        Self {
            label: String::new(),
            width: None,
            sorted: None,
            total: None,
            on_click: None,
        }
    }
}

impl<M> std::fmt::Debug for TableColumn<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TableColumn")
            .field("label", &self.label)
            .field("width", &self.width)
            .field("sorted", &self.sorted)
            .field("total", &self.total)
            .field("on_click", &self.on_click.is_some())
            .finish()
    }
}

/// Lays a cell out for its column: the flexible one start-aligned and
/// shrinkable, a fixed one end-aligned at its width.
fn place<M>(cell: Element<M>, width: Option<f32>) -> Element<M> {
    let pad = metric::table::CELL_PAD;
    match width {
        Some(w) => cell
            .w(w)
            .flex_shrink(0.0)
            .justify_end()
            .p(Edges::new(0.0, pad, 0.0, 0.0)),
        None => cell.flex_1().min_w(0.0).p(Edges::new(0.0, 0.0, 0.0, pad)),
    }
}

/// The heads of a table's columns, in `LABEL_S` `on_surface_variant`; the
/// sorted one is `primary` with an arrow. A head with `on_click` answers the
/// pointer like a button.
pub fn table_header<M: 'static>(
    theme: &Theme,
    density: TableDensity,
    columns: Vec<TableColumn<M>>,
) -> Element<M> {
    let s = &theme.scheme;
    let muted = Rgba::from_color(s.on_surface_variant);
    let lit = Rgba::from_color(s.primary);
    let strong = Rgba::from_color(s.on_surface);
    let two_lines = density == TableDensity::Regular;
    let height = if two_lines {
        metric::table::HEADER
    } else {
        density.row()
    };
    let heads = columns.into_iter().map(|column| {
        let color = if column.sorted.is_some() { lit } else { muted };
        let arrow = column.sorted.map(|dir| {
            let glyph = match dir {
                SortDir::Ascending => Icon::ArrowUpward,
                SortDir::Descending => Icon::ArrowDownward,
            };
            icon(glyph, IconStyle::Outlined, metric::table::ARROW, color)
        });
        let name = row()
            .gap(metric::table::ARROW_GAP)
            .items_center()
            .child_opt(arrow)
            .child(text(column.label, TypeStyle::LABEL_S, color));
        let mut words = col().child(name);
        if column.width.is_some() {
            words = words.items_end();
        }
        // Every head is two lines, so the names line up across the row.
        if two_lines {
            words = words.child(text(
                column.total.unwrap_or_default(),
                FontSpec::from(TypeStyle::LABEL_L).tabular(),
                strong,
            ));
        }
        let mut cell = row().h_full().items_center().rounded(RADII.sm);
        if let Some(click) = column.on_click {
            cell = cell.state_layers(Rgba::TRANSPARENT, strong).on_click(click);
        }
        place(cell.child(words), column.width)
    });
    row()
        .h(height)
        .w_full()
        .flex_shrink(0.0)
        .items_center()
        .children(heads)
}

/// One row of a table: `cells` paired with their column's width (`None` for
/// the flexible first). `selected` paints `secondary_container`; colour the
/// cells' text with [`row_inks`].
pub fn table_row<M: 'static>(
    key: impl Into<NodeKey>,
    density: TableDensity,
    selected: bool,
    theme: &Theme,
    on_click: Option<ClickHandler<M>>,
    cells: Vec<(Element<M>, Option<f32>)>,
) -> Element<M> {
    let bg = if selected {
        Rgba::from_color(theme.scheme.secondary_container)
    } else {
        Rgba::TRANSPARENT
    };
    let (ink, _) = row_inks(selected, theme);
    let mut el = row()
        .id(key)
        .h(density.row())
        .w_full()
        .flex_shrink(0.0)
        .items_center()
        .rounded(RADII.sm)
        .bg(bg)
        .children(
            cells
                .into_iter()
                .map(|(cell, width)| place(row().items_center().child(cell), width)),
        );
    if let Some(click) = on_click {
        el = el.state_layers(bg, ink).on_click(click);
    }
    el
}
