//! Clipboard history: a searchable list with a preview of the selection.

mod entry;
mod view;

use triton_engine::{Key, NodeKey};
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{ClipEntry, Command};

pub(crate) use entry::{Kind, kind};
pub(crate) use view::card;

use super::Effect;
use crate::keys::KeyPress;
use crate::pictures::PictureKey;
use crate::state::ShellState;

/// Which entries are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipFilter {
    #[default]
    All,
    Text,
    Images,
    Links,
    Pinned,
}

impl ClipFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Text,
        Self::Images,
        Self::Links,
        Self::Pinned,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Text => "Text",
            Self::Images => "Images",
            Self::Links => "Links",
            Self::Pinned => "Pinned",
        }
    }

    fn admits(self, entry: &ClipEntry) -> bool {
        match self {
            Self::All => true,
            Self::Text => matches!(kind(entry), Kind::Text | Kind::Color),
            Self::Images => kind(entry) == Kind::Image,
            Self::Links => kind(entry) == Kind::Link,
            Self::Pinned => entry.pinned,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub query: TextInputState,
    pub filter: ClipFilter,
    /// Index into the matches; `None` until moved, which means the newest
    /// copy that is not pinned.
    pub selected: Option<usize>,
    /// Asking before the history is cleared.
    pub confirming: bool,
    /// `Alt` is held: the selected secret is shown.
    pub unmasked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipMsg {
    Key(KeyPress),
    /// Select the match at this place; a second time pastes it.
    Select(usize),
    /// Put it back on the clipboard, and paste it if asked.
    Use {
        id: u64,
        paste: bool,
    },
    Pin(u64, bool),
    Delete(u64),
    Filter(ClipFilter),
    AskClear,
    Clear,
    Cancel,
    /// Show the selected secret, or hide it again.
    Unmask(bool),
}

/// Focus and hit-test key of the search field.
pub fn search_key() -> NodeKey {
    NodeKey::named("clipboard-search")
}

/// What the query and filter leave: pinned entries first, then the newest.
pub(crate) fn matches<'a>(view: &State, state: &'a ShellState) -> Vec<&'a ClipEntry> {
    let needle = view.query.value.trim().to_lowercase();
    let mut found: Vec<&ClipEntry> = state
        .system
        .clipboard
        .iter()
        .flatten()
        .filter(|e| view.filter.admits(e) && entry::mentions(e, &needle))
        .collect();
    found.sort_by_key(|e| !e.pinned);
    found
}

/// The selected place among `found`.
pub(crate) fn selection(view: &State, found: &[&ClipEntry]) -> usize {
    let newest = found.iter().position(|e| !e.pinned).unwrap_or(0);
    view.selected
        .unwrap_or(newest)
        .min(found.len().saturating_sub(1))
}

fn service(command: Command) -> Effect {
    Effect::Service(command)
}

fn use_entry(id: u64, paste: bool) -> Vec<Effect> {
    let mut effects = vec![service(Command::CopyClip(id)), Effect::Close];
    if paste {
        effects.push(Effect::Paste);
    }
    effects
}

impl State {
    pub(crate) fn update(&mut self, message: ClipMsg, state: &ShellState) -> Vec<Effect> {
        match message {
            ClipMsg::Key(press) => return self.key(&press, state),
            ClipMsg::Select(at) => {
                let found = matches(self, state);
                if at == selection(self, &found)
                    && let Some(entry) = found.get(at)
                {
                    return use_entry(entry.id, true);
                }
                self.selected = Some(at);
            }
            ClipMsg::Use { id, paste } => return use_entry(id, paste),
            ClipMsg::Pin(id, pinned) => return vec![service(Command::PinClip(id, pinned))],
            ClipMsg::Delete(id) => return vec![service(Command::DeleteClip(id))],
            ClipMsg::Filter(filter) => {
                self.filter = filter;
                self.selected = None;
            }
            ClipMsg::AskClear => self.confirming = true,
            ClipMsg::Clear => {
                self.confirming = false;
                self.selected = None;
                return vec![
                    service(Command::ClearClipboard),
                    Effect::Focus(search_key()),
                ];
            }
            ClipMsg::Unmask(unmasked) => self.unmasked = unmasked,
            ClipMsg::Cancel => {
                self.confirming = false;
                return vec![Effect::Focus(search_key())];
            }
        }
        Vec::new()
    }

    fn step(&mut self, down: bool, at: usize, count: usize) {
        if count > 0 {
            let step = if down { 1 } else { count - 1 };
            self.selected = Some((at + step) % count);
        }
    }

    /// `Esc`: the question, then the query.
    pub(crate) fn back(&mut self) -> Option<Vec<Effect>> {
        if std::mem::take(&mut self.confirming) {
            return Some(vec![Effect::Focus(search_key())]);
        }
        if self.query.value.is_empty() {
            return None;
        }
        self.query = TextInputState::default();
        self.selected = None;
        Some(Vec::new())
    }

    fn key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Effect> {
        if self.confirming {
            return match press.key {
                Key::Enter => self.update(ClipMsg::Clear, state),
                _ => Vec::new(),
            };
        }
        let found = matches(self, state);
        let count = found.len();
        let at = selection(self, &found);
        let current = found.get(at).map(|e| (e.id, e.pinned));
        let ctrl = |c| press.ctrl && press.key == Key::Char(c);
        let at_end = self.query.cursor == self.query.value.len();
        match press.key {
            Key::Down => self.step(true, at, count),
            Key::Up => self.step(false, at, count),
            Key::Enter => {
                return current.map_or_else(Vec::new, |(id, _)| use_entry(id, !press.shift));
            }
            Key::Delete if press.ctrl && press.shift => self.confirming = true,
            // Delete edits the query while there is something ahead of the cursor.
            Key::Delete if at_end => {
                return current
                    .map(|(id, _)| service(Command::DeleteClip(id)))
                    .into_iter()
                    .collect();
            }
            Key::Char(digit @ '1'..='9')
                if press.ctrl
                    && let Some(&filter) = ClipFilter::ALL.get(digit as usize - '1' as usize) =>
            {
                self.filter = filter;
                self.selected = None;
            }
            _ if ctrl('p') => {
                return current
                    .map(|(id, pinned)| service(Command::PinClip(id, !pinned)))
                    .into_iter()
                    .collect();
            }
            _ if ctrl('n') || ctrl('j') => self.step(true, at, count),
            _ if ctrl('k') => self.step(false, at, count),
            _ => {
                if self.query.apply_key(&press.to_event()) == Some(TextInputAction::Changed) {
                    self.selected = None;
                }
            }
        }
        Vec::new()
    }

    /// What to scroll to after the keyboard has moved.
    pub(crate) fn reveal(&self, state: &ShellState) -> NodeKey {
        view::item_key(selection(self, &matches(self, state)))
    }

    /// The selected entry's image, for the preview.
    pub(crate) fn pictures(&self, state: &ShellState) -> Option<PictureKey> {
        let found = matches(self, state);
        let entry = found.get(selection(self, &found))?;
        (kind(entry) == Kind::Image).then_some(PictureKey::Clip(entry.id))
    }
}
