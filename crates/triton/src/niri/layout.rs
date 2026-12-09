//! niri's `layout` section and global corner radius: what is set now, and what
//! Triton sets, kept in `triton/settings.kdl`.
//!
//! niri merges `layout` setting by setting, so Triton writes only what was
//! changed.

use std::path::Path;

use kdl::{KdlDocument, KdlNode};

use crate::niri::files::{self, Found};

/// How wide a new window opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Third,
    Half,
    TwoThirds,
    Full,
    /// The window says.
    Window,
}

impl Column {
    pub const ALL: [Self; 5] = [
        Self::Third,
        Self::Half,
        Self::TwoThirds,
        Self::Full,
        Self::Window,
    ];

    pub(crate) const fn proportion(self) -> Option<&'static str> {
        match self {
            Self::Third => Some("0.33333"),
            Self::Half => Some("0.5"),
            Self::TwoThirds => Some("0.66667"),
            Self::Full => Some("1.0"),
            Self::Window => None,
        }
    }

    pub(crate) fn of(proportion: f64) -> Option<Self> {
        Self::ALL.into_iter().find(|c| {
            c.proportion()
                .and_then(|p| p.parse::<f64>().ok())
                .is_some_and(|p| (p - proportion).abs() < 0.01)
        })
    }
}

/// Whether the focused column is kept in the middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Center {
    Never,
    Always,
    OnOverflow,
}

impl Center {
    pub const ALL: [Self; 3] = [Self::Never, Self::Always, Self::OnOverflow];

    const fn word(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Always => "always",
            Self::OnOverflow => "on-overflow",
        }
    }
}

/// Each setting a file may or may not make.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Values {
    pub gaps: Option<u16>,
    pub ring: Option<bool>,
    pub ring_width: Option<u16>,
    pub border: Option<bool>,
    pub border_width: Option<u16>,
    pub radius: Option<u16>,
    pub column: Option<Column>,
    pub center: Option<Center>,
}

macro_rules! overlay {
    ($top:expr, $below:expr, $($field:ident),*) => {
        Values { $($field: $top.$field.or($below.$field)),* }
    };
}

impl Values {
    fn over(self, below: Self) -> Self {
        overlay!(
            self,
            below,
            gaps,
            ring,
            ring_width,
            border,
            border_width,
            radius,
            column,
            center
        )
    }
}

/// The layout settings: the user's own files, and Triton's on top.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    theirs: Values,
    pub ours: Values,
}

fn number(node: &KdlNode) -> Option<f64> {
    let value = node.get(0)?;
    value
        .as_float()
        .or_else(|| value.as_integer().map(|n| n as f64))
}

fn pixels(node: &KdlNode) -> Option<u16> {
    number(node).map(|n| n.round().clamp(0.0, 1000.0) as u16)
}

fn children(node: &KdlNode) -> impl Iterator<Item = &KdlNode> {
    node.children().into_iter().flat_map(|c| c.nodes())
}

/// A ring or border block: whether it is on, and how wide.
fn line(node: &KdlNode, implied: Option<bool>, on: &mut Option<bool>, width: &mut Option<u16>) {
    if implied.is_some() {
        *on = implied;
    }
    for child in children(node) {
        match child.name().value() {
            "off" => *on = Some(false),
            "on" => *on = Some(true),
            "width" => *width = pixels(child),
            _ => {}
        }
    }
}

/// `main`: the node is in `config.kdl` itself, where a bare `border {}` turns
/// the border on; in an included file it does nothing (niri's
/// `Configuration:-Include.md`, "Border special case").
fn read_layout(node: &KdlNode, values: &mut Values, main: bool) {
    for child in children(node) {
        match child.name().value() {
            "gaps" => values.gaps = pixels(child),
            "focus-ring" => line(child, None, &mut values.ring, &mut values.ring_width),
            "border" => line(
                child,
                main.then_some(true),
                &mut values.border,
                &mut values.border_width,
            ),
            "default-column-width" => {
                values.column = match children(child).next() {
                    Some(width) if width.name().value() == "proportion" => {
                        number(width).and_then(Column::of)
                    }
                    Some(_) => None,
                    None => Some(Column::Window),
                };
            }
            "center-focused-column" => {
                let word = child.get(0).and_then(|v| v.as_string());
                values.center = Center::ALL.into_iter().find(|c| Some(c.word()) == word);
            }
            _ => {}
        }
    }
}

/// The corner radius a rule for every window gives.
fn read_rule_radius(node: &KdlNode) -> Option<u16> {
    if children(node).any(|c| c.name().value() == "match") {
        return None;
    }
    children(node)
        .find(|c| c.name().value() == "geometry-corner-radius")
        .and_then(pixels)
}

fn read_node(node: &KdlNode, values: &mut Values, main: bool) {
    match node.name().value() {
        "layout" => read_layout(node, values, main),
        "window-rule" => values.radius = read_rule_radius(node).or(values.radius),
        _ => {}
    }
}

impl Layout {
    /// Read the config in `dir`.
    pub fn read(dir: &Path) -> Self {
        let ours_path = dir.join("triton").join("settings.kdl");
        let mut layout = Self::default();
        let mut past = false;
        files::walk(dir, &ours_path, &mut |found| match found {
            Found::Ours => past = true,
            Found::Node(file, node) if !past => {
                read_node(node, &mut layout.theirs, file == "config.kdl");
            }
            Found::Node(..) => {}
        });
        if let Ok(text) = std::fs::read_to_string(&ours_path) {
            layout.parse(&text);
        }
        layout
    }

    pub(crate) fn parse(&mut self, text: &str) {
        let Ok(doc) = KdlDocument::parse_v1(text) else {
            return;
        };
        self.ours = Values::default();
        for node in doc.nodes() {
            read_node(node, &mut self.ours, false);
        }
    }

    /// What niri does now, its own defaults included.
    pub fn effective(&self) -> Values {
        self.ours.over(self.theirs).over(Values {
            gaps: Some(16),
            ring: Some(true),
            ring_width: Some(4),
            border: Some(false),
            border_width: Some(4),
            radius: Some(0),
            column: Some(Column::Window),
            center: Some(Center::Never),
        })
    }

    pub fn render(&self, header: &str) -> String {
        let v = self.ours;
        let mut inner = String::new();
        if let Some(gaps) = v.gaps {
            inner += &format!("    gaps {gaps}\n");
        }
        for (name, on, width) in [
            ("focus-ring", v.ring, v.ring_width),
            ("border", v.border, v.border_width),
        ] {
            if on.is_none() && width.is_none() {
                continue;
            }
            inner += &format!("    {name} {{\n");
            // A border block without a word would turn it on.
            let on = on.or((name == "border").then(|| self.effective().border == Some(true)));
            if let Some(on) = on {
                inner += if on { "        on\n" } else { "        off\n" };
            }
            if let Some(width) = width {
                inner += &format!("        width {width}\n");
            }
            inner += "    }\n";
        }
        if let Some(column) = v.column {
            inner += &match column.proportion() {
                Some(p) => format!("    default-column-width {{ proportion {p}; }}\n"),
                None => "    default-column-width {}\n".to_owned(),
            };
        }
        if let Some(center) = v.center {
            inner += &format!("    center-focused-column \"{}\"\n", center.word());
        }
        let mut out = header.to_owned();
        if !inner.is_empty() {
            out += &format!("layout {{\n{inner}}}\n");
        }
        if let Some(radius) = v.radius {
            out += &format!(
                "window-rule {{\n    geometry-corner-radius {radius}\n    \
                 clip-to-geometry {}\n}}\n",
                radius > 0
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_border_block_turns_it_on_only_in_config_kdl() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("config.kdl");
        std::fs::write(&config, "include \"look.kdl\"\n").expect("write");
        std::fs::write(
            dir.path().join("look.kdl"),
            "layout {\n    border {\n        width 2\n    }\n}\n",
        )
        .expect("write");
        assert_eq!(Layout::read(dir.path()).effective().border, Some(false));
        std::fs::write(
            &config,
            "layout {\n    border {\n        width 2\n    }\n}\n",
        )
        .expect("write");
        assert_eq!(Layout::read(dir.path()).effective().border, Some(true));
    }

    #[test]
    fn ours_goes_over_theirs_and_comes_back_from_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("config.kdl"),
            "layout {\n    gaps 8\n    border {\n        width 2\n    }\n}\n\
             window-rule {\n    geometry-corner-radius 12\n}\n",
        )
        .expect("write");
        let mut layout = Layout::read(dir.path());
        let was = layout.effective();
        assert_eq!(
            (was.gaps, was.border, was.border_width, was.radius),
            (Some(8), Some(true), Some(2), Some(12))
        );

        layout.ours = Values {
            border_width: Some(6),
            column: Some(Column::TwoThirds),
            center: Some(Center::OnOverflow),
            radius: Some(0),
            ..Values::default()
        };
        let text = layout.render("");
        let mut back = Layout::default();
        back.parse(&text);
        assert_eq!(back.ours.column, Some(Column::TwoThirds));
        assert_eq!(back.ours.center, Some(Center::OnOverflow));
        assert_eq!(back.ours.radius, Some(0));
        // The width alone leaves the border as it was: on.
        assert_eq!(back.ours.border, Some(true));
    }
}
