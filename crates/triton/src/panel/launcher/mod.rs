//! The launcher: a Thick Glass modal that searches apps and open windows,
//! runs commands (`>`) and does sums (`=`).

mod results;
mod view;

use triton_engine::{Key, NodeKey};
use triton_kit::{TextInputAction, TextInputState};
use triton_services::Command;
use triton_services::apps::App;

use self::results::{Entry, ShellCommand, Target};
use super::Effect;
use crate::keys::KeyPress;
use crate::niri_ipc::NiriAction;
use crate::pictures::PictureKey;
use crate::state::ShellState;

pub(crate) use view::card;

/// Which kinds of result are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Scope {
    #[default]
    All,
    Apps,
    Windows,
    Commands,
}

impl Scope {
    pub const ALL: [Self; 4] = [Self::All, Self::Apps, Self::Windows, Self::Commands];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Apps => "Apps",
            Self::Windows => "Windows",
            Self::Commands => "Commands",
        }
    }

    fn next(self, back: bool) -> Self {
        let at = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        let step = if back { Self::ALL.len() - 1 } else { 1 };
        Self::ALL[(at + step) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub query: TextInputState,
    pub scope: Scope,
    /// Index into the results.
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LauncherMsg {
    Key(KeyPress),
    Activate(usize),
    Scope(Scope),
    Clear,
}

/// Focus and hit-test key of the search field.
pub fn search_key() -> NodeKey {
    NodeKey::named("launcher-search")
}

fn run_command(command: ShellCommand) -> Effect {
    match command {
        ShellCommand::Session(action) => Effect::Service(Command::Session(action)),
        ShellCommand::ToggleTheme => Effect::ToggleTheme,
        ShellCommand::Bar(mode) => Effect::SetBarMode(mode),
    }
}

impl State {
    fn entries(&self, state: &ShellState) -> Vec<Entry> {
        results::results(&self.query.value, self.scope, state)
    }

    fn reset_selection(&mut self) {
        self.selected = 0;
    }

    pub(crate) fn update(&mut self, message: LauncherMsg, state: &ShellState) -> Vec<Effect> {
        match message {
            LauncherMsg::Key(press) => self.key(&press, state),
            LauncherMsg::Activate(index) => self.activate(index, state),
            LauncherMsg::Scope(scope) => {
                self.scope = scope;
                self.reset_selection();
                Vec::new()
            }
            LauncherMsg::Clear => {
                self.query = TextInputState::new("");
                self.reset_selection();
                Vec::new()
            }
        }
    }

    fn step(&mut self, down: bool, state: &ShellState) {
        let count = self.entries(state).len();
        if count > 0 {
            let step = if down { 1 } else { count - 1 };
            self.selected = (self.selected.min(count - 1) + step) % count;
        }
    }

    fn key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Effect> {
        let letter = |c| press.ctrl && press.key == Key::Char(c);
        match press.key {
            Key::Escape => return vec![Effect::Close],
            Key::Enter => return self.activate(self.selected, state),
            Key::Tab => {
                self.scope = self.scope.next(press.shift);
                self.reset_selection();
            }
            Key::Down => self.step(true, state),
            Key::Up => self.step(false, state),
            _ if letter('n') || letter('j') => self.step(true, state),
            _ if letter('p') || letter('k') => self.step(false, state),
            _ => {
                let before = self.query.value.clone();
                if self.query.apply_key(&press.to_event()) == Some(TextInputAction::Changed)
                    && before != self.query.value
                {
                    self.reset_selection();
                }
            }
        }
        Vec::new()
    }

    fn activate(&mut self, index: usize, state: &ShellState) -> Vec<Effect> {
        let Some(entry) = self.entries(state).into_iter().nth(index) else {
            return Vec::new();
        };
        let niri = |action| vec![Effect::Niri(action), Effect::Close];
        match entry.target {
            Target::Window(id) => niri(NiriAction::FocusWindow(id)),
            Target::App(id) => {
                let command = state
                    .apps
                    .iter()
                    .find(|app| app.id == id)
                    .and_then(|app: &App| app.command(state.terminal.as_deref()));
                let Some(command) = command else {
                    tracing::warn!(id, "no terminal to run this application in");
                    return Vec::new();
                };
                vec![
                    Effect::Niri(NiriAction::Spawn(command)),
                    Effect::Launched(id),
                    Effect::Close,
                ]
            }
            Target::Command(command) => vec![run_command(command), Effect::Close],
            Target::Run(line) => niri(NiriAction::Spawn(vec![
                "sh".to_owned(),
                "-c".to_owned(),
                line,
            ])),
            // Carry the answer into the field to keep calculating.
            Target::Math(value) => {
                self.query = TextInputState::new(format!("={value}"));
                self.reset_selection();
                Vec::new()
            }
        }
    }

    /// Icons of the entries that can be on screen.
    pub(crate) fn pictures(&self, state: &ShellState) -> Vec<PictureKey> {
        view::visible(self, &self.entries(state))
            .filter_map(|(_, entry)| match &entry.icon {
                results::EntryIcon::App(Some(name)) => Some(PictureKey::Icon(name.clone())),
                _ => None,
            })
            .collect()
    }
}
