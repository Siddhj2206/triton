//! Dedicated window rules module backed by `triton/window-rules.kdl`.

use std::fmt::Write as _;
use std::path::Path;

use kdl::{KdlDocument, KdlNode};

use super::files::{self, Found, quoted};
use super::layout::Column;
use super::owned::GENERATED_HEADER;

/// Which windows of an application a rule is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Tiled,
    Floating,
}

/// How a rule's windows open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Opens {
    #[default]
    AsUsual,
    Floating,
    Maximized,
    Fullscreen,
}

impl Opens {
    const fn node(self) -> Option<&'static str> {
        match self {
            Self::AsUsual => None,
            Self::Floating => Some("open-floating"),
            Self::Maximized => Some("open-maximized"),
            Self::Fullscreen => Some("open-fullscreen"),
        }
    }
}

/// Default column width for a window rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleWidth {
    Proportion(Column),
    Fixed(u16),
}

/// One window rule: which windows, and what is different about them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowRule {
    /// Empty for every application.
    pub app_id: String,
    /// Whether `app_id` is already a regex rather than an exact match.
    pub app_id_regex: bool,
    /// Empty for any title.
    pub title: String,
    /// Whether `title` is already a regex rather than an exact match.
    pub title_regex: bool,
    pub scope: Scope,
    pub opens: Opens,
    pub open_focused: Option<bool>,
    pub column_width: Option<RuleWidth>,
    pub window_height: Option<u16>,
    pub radius: Option<u16>,
    /// Percent (`0..=100`).
    pub opacity: Option<u8>,
    /// Blur what is behind.
    pub blur: bool,
    pub draw_border_with_background: Option<bool>,
    /// Left out of screen sharing and recordings.
    pub hidden: bool,
}

/// A window rule defined in an external niri config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalRule {
    pub file: String,
    pub rule: WindowRule,
}

/// Triton's window rules from `triton/window-rules.kdl`, plus any external
/// rules from other niri config files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowRulesConfig {
    pub rules: Vec<WindowRule>,
    pub external: Vec<ExternalRule>,
}

/// Triton's default window rules: global blur + floating rules for Settings,
/// System Monitor, and the Live ISO Installer.
pub fn default_window_rules() -> Vec<WindowRule> {
    vec![
        WindowRule {
            draw_border_with_background: Some(false),
            blur: true,
            ..WindowRule::default()
        },
        WindowRule {
            app_id: crate::settings::APP_ID.to_owned(),
            opens: Opens::Floating,
            column_width: Some(RuleWidth::Fixed(crate::settings::SIZE.0 as u16)),
            window_height: Some(crate::settings::SIZE.1 as u16),
            ..WindowRule::default()
        },
        WindowRule {
            app_id: crate::system_monitor::APP_ID.to_owned(),
            opens: Opens::Floating,
            column_width: Some(RuleWidth::Fixed(
                crate::metric::system_monitor::WIDTH as u16,
            )),
            window_height: Some(crate::metric::system_monitor::HEIGHT as u16),
            ..WindowRule::default()
        },
        WindowRule {
            app_id: crate::session::installer::APP_ID.to_owned(),
            opens: Opens::Floating,
            column_width: Some(RuleWidth::Fixed(
                crate::session::installer::WINDOW_SIZE.0 as u16,
            )),
            window_height: Some(crate::session::installer::WINDOW_SIZE.1 as u16),
            ..WindowRule::default()
        },
    ]
}

fn number(node: &KdlNode) -> Option<f64> {
    let value = node.get(0)?;
    value
        .as_float()
        .or_else(|| value.as_integer().map(|n| n as f64))
}

fn pixels(node: &KdlNode) -> Option<u16> {
    number(node).map(|n| n.round().clamp(0.0, 10000.0) as u16)
}

fn children(node: &KdlNode) -> impl Iterator<Item = &KdlNode> {
    node.children().into_iter().flat_map(|c| c.nodes())
}

/// Escape an exact literal into an anchored regex pattern.
pub(crate) fn pattern(text: &str) -> String {
    let mut out = String::from("^");
    for c in text.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('$');
    out
}

/// Decode an anchored exact-match pattern, or return `(raw, true)` if it's a general regex.
fn decode_pattern(raw: &str) -> (String, bool) {
    if raw == ".*" {
        return (String::new(), false);
    }
    if let Some(inner) = raw.strip_prefix('^').and_then(|s| s.strip_suffix('$')) {
        let mut out = String::new();
        let mut chars = inner.chars();
        let mut is_plain = true;
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                } else {
                    is_plain = false;
                    break;
                }
            } else if ".+*?()|[]{}^$".contains(c) {
                is_plain = false;
                break;
            } else {
                out.push(c);
            }
        }
        if is_plain {
            return (out, false);
        }
    }
    (raw.to_owned(), true)
}

/// Parse one `window-rule` KDL node into a [`WindowRule`].
pub(crate) fn parse_rule_node(node: &KdlNode) -> Option<WindowRule> {
    if node.name().value() != "window-rule" {
        return None;
    }
    let matched = children(node).find(|c| c.name().value() == "match");
    let child = |name| children(node).find(|c| c.name().value() == name);
    let bool_prop = |name| child(name).and_then(|c| c.get(0).and_then(|v| v.as_bool()));
    let set = |name| child(name).is_some_and(|c| c.get(0).and_then(|v| v.as_bool()) != Some(false));

    let (app_id, app_id_regex) = matched
        .and_then(|m| m.get("app-id"))
        .and_then(|v| v.as_string())
        .map_or((String::new(), false), decode_pattern);
    let (title, title_regex) = matched
        .and_then(|m| m.get("title"))
        .and_then(|v| v.as_string())
        .map_or((String::new(), false), decode_pattern);
    let scope = match matched
        .and_then(|m| m.get("is-floating"))
        .and_then(|v| v.as_bool())
    {
        Some(true) => Scope::Floating,
        Some(false) => Scope::Tiled,
        None => Scope::All,
    };

    let column_width = child("default-column-width").and_then(|c| {
        if let Some(w) = children(c).find(|w| w.name().value() == "proportion") {
            number(w).and_then(Column::of).map(RuleWidth::Proportion)
        } else if let Some(w) = children(c).find(|w| w.name().value() == "fixed") {
            pixels(w).map(RuleWidth::Fixed)
        } else {
            None
        }
    });

    let window_height = child("default-window-height").and_then(|c| {
        children(c)
            .find(|w| w.name().value() == "fixed")
            .and_then(pixels)
    });

    let blur = child("background-effect").is_some_and(|c| {
        children(c)
            .find(|b| b.name().value() == "blur")
            .is_some_and(|b| b.get(0).and_then(|v| v.as_bool()) != Some(false))
    });

    Some(WindowRule {
        app_id,
        app_id_regex,
        title,
        title_regex,
        scope,
        opens: [Opens::Floating, Opens::Maximized, Opens::Fullscreen]
            .into_iter()
            .find(|o| o.node().is_some_and(set))
            .unwrap_or_default(),
        open_focused: bool_prop("open-focused"),
        column_width,
        window_height,
        radius: child("geometry-corner-radius").and_then(pixels),
        opacity: child("opacity")
            .and_then(number)
            .map(|o| (o * 100.0).round().clamp(0.0, 100.0) as u8),
        blur,
        draw_border_with_background: bool_prop("draw-border-with-background"),
        hidden: child("block-out-from").is_some(),
    })
}

impl WindowRule {
    /// Render this rule as a `window-rule { ... }` KDL block.
    pub fn render(&self) -> String {
        let mut out = String::from("window-rule {\n");

        let has_match =
            !self.app_id.is_empty() || !self.title.is_empty() || self.scope != Scope::All;
        if has_match {
            out.push_str("    match");
            if !self.app_id.is_empty() {
                let val = if self.app_id_regex {
                    self.app_id.clone()
                } else {
                    pattern(&self.app_id)
                };
                let _ = write!(out, " app-id={}", quoted(&val));
            }
            if !self.title.is_empty() {
                let val = if self.title_regex {
                    self.title.clone()
                } else {
                    pattern(&self.title)
                };
                let _ = write!(out, " title={}", quoted(&val));
            }
            match self.scope {
                Scope::All => {}
                Scope::Tiled => out.push_str(" is-floating=false"),
                Scope::Floating => out.push_str(" is-floating=true"),
            }
            out.push('\n');
        }

        if let Some(draw) = self.draw_border_with_background {
            let _ = writeln!(out, "    draw-border-with-background {draw}");
        }
        if let Some(node) = self.opens.node() {
            let _ = writeln!(out, "    {node} true");
        }
        if let Some(focused) = self.open_focused {
            let _ = writeln!(out, "    open-focused {focused}");
        }
        match self.column_width {
            Some(RuleWidth::Proportion(col)) => {
                if let Some(p) = col.proportion() {
                    let _ = writeln!(out, "    default-column-width {{ proportion {p}; }}");
                } else {
                    out.push_str("    default-column-width {}\n");
                }
            }
            Some(RuleWidth::Fixed(px)) => {
                let _ = writeln!(out, "    default-column-width {{ fixed {px}; }}");
            }
            None => {}
        }
        if let Some(px) = self.window_height {
            let _ = writeln!(out, "    default-window-height {{ fixed {px}; }}");
        }
        if let Some(radius) = self.radius {
            let _ = writeln!(
                out,
                "    geometry-corner-radius {radius}\n    clip-to-geometry {}",
                radius > 0
            );
            if radius == 0 {
                out.push_str("    tiled-state true\n");
            }
        }
        if let Some(percent) = self.opacity {
            let _ = writeln!(out, "    opacity {:.2}", f32::from(percent) / 100.0);
        }
        if self.blur {
            out.push_str("    background-effect {\n        blur true\n    }\n");
        }
        if self.hidden {
            out.push_str("    block-out-from \"screen-capture\"\n");
        }
        out.push_str("}\n");
        out
    }
}

/// Render `triton/window-rules.kdl` from a slice of [`WindowRule`]s.
pub fn render_rules(rules: &[WindowRule]) -> String {
    let mut out = String::from(GENERATED_HEADER);
    for rule in rules {
        out.push_str(&rule.render());
    }
    out
}

impl WindowRulesConfig {
    /// Read `triton/window-rules.kdl` and any external `window-rule` blocks in `dir`.
    pub fn read(dir: &Path) -> Self {
        let ours_path = dir.join("triton").join("window-rules.kdl");
        let mut external = Vec::new();
        files::walk(dir, &ours_path, &mut |found| {
            if let Found::Node(file, node) = found
                && node.name().value() == "window-rule"
                && let Some(rule) = parse_rule_node(node)
            {
                external.push(ExternalRule {
                    file: file.to_owned(),
                    rule,
                });
            }
        });
        let rules = std::fs::read_to_string(&ours_path)
            .ok()
            .and_then(|text| KdlDocument::parse_v1(&text).ok())
            .map(|doc| doc.nodes().iter().filter_map(parse_rule_node).collect())
            .unwrap_or_default();
        Self { rules, external }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_rules_round_trip() {
        let defaults = default_window_rules();
        assert_eq!(defaults.len(), 4);
        let rendered = render_rules(&defaults);
        let doc = KdlDocument::parse_v1(&rendered).expect("parses");
        let parsed: Vec<WindowRule> = doc.nodes().iter().filter_map(parse_rule_node).collect();
        assert_eq!(parsed, defaults);
    }

    #[test]
    fn regex_and_title_round_trip() {
        let rule = WindowRule {
            app_id: "firefox".to_owned(),
            app_id_regex: false,
            title: "Picture-in-Picture.*".to_owned(),
            title_regex: true,
            scope: Scope::Floating,
            opens: Opens::Floating,
            open_focused: Some(false),
            column_width: Some(RuleWidth::Proportion(Column::Half)),
            window_height: Some(400),
            radius: Some(12),
            opacity: Some(90),
            blur: true,
            draw_border_with_background: Some(false),
            hidden: true,
        };
        let rendered = rule.render();
        let doc = KdlDocument::parse_v1(&rendered).expect("parses");
        let parsed = parse_rule_node(&doc.nodes()[0]).expect("parsed");
        assert_eq!(parsed, rule);
    }
}
