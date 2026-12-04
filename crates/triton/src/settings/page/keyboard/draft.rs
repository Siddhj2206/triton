//! The Keyboard page: what is open or being searched for.

use crate::keyboard::{Change, Choice};
use crate::keys::KeyPress;
use crate::settings::OpenList;
use triton_engine::Key;
use triton_kit::TextInputState;

/// What of the page can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    AddLayout,
    Choice(Choice),
}

#[derive(Debug, Clone, PartialEq)]
pub enum KeyboardMsg {
    Change(Change),
    /// Open a list of choices, or close it if it is open.
    Open(Part),
    /// Typed into the search for a layout.
    Search(KeyPress),
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub search: TextInputState,
}

impl Draft {
    /// Take a choice; the change to make, if it makes one. `open` is the
    /// window's one open list.
    pub fn update(&mut self, msg: KeyboardMsg, open: &mut Option<OpenList>) -> Option<Change> {
        match msg {
            KeyboardMsg::Change(change) => {
                // A slider keeps nothing open; a pick closes its list.
                if matches!(change, Change::Add(_) | Change::Option(..)) {
                    *open = None;
                }
                return Some(change);
            }
            KeyboardMsg::Open(part) => {
                OpenList::toggle(open, OpenList::Keyboard(part));
                self.search = TextInputState::new("");
            }
            KeyboardMsg::Search(press) => {
                if press.key == Key::Escape {
                    *open = None;
                } else {
                    let _ = self.search.apply_key(&press.to_event());
                }
            }
        }
        None
    }
}
