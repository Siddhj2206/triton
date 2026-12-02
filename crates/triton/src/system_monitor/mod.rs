//! The System Monitor window, an app of its own as Settings is: what runs and
//! how to stop it, how busy the machine has been, how its drives are wearing,
//! and what it is. Laid out as the Resources app is: the programs, then a
//! page per device, each in the sidebar with its own small graph (GNOME
//! System Monitor's process actions, dux-shell's `ProcessList`).

mod pages;
mod processes;

use triton_design::metric::settings as sm;
use triton_design::metric::system_monitor as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, InputEvent, Key, NodeKey, Rgba, SurfaceSpec, ViewContext, WindowSpec, col, row,
    text,
};
use triton_kit::{TextInputAction, TextInputState};
use triton_services::{Command, Process, Signal};

use crate::keys::KeyPress;
use crate::monitor;
use crate::shell::ShellMessage;
use crate::state::ShellState;

pub const APP_ID: &str = "org.triton.SystemMonitor";

pub(crate) fn surface_spec() -> SurfaceSpec {
    SurfaceSpec::window(
        WindowSpec {
            title: "System Monitor".to_owned(),
            app_id: APP_ID.to_owned(),
            min_size: Some((m::MIN_WIDTH as u32, m::MIN_HEIGHT as u32)),
        },
        (m::WIDTH as u32, m::HEIGHT as u32),
    )
}

/// The window's pages: the programs, then a page for each device as the
/// sidebar lists them (Resources' layout), then what the machine is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Processes,
    Processor,
    Memory,
    Graphics,
    /// A drive, by kernel name; empty for the first.
    Drive(String),
    /// A network interface, by name; empty for the first.
    Network(String),
    System,
}

impl Page {
    /// A page by the name `triton msg monitor` takes: a page, or a drive or
    /// interface by its name when `state` knows it.
    pub fn from_name(name: &str, state: Option<&ShellState>) -> Option<Self> {
        let page = match name.to_lowercase().as_str() {
            "processes" => Self::Processes,
            "processor" | "cpu" => Self::Processor,
            "memory" => Self::Memory,
            "graphics" | "gpu" => Self::Graphics,
            "drive" | "disk" | "disks" => Self::Drive(String::new()),
            "network" => Self::Network(String::new()),
            "system" => Self::System,
            _ => {
                let stats = state?.system.stats.as_deref()?;
                if stats.disks.iter().any(|d| d.name == name) {
                    Self::Drive(name.to_owned())
                } else if stats.networks.iter().any(|n| n.name == name) {
                    Self::Network(name.to_owned())
                } else {
                    return None;
                }
            }
        };
        Some(page)
    }

    /// The same page, with a first drive or interface named.
    fn resolved(&self, state: &ShellState) -> Self {
        let stats = state.system.stats.as_deref();
        match self {
            Self::Drive(name) if name.is_empty() => stats
                .and_then(|s| s.disks.first())
                .map_or_else(|| self.clone(), |d| Self::Drive(d.name.clone())),
            Self::Network(name) if name.is_empty() => stats
                .and_then(|s| s.networks.first())
                .map_or_else(|| self.clone(), |n| Self::Network(n.name.clone())),
            _ => self.clone(),
        }
    }
}

/// Every page the machine has, in the sidebar's order.
pub(crate) fn pages(state: &ShellState) -> Vec<Page> {
    let mut out = vec![Page::Processes];
    if let Some(stats) = state.system.stats.as_deref() {
        out.extend([Page::Processor, Page::Memory]);
        if monitor::Device::Gpu.present(stats) {
            out.push(Page::Graphics);
        }
        out.extend(stats.disks.iter().map(|d| Page::Drive(d.name.clone())));
        out.extend(stats.networks.iter().map(|n| Page::Network(n.name.clone())));
    }
    out.push(Page::System);
    out
}

/// What the process table is ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    Name,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Pid,
    User,
}

impl Column {
    /// Numbers start with the largest, words from A.
    const fn descends(self) -> bool {
        matches!(self, Self::Cpu | Self::Memory | Self::Gpu | Self::Disk)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub page: Page,
    pub query: TextInputState,
    pub sort: Column,
    /// Largest or last first.
    pub descending: bool,
    /// Each process under the one that started it.
    pub tree: bool,
    /// Other users' processes too.
    pub everyone: bool,
    pub selected: Option<u32>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            page: Page::Processes,
            query: TextInputState::default(),
            sort: Column::Cpu,
            descending: true,
            tree: false,
            everyone: false,
            selected: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorMsg {
    Show(Page),
    Key(KeyPress),
    Sort(Column),
    Tree(bool),
    Everyone(bool),
    /// Pick a process, or let the picked one go.
    Select(u32),
    Signal {
        pid: u32,
        signal: Signal,
        tree: bool,
    },
    Priority {
        pid: u32,
        nice: i8,
    },
    Copy(String),
}

/// What the window asks of the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    Service(Command),
    Copy(String),
    Close,
}

pub(crate) fn search_key() -> NodeKey {
    NodeKey::named("monitor-search")
}

fn send(msg: MonitorMsg) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::Monitor(msg.clone())
}

/// The window closes on Ctrl+W or Ctrl+Q, as Settings does.
fn closes(press: &KeyPress) -> bool {
    press.ctrl && matches!(press.key, Key::Char('w' | 'W' | 'q' | 'Q'))
}

impl State {
    pub(crate) fn update(&mut self, msg: MonitorMsg, state: &ShellState) -> Vec<Out> {
        match msg {
            MonitorMsg::Show(page) => self.page = page,
            MonitorMsg::Key(press) => return self.key(&press, state),
            MonitorMsg::Sort(column) => {
                if self.sort == column {
                    self.descending = !self.descending;
                } else {
                    self.sort = column;
                    self.descending = column.descends();
                }
            }
            MonitorMsg::Tree(on) => self.tree = on,
            MonitorMsg::Everyone(on) => self.everyone = on,
            MonitorMsg::Select(pid) => {
                self.selected = (self.selected != Some(pid)).then_some(pid);
            }
            MonitorMsg::Signal { pid, signal, tree } => {
                if matches!(signal, Signal::Term | Signal::Kill) {
                    self.selected = None;
                }
                return vec![Out::Service(Command::SignalProcess { pid, signal, tree })];
            }
            MonitorMsg::Priority { pid, nice } => {
                return vec![Out::Service(Command::SetPriority { pid, nice })];
            }
            MonitorMsg::Copy(text) => return vec![Out::Copy(text)],
        }
        Vec::new()
    }

    fn key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Out> {
        if closes(press) {
            return vec![Out::Close];
        }
        if press.ctrl
            && let Key::Char(digit @ '1'..='9') = press.key
        {
            if let Some(page) = pages(state).into_iter().nth(digit as usize - '1' as usize) {
                self.page = page;
            }
            return Vec::new();
        }
        if self.page != Page::Processes {
            return Vec::new();
        }
        let shown = processes::rows(self, state);
        let at = self
            .selected
            .and_then(|pid| shown.iter().position(|(_, p)| p.pid == pid));
        let step = |down: bool| -> Option<u32> {
            let count = shown.len();
            if count == 0 {
                return None;
            }
            let next = match at {
                None if down => 0,
                None => count - 1,
                Some(at) if down => (at + 1).min(count - 1),
                Some(at) => at.saturating_sub(1),
            };
            Some(shown[next].1.pid)
        };
        match press.key {
            Key::Escape if !self.query.value.is_empty() => self.query = TextInputState::default(),
            Key::Escape => self.selected = None,
            Key::Down => self.selected = step(true).or(self.selected),
            Key::Up => self.selected = step(false).or(self.selected),
            Key::Delete => {
                if let Some(pid) = self.selected {
                    let signal = if press.shift {
                        Signal::Kill
                    } else {
                        Signal::Term
                    };
                    self.selected = None;
                    return vec![Out::Service(Command::SignalProcess {
                        pid,
                        signal,
                        tree: false,
                    })];
                }
            }
            Key::Char('t' | 'T') if press.ctrl => self.tree = !self.tree,
            Key::Char('c' | 'C') if press.ctrl => {
                let picked = self
                    .selected
                    .and_then(|pid| shown.iter().find(|(_, p)| p.pid == pid));
                if let Some((_, p)) = picked {
                    return vec![Out::Copy(p.command.clone())];
                }
            }
            _ => {
                if self.query.apply_key(&press.to_event()) == Some(TextInputAction::Changed) {
                    self.selected = None;
                }
            }
        }
        Vec::new()
    }

    /// The picked process, while it still runs.
    pub(crate) fn picked<'a>(&self, state: &'a ShellState) -> Option<&'a Process> {
        let pid = self.selected?;
        state
            .system
            .processes
            .as_ref()?
            .iter()
            .find(|p| p.pid == pid)
    }
}

fn sidebar(
    view: &State,
    state: &ShellState,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let title = text(
        "System Monitor",
        TypeStyle::TITLE_M,
        Rgba::from_color(theme.scheme.on_surface),
    );
    let current = view.page.resolved(state);
    let items: Vec<Element<ShellMessage>> = pages(state)
        .into_iter()
        .map(|page| pages::nav_item(&page, page == current, state))
        .collect();
    let head = SIZE.search_field + m::SMALL_GAP;
    col()
        .w(m::SIDEBAR)
        .h_full()
        .flex_shrink(0.0)
        .p(Edges::all(sm::PAD_SIDE))
        .bg(Rgba::from_color(theme.scheme.surface_container_low))
        .child(
            row()
                .h(SIZE.search_field)
                .px(sm::ROW_PAD)
                .items_center()
                .child(title),
        )
        .child(triton_kit::scroll_area(
            NodeKey::named("monitor-nav"),
            (height - head - 2.0 * sm::PAD_SIDE).max(m::NAV),
            triton_kit::ScrollAreaOptions {
                gap: m::SMALL_GAP / 2.0,
                ..triton_kit::ScrollAreaOptions::default()
            },
            theme,
            ctx.interaction,
            ctx.anim,
            items,
        ))
}

pub(crate) fn view(
    open: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (width, height) = (ctx.logical_size.0 as f32, ctx.logical_size.1 as f32);
    let theme = &state.theme;
    let content = (width - m::SIDEBAR - 2.0 * m::PAD).max(240.0);
    let inner = height - 2.0 * m::PAD;
    let pane = match open.page.resolved(state) {
        Page::Processes => processes::page(open, state, content, inner, ctx),
        page => pages::device(&page, state, content, inner, ctx),
    };
    row()
        .id(NodeKey::named("system-monitor"))
        .w_full()
        .h_full()
        .bg(Rgba::from_color(theme.scheme.surface))
        .on_surface_key(move |event: &InputEvent| {
            let press = KeyPress::from_event(event)?;
            Some(ShellMessage::Monitor(MonitorMsg::Key(press)))
        })
        .child(sidebar(open, state, height, ctx))
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .h_full()
                .p(Edges::all(m::PAD))
                .child(pane),
        )
}

/// The first program the list shows.
pub(crate) fn busiest(view: &State, state: &ShellState) -> Option<u32> {
    processes::rows(view, state).first().map(|(_, p)| p.pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_sorts_its_way_then_turns() {
        let shell = crate::TritonShell::new(crate::BackendMode::Fake);
        let state = shell.state();
        let mut view = State::default();
        let _ = view.update(MonitorMsg::Sort(Column::Name), state);
        assert_eq!((view.sort, view.descending), (Column::Name, false));
        let _ = view.update(MonitorMsg::Sort(Column::Name), state);
        assert!(view.descending);
        let _ = view.update(MonitorMsg::Sort(Column::Memory), state);
        assert_eq!((view.sort, view.descending), (Column::Memory, true));
    }

    #[test]
    fn pages_are_found_by_name() {
        assert_eq!(Page::from_name("cpu", None), Some(Page::Processor));
        assert_eq!(Page::from_name("nope", None), None);
        let mut shell = crate::TritonShell::new(crate::BackendMode::Fake);
        shell.state_mut().system.stats = Some(Box::new(triton_services::fake::stats()));
        let named = Page::from_name("nvme0n1", Some(shell.state()));
        assert_eq!(named, Some(Page::Drive("nvme0n1".to_owned())));
    }
}
