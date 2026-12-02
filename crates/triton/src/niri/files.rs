//! Reading the user's niri config as niri does: `config.kdl`, what it
//! includes, in order. Shared by the pages that need to know what is already
//! set before they change it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use kdl::{KdlDocument, KdlNode, KdlValue};
use tracing::warn;

/// What the walk comes across.
pub enum Found<'a> {
    /// A top level node of the file of this name.
    Node(&'a str, &'a KdlNode),
    /// The include of the file the caller keeps for itself.
    Ours,
}

/// Visit `config.kdl` in `dir` and its includes, leaving `ours` unread but
/// saying where it falls. Returns the files that could not be parsed.
pub fn walk(dir: &Path, ours: &Path, visit: &mut dyn FnMut(Found<'_>)) -> Vec<String> {
    let mut walk = Walk {
        ours,
        seen: HashSet::new(),
        unread: Vec::new(),
        visit,
    };
    walk.file(&dir.join("config.kdl"));
    walk.unread
}

struct Walk<'a> {
    ours: &'a Path,
    seen: HashSet<PathBuf>,
    unread: Vec<String>,
    visit: &'a mut dyn FnMut(Found<'_>),
}

impl Walk<'_> {
    fn file(&mut self, path: &Path) {
        if path == self.ours {
            (self.visit)(Found::Ours);
            return;
        }
        // A file that includes itself would never end.
        if !self.seen.insert(path.to_path_buf()) {
            return;
        }
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        match KdlDocument::parse_v1(&text) {
            Ok(doc) => {
                for node in doc.nodes() {
                    if node.name().value() != "include" {
                        (self.visit)(Found::Node(&name, node));
                        continue;
                    }
                    let target = node.entries().iter().find(|e| e.name().is_none());
                    if let Some(target) = target.and_then(|e| e.value().as_string()) {
                        self.file(&resolve(path, target));
                    }
                }
            }
            Err(err) => {
                warn!(path = %path.display(), error = %err, "cannot read the niri config file");
                self.unread.push(name);
            }
        }
        self.seen.remove(path);
    }
}

fn resolve(from: &Path, target: &str) -> PathBuf {
    if let Some(rest) = target.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    from.parent()
        .map_or_else(|| PathBuf::from(target), |dir| dir.join(target))
}

pub fn quoted(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!("\"{escaped}\"")
}

/// A value as KDL 1, niri's dialect, writes it.
pub fn literal(value: &KdlValue) -> String {
    match value {
        KdlValue::String(text) => quoted(text),
        KdlValue::Integer(number) => number.to_string(),
        KdlValue::Float(number) => format!("{number:?}"),
        KdlValue::Bool(flag) => flag.to_string(),
        KdlValue::Null => "null".to_owned(),
    }
}

/// A node's name and entries, in KDL 1.
fn head(node: &KdlNode) -> String {
    let mut out = node.name().value().to_owned();
    for entry in node.entries() {
        out.push(' ');
        if let Some(name) = entry.name() {
            out.push_str(name.value());
            out.push('=');
        }
        out.push_str(&literal(entry.value()));
    }
    out
}

/// A node in KDL 1, on lines of its own, its children four spaces deeper
/// than it is at `depth`.
pub fn node_block(node: &KdlNode, depth: usize) -> String {
    let indent = "    ".repeat(depth);
    let mut out = format!("{indent}{}", head(node));
    match node.children() {
        Some(children) => {
            out.push_str(" {\n");
            for child in children.nodes() {
                out.push_str(&node_block(child, depth + 1));
            }
            out.push_str(&indent);
            out.push_str("}\n");
        }
        None => out.push('\n'),
    }
    out
}

/// A node on one line, in KDL 1.
pub fn node_text(node: &KdlNode) -> String {
    let mut out = head(node);
    match node.children() {
        Some(children) => {
            out.push_str(" { ");
            for child in children.nodes() {
                out.push_str(&node_text(child));
                out.push(' ');
            }
            out.push('}');
        }
        None => out.push(';'),
    }
    out
}
