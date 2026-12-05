//! Keyboard shortcuts: what niri will do for each key, read from its config,
//! and Triton's own changes to that, kept in `triton/shortcuts.kdl` and
//! written out into `triton/binds.kdl`.
//!
//! niri reads the config in order and a later bind replaces an earlier one on
//! the same keys. It has no way to unbind, so a shortcut from the user's own
//! files is turned off by binding its keys to nothing.

use std::path::Path;

use kdl::{KdlDocument, KdlNode, KdlValue};
use tracing::warn;
use triton_engine::Chord;

use crate::niri::files::{self, Found, literal, node_text, quoted};

/// How `binds.kdl` used to mark a line as the user's choice, before the
/// changes had a file of their own.
const LEGACY_YOURS: &str = " // yours";
/// How it used to mark a shipped shortcut the user took away.
const LEGACY_REMOVED: &str = "// removed ";
/// The top of `shortcuts.kdl`.
const CHANGES_HEADER: &str =
    "// Your keyboard shortcut changes, kept by Triton: the shortcuts you set
// (yours) and the shipped ones you took away (removed). niri does not read
// this file; triton/binds.kdl is written from it.
";
/// What a turned off shortcut does.
const NOTHING: &str = "spawn \"true\";";

/// One line of a `binds` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    /// The keys, as written: `Super+Shift+V`.
    pub key: String,
    /// `hotkey-overlay-title`; `Some(None)` hides it from niri's overlay.
    pub title: Option<Option<String>>,
    /// The other properties, as written.
    pub options: String,
    /// What is inside the braces.
    pub action: String,
}

impl Bind {
    pub fn new(key: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: None,
            options: String::new(),
            action: action.into(),
        }
    }

    /// Run a shell command.
    pub fn command(key: impl Into<String>, name: &str, command: &str) -> Self {
        Self {
            title: (!name.is_empty()).then(|| Some(name.to_owned())),
            ..Self::new(key, format!("spawn-sh {};", quoted(command)))
        }
    }

    fn off(key: impl Into<String>) -> Self {
        Self {
            title: Some(None),
            ..Self::new(key, NOTHING)
        }
    }

    fn is_off(&self) -> bool {
        self.title == Some(None) && self.action == NOTHING
    }

    fn at(&self, key: &str) -> bool {
        key_id(&self.key) == key_id(key)
    }

    /// As it is written inside `binds { }`.
    pub fn line(&self) -> String {
        let mut out = self.key.clone();
        if !self.options.is_empty() {
            out.push(' ');
            out.push_str(&self.options);
        }
        match &self.title {
            Some(Some(title)) => {
                out.push_str(" hotkey-overlay-title=");
                out.push_str(&quoted(title));
            }
            Some(None) => out.push_str(" hotkey-overlay-title=null"),
            None => {}
        }
        out.push_str(" { ");
        out.push_str(&self.action);
        out.push_str(" }");
        out
    }

    /// What it is called: its overlay title, or what it does in words.
    pub fn name(&self) -> String {
        if let Some(Some(title)) = &self.title {
            let plain = strip_markup(title);
            return plain
                .strip_prefix("Triton: ")
                .map_or(plain.clone(), str::to_owned);
        }
        let words = self.words();
        match words.split_first() {
            Some((verb, args)) if verb == "spawn-sh" => args.join(" "),
            Some((verb, args)) if verb == "spawn" => match args {
                [triton, msg, rest @ ..] if triton == "triton" && msg == "msg" => {
                    capitalised(&rest.join(" "))
                }
                _ => format!("Run {}", args.join(" ")),
            },
            Some((verb, args)) => {
                let mut name = capitalised(&verb.replace('-', " "));
                for arg in args {
                    name.push(' ');
                    name.push_str(arg);
                }
                name
            }
            None => self.action.clone(),
        }
    }

    /// The first action's name and arguments.
    fn words(&self) -> Vec<String> {
        let Ok(doc) = KdlDocument::parse_v1(&self.action) else {
            return Vec::new();
        };
        let Some(node) = doc.nodes().first() else {
            return Vec::new();
        };
        std::iter::once(node.name().value().to_owned())
            .chain(
                node.entries()
                    .iter()
                    .filter(|e| e.name().is_none())
                    .map(|e| match e.value() {
                        KdlValue::String(text) => text.clone(),
                        value => literal(value),
                    }),
            )
            .collect()
    }

    pub fn category(&self) -> Category {
        let words = self.words();
        let verb = words.first().map_or("", String::as_str);
        let has = |part: &str| verb.contains(part);
        if self.key.contains("XF86") {
            Category::Hardware
        } else if verb.starts_with("spawn") {
            let shell = words
                .get(1)
                .is_some_and(|w| ["triton", "dms"].contains(&w.as_str()));
            if shell {
                Category::Shell
            } else {
                Category::Commands
            }
        } else if has("screenshot") {
            Category::Screenshots
        } else if has("workspace") {
            Category::Workspaces
        } else if has("monitor") {
            Category::Monitors
        } else if ["window", "column", "floating", "fullscreen", "maximize"]
            .into_iter()
            .any(has)
        {
            Category::Windows
        } else {
            Category::System
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Shell,
    Commands,
    Windows,
    Workspaces,
    Monitors,
    Screenshots,
    Hardware,
    System,
}

impl Category {
    pub const ALL: [Self; 8] = [
        Self::Shell,
        Self::Commands,
        Self::Windows,
        Self::Workspaces,
        Self::Monitors,
        Self::Screenshots,
        Self::Hardware,
        Self::System,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Shell => "Shell",
            Self::Commands => "Apps and commands",
            Self::Windows => "Windows",
            Self::Workspaces => "Workspaces",
            Self::Monitors => "Monitors",
            Self::Screenshots => "Screenshots",
            Self::Hardware => "Media and hardware keys",
            Self::System => "System",
        }
    }
}

fn capitalised(words: &str) -> String {
    let mut out = words.to_owned();
    if let Some(first) = out.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    out
}

/// Keys written differently that niri takes for the same. `Mod` is Super in a
/// real session.
pub fn key_id(key: &str) -> String {
    let mut parts: Vec<String> = key
        .split('+')
        .map(|part| part.trim().to_ascii_lowercase())
        .collect();
    let trigger = parts.pop().unwrap_or_default();
    for part in &mut parts {
        let name = match part.as_str() {
            "mod" | "win" => "super",
            "control" => "ctrl",
            "mod5" => "iso_level3_shift",
            "mod3" => "iso_level5_shift",
            _ => continue,
        };
        *part = name.to_owned();
    }
    parts.sort_unstable();
    parts.push(trigger);
    parts.join("+")
}

/// The keys as keycaps show them.
pub fn key_labels(key: &str) -> Vec<String> {
    key.split('+')
        .map(|part| {
            let part = part.trim();
            match part {
                "Mod" => "Super".to_owned(),
                "grave" | "Grave" => "`".to_owned(),
                "comma" | "Comma" => ",".to_owned(),
                "period" | "Period" => ".".to_owned(),
                "slash" | "Slash" => "/".to_owned(),
                "minus" | "Minus" => "-".to_owned(),
                "equal" | "Equal" => "=".to_owned(),
                "bracketleft" | "BracketLeft" => "[".to_owned(),
                "bracketright" | "BracketRight" => "]".to_owned(),
                other if other.len() == 1 => other.to_uppercase(),
                other => hardware_label(other).map_or_else(
                    || other.strip_prefix("XF86").unwrap_or(other).to_owned(),
                    str::to_owned,
                ),
            }
        })
        .collect()
}

/// What the media and hardware keys say on them, more or less.
fn hardware_label(key: &str) -> Option<&'static str> {
    Some(match key {
        "XF86AudioRaiseVolume" => "Volume up",
        "XF86AudioLowerVolume" => "Volume down",
        "XF86AudioMute" => "Mute",
        "XF86AudioMicMute" => "Mic mute",
        "XF86AudioPlay" => "Play",
        "XF86AudioPause" => "Pause",
        "XF86AudioNext" => "Next",
        "XF86AudioPrev" => "Previous",
        "XF86AudioStop" => "Stop",
        "XF86MonBrightnessUp" => "Brightness up",
        "XF86MonBrightnessDown" => "Brightness down",
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "Page_Up" => "PgUp",
        "Page_Down" => "PgDn",
        "WheelScrollUp" => "Scroll up",
        "WheelScrollDown" => "Scroll down",
        "WheelScrollLeft" => "Scroll left",
        "WheelScrollRight" => "Scroll right",
        _ => return None,
    })
}

/// A recorded key press as niri writes it; `None` for one that would take a
/// plain key away from typing.
pub fn chord_key(chord: &Chord) -> Option<String> {
    let held = chord.modifiers;
    let name = chord.key.as_str();
    let alone = name.starts_with("XF86")
        || matches!(name, "Print" | "Pause")
        || name
            .strip_prefix('F')
            .is_some_and(|n| n.parse::<u8>().is_ok());
    if !(held.logo || held.ctrl || held.alt || alone) {
        return None;
    }
    let mut parts: Vec<String> = [
        (held.logo, "Super"),
        (held.ctrl, "Ctrl"),
        (held.alt, "Alt"),
        (held.shift, "Shift"),
    ]
    .into_iter()
    .filter(|&(down, _)| down)
    .map(|(_, name)| name.to_owned())
    .collect();
    parts.push(if name.len() == 1 {
        name.to_uppercase()
    } else {
        name.to_owned()
    });
    Some(parts.join("+"))
}

// ── Reading KDL ──────────────────────────────────────────────────────────────

fn bind_from(node: &KdlNode) -> Bind {
    let mut title = None;
    let mut options = Vec::new();
    for entry in node.entries() {
        let Some(name) = entry.name() else {
            continue;
        };
        if name.value() == "hotkey-overlay-title" {
            title = Some(entry.value().as_string().map(str::to_owned));
        } else {
            options.push(format!("{}={}", name.value(), literal(entry.value())));
        }
    }
    let action: Vec<String> = node
        .children()
        .map(|c| c.nodes().iter().map(node_text).collect())
        .unwrap_or_default();
    Bind {
        key: node.name().value().to_owned(),
        title,
        options: options.join(" "),
        action: action.join(" "),
    }
}

fn section_binds(node: &KdlNode) -> impl Iterator<Item = Bind> {
    node.children()
        .into_iter()
        .flat_map(|c| c.nodes())
        .map(bind_from)
}

fn strip_markup(title: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in title.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Whether niri could read `action` as what goes inside a bind's braces.
pub fn is_one_action(action: &str) -> bool {
    KdlDocument::parse_v1(action).is_ok_and(|doc| doc.nodes().len() == 1)
}

// ── Triton's changes ─────────────────────────────────────────────────────────

/// What the user changed: binds of their own, and shipped keys taken away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub yours: Vec<Bind>,
    pub removed: Vec<String>,
}

impl Changes {
    /// Read `shortcuts.kdl`.
    pub fn parse(file: &str) -> Result<Self, kdl::KdlError> {
        let doc = KdlDocument::parse_v1(file)?;
        let mut changes = Self::default();
        for node in doc.nodes() {
            match node.name().value() {
                "yours" => changes.yours.extend(section_binds(node)),
                "removed" => changes.removed.extend(
                    node.entries()
                        .iter()
                        .filter(|e| e.name().is_none())
                        .filter_map(|e| e.value().as_string().map(str::to_owned)),
                ),
                other => warn!(node = other, "unknown section in shortcuts.kdl"),
            }
        }
        Ok(changes)
    }

    /// Read the changes the way `binds.kdl` used to hold them, as marked
    /// lines among the shipped ones.
    pub fn parse_legacy(file: &str) -> Self {
        let mut changes = Self::default();
        for line in file.lines().map(str::trim) {
            if let Some(key) = line.strip_prefix(LEGACY_REMOVED) {
                changes.removed.push(key.to_owned());
            } else if let Some(bind) = line.strip_suffix(LEGACY_YOURS) {
                match KdlDocument::parse_v1(bind) {
                    Ok(doc) => changes.yours.extend(doc.nodes().iter().map(bind_from)),
                    Err(err) => warn!(line = bind, error = %err, "unreadable shortcut"),
                }
            }
        }
        changes
    }

    pub fn is_empty(&self) -> bool {
        self.yours.is_empty() && self.removed.is_empty()
    }

    /// `shortcuts.kdl` holding these changes.
    pub fn render(&self) -> String {
        let mut out = String::from(CHANGES_HEADER);
        out.push_str("yours {\n");
        for bind in &self.yours {
            out.push_str(&format!("    {}\n", bind.line()));
        }
        out.push_str("}\n");
        if !self.removed.is_empty() {
            out.push_str("removed");
            for key in &self.removed {
                out.push(' ');
                out.push_str(&quoted(key));
            }
            out.push('\n');
        }
        out
    }

    /// The shipped binds with these changes, as the lines inside `binds { }`.
    pub fn lines(&self, shipped: &[Bind], config: &Config) -> String {
        let line = |bind: &Bind| {
            let mut bind = bind.clone();
            if let Some(key) = config.spelling(&bind.key) {
                key.clone_into(&mut bind.key);
            }
            bind.line()
        };
        let mut out = String::new();
        for bind in shipped {
            if self.kept(bind) {
                out.push_str(&format!("    {}\n", line(bind)));
            }
        }
        for bind in &self.yours {
            out.push_str(&format!("    {}\n", line(bind)));
        }
        out
    }

    fn kept(&self, shipped: &Bind) -> bool {
        !self.removed.iter().any(|key| shipped.at(key))
            && !self.yours.iter().any(|bind| bind.at(&shipped.key))
    }

    fn binds<'a>(&'a self, shipped: &'a [Bind]) -> impl Iterator<Item = &'a Bind> {
        shipped
            .iter()
            .filter(|bind| self.kept(bind))
            .chain(&self.yours)
    }

    fn forget(&mut self, key: &str) {
        self.yours.retain(|bind| !bind.at(key));
        self.removed
            .retain(|removed| key_id(removed) != key_id(key));
    }

    /// Bind `bind`'s keys to what it does. `was` is the shortcut being moved
    /// or edited.
    pub fn set(&mut self, bind: Bind, was: Option<&Entry>, shipped: &[Bind]) {
        if let Some(was) = was
            && !was.bind.at(&bind.key)
        {
            self.remove(was, shipped);
        }
        self.forget(&bind.key);
        if !shipped.contains(&bind) {
            self.yours.push(bind);
        }
    }

    /// Take a shortcut away, so that its keys do nothing.
    pub fn remove(&mut self, entry: &Entry, shipped: &[Bind]) {
        let key = &entry.bind.key;
        self.forget(key);
        if shipped.iter().any(|bind| bind.at(key)) {
            self.removed.push(key.clone());
        }
        if entry.beneath {
            self.yours.push(Bind::off(key.clone()));
        }
    }

    /// Put these keys back to what they did before any change. A shipped
    /// shortcut that was moved to them goes home too.
    pub fn reset(&mut self, key: &str, shipped: &[Bind]) {
        let moved: Vec<String> = self
            .yours
            .iter()
            .filter(|bind| bind.at(key))
            .flat_map(|bind| shipped.iter().filter(|s| s.action == bind.action))
            .map(|s| s.key.clone())
            .collect();
        self.forget(key);
        for home in moved {
            self.removed.retain(|r| key_id(r) != key_id(&home));
        }
    }
}

// ── The whole picture ────────────────────────────────────────────────────────

/// Where a shortcut comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Shipped,
    Yours,
    /// A file of the user's, which Triton can override but not edit.
    File(String),
}

/// A shortcut as niri will act on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub bind: Bind,
    pub from: Origin,
    /// The user's files bind these keys too, underneath.
    pub beneath: bool,
    /// Their own files bind it after Triton's, so nothing here can change it.
    pub fixed: bool,
}

/// The binds of the user's own files: those niri reads before Triton's and
/// those it reads after.
#[derive(Debug, Clone, Default)]
pub struct Config {
    before: Vec<(Bind, String)>,
    after: Vec<(Bind, String)>,
    /// Files that could not be read.
    pub unread: Vec<String>,
}

impl Config {
    /// Read `config.kdl` in `dir` and what it includes, as niri would.
    pub fn read(dir: &Path) -> Self {
        let mut config = Self::default();
        let ours = dir.join("triton").join("binds.kdl");
        let mut past = false;
        let unread = files::walk(dir, &ours, &mut |found| match found {
            Found::Ours => past = true,
            Found::Node(file, node) if node.name().value() == "binds" => {
                let into = if past {
                    &mut config.after
                } else {
                    &mut config.before
                };
                for bind in section_binds(node) {
                    // Only the same spelling replaces: to niri `Mod+X` and
                    // `Super+X` are two binds, and the first one wins.
                    into.retain(|(b, _)| !b.key.eq_ignore_ascii_case(&bind.key));
                    into.push((bind, file.to_owned()));
                }
            }
            Found::Node(..) => {}
        });
        config.unread = unread;
        config
    }

    /// The window and workspace binds `triton init` gives a new config, as
    /// if the user's files held only those: for snapshots.
    pub fn base() -> Self {
        let before = KdlDocument::parse_v1(crate::niri::owned::BASE)
            .map(|doc| {
                doc.nodes()
                    .iter()
                    .filter(|node| node.name().value() == "binds")
                    .flat_map(section_binds)
                    .map(|bind| (bind, "base.kdl".to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            before,
            ..Self::default()
        }
    }

    /// How the user's files spell these keys, if they bind them under
    /// Triton's: only that spelling makes niri replace their bind.
    pub fn spelling(&self, key: &str) -> Option<&str> {
        self.before
            .iter()
            .find(|(bind, _)| bind.at(key))
            .map(|(bind, _)| bind.key.as_str())
    }

    /// Every shortcut in force, and those turned off.
    pub fn listing(&self, shipped: &[Bind], changes: &Changes) -> (Vec<Entry>, Vec<Bind>) {
        let mut entries: Vec<Entry> = Vec::new();
        let beneath = |bind: &Bind| self.before.iter().any(|(b, _)| b.at(&bind.key));
        let mut put = |bind: &Bind, from: Origin, fixed: bool| {
            entries.retain(|e| !e.bind.at(&bind.key));
            entries.push(Entry {
                bind: bind.clone(),
                from,
                beneath: beneath(bind),
                fixed,
            });
        };
        for (bind, file) in &self.before {
            put(bind, Origin::File(file.clone()), false);
        }
        for bind in changes.binds(shipped) {
            let from = if changes.yours.contains(bind) {
                Origin::Yours
            } else {
                Origin::Shipped
            };
            put(bind, from, false);
        }
        for (bind, file) in &self.after {
            put(bind, Origin::File(file.clone()), true);
        }

        let mut off: Vec<Bind> = shipped
            .iter()
            .filter(|s| changes.removed.iter().any(|key| s.at(key)))
            .cloned()
            .collect();
        for bind in changes.yours.iter().filter(|b| b.is_off()) {
            if !off.iter().any(|o| o.at(&bind.key)) {
                let under = self.before.iter().find(|(b, _)| b.at(&bind.key));
                off.push(under.map_or_else(|| bind.clone(), |(b, _)| b.clone()));
            }
        }
        entries.retain(|e| !e.bind.is_off());
        (entries, off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped() -> Vec<Bind> {
        vec![
            Bind::new("Super+X", "spawn \"triton\" \"msg\" \"panel\";"),
            Bind::new("Super+Shift+V", "toggle-window-floating;"),
        ]
    }

    fn config(binds: &str) -> (tempfile::TempDir, Config) {
        let dir = tempfile::tempdir().expect("temp dir");
        let write = |name: &str, text: &str| {
            std::fs::write(dir.path().join(name), text).expect("write");
        };
        write(
            "config.kdl",
            "include \"mine.kdl\"\ninclude optional=true \"triton/index.kdl\"\n\
             include optional=true \"absent.kdl\"\n",
        );
        std::fs::create_dir(dir.path().join("triton")).expect("dir");
        write("triton/index.kdl", "include optional=true \"binds.kdl\"\n");
        write("mine.kdl", &format!("binds {{\n{binds}\n}}\n"));
        let config = Config::read(dir.path());
        (dir, config)
    }

    fn find<'a>(entries: &'a [Entry], key: &str) -> Option<&'a Entry> {
        entries.iter().find(|e| e.bind.at(key))
    }

    #[test]
    fn binds_survive_being_written_and_read() {
        let (_dir, config) = config(
            "Mod+T hotkey-overlay-title=\"A \\\"term\\\"\" repeat=false { spawn \"foot\" \"-e\"; }\n\
             Mod+1 { focus-workspace 1; }",
        );
        let (entries, _) = config.listing(&[], &Changes::default());
        let term = &find(&entries, "Super+t").expect("term").bind;
        assert_eq!(term.name(), "A \"term\"");
        assert_eq!(
            term.line(),
            "Mod+T repeat=false hotkey-overlay-title=\"A \\\"term\\\"\" { spawn \"foot\" \"-e\"; }"
        );
        let one = &find(&entries, "Mod+1").expect("one").bind;
        assert_eq!(one.name(), "Focus workspace 1");
        assert_eq!(one.category(), Category::Workspaces);

        let mut changes = Changes::default();
        changes.set(term.clone(), None, &shipped());
        changes.removed.push("Super+X".to_owned());
        let again = Changes::parse(&changes.render()).expect("parses");
        assert_eq!(again, changes);
    }

    #[test]
    fn changes_written_the_old_way_are_read() {
        let old = "binds {\n    Super+A { spawn \"x\"; }\n    \
                   Mod+T hotkey-overlay-title=\"Term\" { spawn \"foot\"; } // yours\n    \
                   // removed Super+X\n}\n";
        let changes = Changes::parse_legacy(old);
        assert_eq!(changes.removed, ["Super+X"]);
        assert_eq!(changes.yours.len(), 1);
        assert_eq!(changes.yours[0].key, "Mod+T");
        assert_eq!(changes.yours[0].title, Some(Some("Term".to_owned())));
    }

    #[test]
    fn a_shortcut_written_over_several_lines_is_kept() {
        let file = "yours {\n    Mod+T {\n        spawn \"foot\";\n    }\n}\nremoved \"Super+X\" \"Super+A\"\n";
        let changes = Changes::parse(file).expect("parses");
        assert_eq!(changes.yours.len(), 1);
        assert_eq!(changes.yours[0].action, "spawn \"foot\";");
        assert_eq!(changes.removed, ["Super+X", "Super+A"]);
        assert!(
            Changes::parse("yours {").is_err(),
            "a broken file is not read as empty"
        );
    }

    #[test]
    fn moving_a_shortcut_of_the_users_files_turns_its_old_keys_off() {
        let (_dir, config) = config("Mod+T { spawn \"foot\"; }");
        let (entries, _) = config.listing(&shipped(), &Changes::default());
        let term = find(&entries, "Super+T").expect("term").clone();
        let mut changes = Changes::default();
        let moved = Bind {
            key: "Super+Return".to_owned(),
            ..term.bind.clone()
        };
        changes.set(moved, Some(&term), &shipped());
        let (entries, off) = config.listing(&shipped(), &changes);
        assert!(find(&entries, "Super+T").is_none());
        assert_eq!(
            find(&entries, "Super+Return").map(|e| &e.from),
            Some(&Origin::Yours)
        );
        assert_eq!(off.len(), 1);
        assert_eq!(off[0].action, "spawn \"foot\";");
        changes.reset("Super+T", &shipped());
        let (entries, _) = config.listing(&shipped(), &changes);
        assert!(find(&entries, "Super+T").is_some());
    }

    #[test]
    fn a_shipped_shortcut_moves_and_goes_home() {
        let config = Config::default();
        let (entries, _) = config.listing(&shipped(), &Changes::default());
        let power = find(&entries, "Super+X").expect("power").clone();
        let mut changes = Changes::default();
        let moved = Bind {
            key: "Super+P".to_owned(),
            ..power.bind.clone()
        };
        changes.set(moved, Some(&power), &shipped());
        assert!(
            !changes
                .lines(&shipped(), &Config::default())
                .contains("    Super+X {")
        );
        changes.reset("Super+P", &shipped());
        assert_eq!(changes, Changes::default());
    }

    #[test]
    fn chords_need_a_modifier_unless_the_key_types_nothing() {
        let chord = |key: &str, logo, shift| Chord {
            key: key.to_owned(),
            modifiers: triton_engine::Modifiers {
                logo,
                shift,
                ..Default::default()
            },
        };
        assert_eq!(chord_key(&chord("t", false, true)), None);
        assert_eq!(
            chord_key(&chord("t", true, true)).as_deref(),
            Some("Super+Shift+T")
        );
        assert_eq!(chord_key(&chord("F5", false, false)).as_deref(), Some("F5"));
        assert_eq!(key_id("Mod+Shift+t"), key_id("Shift+Super+T"));
    }
}
