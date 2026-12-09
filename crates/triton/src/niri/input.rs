//! niri's `input` section: what is set now, and what Triton sets, kept in
//! `triton/settings.kdl`.
//!
//! niri takes a later file's `keyboard` settings one by one, but its `xkb`,
//! `touchpad` and `mouse` sections whole. So a section Triton writes carries
//! everything that was already set in it.

use std::path::Path;

use kdl::{KdlDocument, KdlNode};

use crate::niri::files::{self, Found, node_text, quoted};

/// The settings inside one section, each kept as the line that sets it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section(Vec<(String, String)>);

impl Section {
    fn read(node: &KdlNode) -> Self {
        let mut section = Self::default();
        for child in node.children().into_iter().flat_map(|c| c.nodes()) {
            section.put(child.name().value(), node_text(child));
        }
        section
    }

    fn put(&mut self, name: &str, line: String) {
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = line,
            None => self.0.push((name.to_owned(), line)),
        }
    }

    fn node(&self, name: &str) -> Option<KdlNode> {
        let (_, line) = self.0.iter().find(|(n, _)| n == name)?;
        let doc = KdlDocument::parse_v1(line).ok()?;
        doc.nodes().first().cloned()
    }

    /// The setting's first argument.
    pub fn value(&self, name: &str) -> Option<String> {
        let node = self.node(name)?;
        let entry = node.entries().iter().find(|e| e.name().is_none())?;
        Some(match entry.value().as_string() {
            Some(text) => text.to_owned(),
            None => files::literal(entry.value()),
        })
    }

    /// Whether a switch such as `tap` is on.
    pub fn flag(&self, name: &str) -> bool {
        self.node(name).is_some() && self.value(name).as_deref() != Some("false")
    }

    /// Set `name` to `literal`, written as KDL; `None` leaves it to niri.
    pub fn set(&mut self, name: &str, literal: Option<String>) {
        match literal {
            Some(literal) => self.put(name, format!("{name} {literal};")),
            None => self.0.retain(|(n, _)| n != name),
        }
    }

    pub fn set_text(&mut self, name: &str, text: &str) {
        self.set(name, Some(quoted(text)));
    }

    /// Turn a switch of a section taken whole on or off.
    pub fn set_flag(&mut self, name: &str, on: bool) {
        if on {
            self.put(name, format!("{name};"));
        } else {
            self.0.retain(|(n, _)| n != name);
        }
    }

    fn subsection(&self, name: &str) -> Self {
        self.node(name)
            .map_or_else(Self::default, |node| Self::read(&node))
    }

    fn put_subsection(&mut self, name: &str, section: &Self) {
        let inner: String = section.0.iter().map(|(_, l)| format!("{l} ")).collect();
        self.put(name, format!("{name} {{ {inner}}}"));
    }

    fn lines(&self, indent: &str) -> String {
        self.0
            .iter()
            .map(|(_, line)| format!("{indent}{line}\n"))
            .collect()
    }
}

/// Which section a change is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Keyboard,
    Touchpad,
    Mouse,
}

impl Part {
    const ALL: [Self; 3] = [Self::Keyboard, Self::Touchpad, Self::Mouse];

    const fn name(self) -> &'static str {
        match self {
            Self::Keyboard => "keyboard",
            Self::Touchpad => "touchpad",
            Self::Mouse => "mouse",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Sections([Option<Section>; 3]);

impl Sections {
    /// Take in an `input` node, as niri merges one.
    fn merge(&mut self, input: &KdlNode) {
        for node in input.children().into_iter().flat_map(|c| c.nodes()) {
            let Some(part) = Part::ALL
                .into_iter()
                .find(|p| p.name() == node.name().value())
            else {
                continue;
            };
            let read = Section::read(node);
            match (&mut self.0[part as usize], part) {
                (Some(held), Part::Keyboard) => {
                    for (name, line) in read.0 {
                        held.put(&name, line);
                    }
                }
                (slot, _) => *slot = Some(read),
            }
        }
    }

    fn over(&self, below: &Self) -> Self {
        let mut out = below.clone();
        for part in Part::ALL {
            let Some(section) = &self.0[part as usize] else {
                continue;
            };
            match (&mut out.0[part as usize], part) {
                (Some(held), Part::Keyboard) => {
                    for (name, line) in &section.0 {
                        held.put(name, line.clone());
                    }
                }
                (slot, _) => *slot = Some(section.clone()),
            }
        }
        out
    }
}

/// What the power key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerKey {
    /// niri's own way.
    #[default]
    Suspend,
    /// Open the power menu.
    Menu,
    Nothing,
}

const NO_POWER_KEY: &str = "disable-power-key-handling";
const POWER_MENU: &str =
    "binds {\n    XF86PowerOff { spawn \"triton\" \"msg\" \"panel\" \"power-menu\"; }\n}\n";

/// The input settings: the user's own files, and Triton's on top.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Input {
    theirs: Sections,
    ours: Sections,
    pub power_key: PowerKey,
    /// niri's `focus-follows-mouse`, as Triton sets it.
    hover_focus: bool,
    /// Set in the user's own files, which Triton cannot take back: their
    /// line, options and all.
    theirs_hover: Option<String>,
}

const HOVER_FOCUS: &str = "focus-follows-mouse";

fn hover_node(input: &KdlNode) -> Option<&KdlNode> {
    input.children()?.get(HOVER_FOCUS)
}

impl Input {
    /// Read the config in `dir`. Settings after Triton's include are theirs
    /// to keep, and not shown.
    pub fn read(dir: &Path) -> Self {
        let ours_path = dir.join("triton").join("settings.kdl");
        let mut input = Self::default();
        let mut past = false;
        files::walk(dir, &ours_path, &mut |found| match found {
            Found::Ours => past = true,
            Found::Node(_, node) if !past && node.name().value() == "input" => {
                input.theirs.merge(node);
                if let Some(hover) = hover_node(node) {
                    input.theirs_hover = Some(node_text(hover));
                }
            }
            Found::Node(..) => {}
        });
        if let Ok(text) = std::fs::read_to_string(&ours_path) {
            input.ours = Self::parse(&text);
            input.power_key = power_key(&text);
            input.hover_focus = KdlDocument::parse_v1(&text)
                .ok()
                .and_then(|doc| doc.get("input").map(|n| hover_node(n).is_some()))
                .unwrap_or(false);
        }
        input
    }

    /// Parse a standalone `triton/input.kdl` or `triton/settings.kdl` text.
    pub(crate) fn from_file_text(text: &str) -> Self {
        Self {
            ours: Self::parse(text),
            power_key: power_key(text),
            hover_focus: KdlDocument::parse_v1(text)
                .ok()
                .and_then(|doc| doc.get("input").map(|n| hover_node(n).is_some()))
                .unwrap_or(false),
            ..Self::default()
        }
    }

    fn parse(text: &str) -> Sections {
        let mut sections = Sections::default();
        if let Ok(doc) = KdlDocument::parse_v1(text) {
            for node in doc.nodes() {
                if node.name().value() == "input" {
                    sections.merge(node);
                }
            }
        }
        sections
    }

    /// A section as niri has it.
    pub fn section(&self, part: Part) -> Section {
        let merged = self.ours.over(&self.theirs);
        merged.0[part as usize].clone().unwrap_or_default()
    }

    /// The keyboard's `xkb` settings.
    pub fn xkb(&self) -> Section {
        self.section(Part::Keyboard).subsection("xkb")
    }

    /// Change a section Triton takes whole: touchpad or mouse.
    pub fn edit(&mut self, part: Part, edit: impl FnOnce(&mut Section)) {
        let mut section = self.section(part);
        edit(&mut section);
        self.ours.0[part as usize] = Some(section);
    }

    /// Change one keyboard setting, leaving the rest to the user's files.
    pub fn edit_keyboard(&mut self, name: &str, literal: String) {
        let ours = self.ours.0[Part::Keyboard as usize].get_or_insert_default();
        ours.put(name, format!("{name} {literal};"));
    }

    /// Change the `xkb` settings, carrying over those already there.
    pub fn edit_xkb(&mut self, edit: impl FnOnce(&mut Section)) {
        let mut xkb = self.xkb();
        edit(&mut xkb);
        let ours = self.ours.0[Part::Keyboard as usize].get_or_insert_default();
        ours.put_subsection("xkb", &xkb);
    }

    /// Windows take focus when the pointer goes over them.
    pub const fn hover_focus(&self) -> bool {
        self.hover_focus || self.theirs_hover.is_some()
    }

    /// Whether the user's own files turned it on, so it cannot be turned off
    /// here.
    pub const fn hover_focus_theirs(&self) -> bool {
        self.theirs_hover.is_some()
    }

    pub fn set_hover_focus(&mut self, on: bool) {
        self.hover_focus = on;
    }

    /// `triton/input.kdl`, under `header`.
    pub fn render(&self, header: &str) -> String {
        let mut out = String::from(header);
        let own_key = self.power_key != PowerKey::Suspend;
        if self.ours.0.iter().all(Option::is_none) && !own_key && !self.hover_focus {
            return out;
        }
        out.push_str("input {\n");
        if own_key {
            out.push_str(&format!("    {NO_POWER_KEY}\n"));
        }
        if self.hover_focus {
            // niri takes the later node whole: theirs again, so that its
            // options stay.
            let line = self.theirs_hover.as_deref().unwrap_or(HOVER_FOCUS);
            out.push_str(&format!("    {line}\n"));
        }
        for part in Part::ALL {
            if let Some(section) = &self.ours.0[part as usize] {
                out.push_str(&format!("    {} {{\n", part.name()));
                out.push_str(&section.lines("        "));
                out.push_str("    }\n");
            }
        }
        out.push_str("}\n");
        if self.power_key == PowerKey::Menu {
            out.push_str(POWER_MENU);
        }
        out
    }
}

/// What `triton/input.kdl` says about the power key.
fn power_key(text: &str) -> PowerKey {
    let Ok(doc) = KdlDocument::parse_v1(text) else {
        return PowerKey::Suspend;
    };
    let off = doc
        .get("input")
        .and_then(KdlNode::children)
        .is_some_and(|c| c.get(NO_POWER_KEY).is_some());
    match (off, doc.get("binds").is_some()) {
        (false, _) => PowerKey::Suspend,
        (true, true) => PowerKey::Menu,
        (true, false) => PowerKey::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(theirs: &str) -> (tempfile::TempDir, Input) {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(
            dir.path().join("config.kdl"),
            format!("{theirs}\ninclude optional=true \"triton/settings.kdl\"\n"),
        )
        .expect("write");
        let input = Input::read(dir.path());
        (dir, input)
    }

    #[test]
    fn the_power_key_choice_reads_back() {
        for choice in [PowerKey::Menu, PowerKey::Nothing, PowerKey::Suspend] {
            let input = Input {
                power_key: choice,
                ..Input::default()
            };
            assert_eq!(power_key(&input.render("")), choice);
        }
    }

    #[test]
    fn a_touchpad_change_keeps_what_was_set_beside_it() {
        let (_dir, mut input) = read(
            "input {\n    touchpad {\n        tap\n        accel-speed 0.0\n        \
             scroll-factor vertical=0.5\n    }\n}",
        );
        assert!(input.section(Part::Touchpad).flag("tap"));
        input.edit(Part::Touchpad, |s| s.set_flag("natural-scroll", true));
        input.edit(Part::Touchpad, |s| s.set_flag("tap", false));
        let file = input.render("");
        assert!(file.contains("scroll-factor vertical=0.5;"), "{file}");
        assert!(file.contains("accel-speed 0.0;"), "{file}");
        assert!(file.contains("natural-scroll;"), "{file}");
        assert!(!file.contains("tap;"), "{file}");
        assert!(!file.contains("mouse"), "{file}");
    }

    #[test]
    fn keyboard_settings_are_taken_one_by_one_but_xkb_whole() {
        let (dir, mut input) = read(
            "input {\n    keyboard {\n        numlock\n        xkb {\n            layout \"us\"\n            \
             options \"compose:ralt\"\n        }\n    }\n}",
        );
        input.edit_keyboard("repeat-delay", "300".to_owned());
        input.edit_xkb(|xkb| xkb.set_text("layout", "us,de"));
        assert!(input.section(Part::Keyboard).flag("numlock"));
        assert_eq!(
            input.xkb().value("options").as_deref(),
            Some("compose:ralt")
        );
        let file = input.render("");
        assert!(!file.contains("numlock"), "left to their file: {file}");
        std::fs::create_dir(dir.path().join("triton")).expect("dir");
        std::fs::write(dir.path().join("triton/settings.kdl"), &file).expect("write");
        assert_eq!(Input::read(dir.path()), input);
    }

    #[test]
    fn hover_focus_is_written_and_read_back_and_theirs_stays_on() {
        let (dir, mut input) = read("");
        assert!(!input.hover_focus());
        input.set_hover_focus(true);
        let text = input.render("");
        assert!(text.contains("focus-follows-mouse"));
        std::fs::create_dir_all(dir.path().join("triton")).expect("dir");
        std::fs::write(dir.path().join("triton/settings.kdl"), text).expect("write");
        assert!(Input::read(dir.path()).hover_focus());
        let (_dir, mut theirs) =
            read("input {\n    focus-follows-mouse max-scroll-amount=\"10%\"\n}");
        assert!(theirs.hover_focus() && theirs.hover_focus_theirs());
        theirs.set_hover_focus(true);
        assert!(
            theirs
                .render("")
                .contains("    focus-follows-mouse max-scroll-amount=\"10%\";\n"),
            "their options are kept"
        );
    }
}
