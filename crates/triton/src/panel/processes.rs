//! The process list, kept small: what runs, how much of the machine and memory
//! each takes, and a way to end one (dux-shell's `processlist`, GNOME System
//! Monitor's "End" and "Kill").

use triton_design::material::Material;
use triton_design::metric::{picker, processes as m};
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::{Element, Key, NodeKey, Rgba, Theme, ViewContext, box_, col, row, text};
use triton_kit::{
    Button, ButtonTone, CapPart, Chip, ChipKind, KeyHint, PickerRow, ScrollAreaOptions,
    SearchField, SearchMode, TextInputAction, TextInputState, button, chip, panel, picker_disc,
    picker_inks, picker_row, scroll_area, search_field,
};
use triton_services::{Command, Process, Signal};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// What the list is ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Cpu,
    Memory,
    Name,
}

impl Sort {
    pub const ALL: [Self; 3] = [Self::Cpu, Self::Memory, Self::Name];

    const fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Name => "Name",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub query: TextInputState,
    pub sort: Sort,
    /// Other users' processes too; at first only the user's, as GNOME shows.
    pub everyone: bool,
    /// By pid, so the selection stays put as the list is read again. `None`
    /// means the first.
    pub selected: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcMsg {
    Key(KeyPress),
    Select(u32),
    Sort(Sort),
    Everyone(bool),
    End { pid: u32, force: bool },
}

pub fn search_key() -> NodeKey {
    NodeKey::named("processes-search")
}

fn item_key(pid: u32) -> NodeKey {
    NodeKey::named(&format!("processes-item-{pid}"))
}

/// What the query and filter leave, in order.
pub(crate) fn matches<'a>(view: &State, state: &'a ShellState) -> Vec<&'a Process> {
    let needle = view.query.value.trim().to_lowercase();
    let mut found: Vec<&Process> = state
        .system
        .processes
        .iter()
        .flatten()
        .filter(|p| view.everyone || p.mine)
        .filter(|p| {
            needle.is_empty()
                || p.name.to_lowercase().contains(&needle)
                || p.pid.to_string() == needle
        })
        .collect();
    match view.sort {
        Sort::Cpu => found.sort_by_key(|p| (std::cmp::Reverse(p.cpu), std::cmp::Reverse(p.memory))),
        Sort::Memory => found.sort_by_key(|p| std::cmp::Reverse(p.memory)),
        Sort::Name => found.sort_by_key(|p| (p.name.to_lowercase(), p.pid)),
    }
    found
}

fn selection(view: &State, found: &[&Process]) -> Option<u32> {
    view.selected
        .filter(|pid| found.iter().any(|p| p.pid == *pid))
        .or_else(|| found.first().map(|p| p.pid))
}

impl State {
    pub(crate) fn update(&mut self, msg: ProcMsg, state: &ShellState) -> Vec<Effect> {
        match msg {
            ProcMsg::Key(press) => return self.key(&press, state),
            ProcMsg::Select(pid) => self.selected = Some(pid),
            ProcMsg::Sort(sort) => self.sort = sort,
            ProcMsg::Everyone(on) => self.everyone = on,
            ProcMsg::End { pid, force } => {
                return vec![Effect::Service(end(pid, force))];
            }
        }
        Vec::new()
    }

    fn key(&mut self, press: &KeyPress, state: &ShellState) -> Vec<Effect> {
        let found = matches(self, state);
        let at = selection(self, &found).and_then(|pid| found.iter().position(|p| p.pid == pid));
        let step = |down: bool| {
            let count = found.len();
            if count == 0 {
                return None;
            }
            let at = at.unwrap_or(0);
            let next = if down {
                (at + 1) % count
            } else {
                (at + count - 1) % count
            };
            Some(found[next].pid)
        };
        let at_end = self.query.cursor == self.query.value.len();
        match press.key {
            Key::Escape if self.query.value.is_empty() => return vec![Effect::Close],
            Key::Escape => self.query = TextInputState::default(),
            Key::Down => self.selected = step(true).or(self.selected),
            Key::Up => self.selected = step(false).or(self.selected),
            Key::Delete if at_end => {
                let pid = at.map(|at| found[at].pid);
                return pid
                    .map(|pid| Effect::Service(end(pid, press.shift)))
                    .into_iter()
                    .collect();
            }
            Key::Char(digit @ '1'..='3') if press.ctrl => {
                self.sort = Sort::ALL[digit as usize - '1' as usize];
            }
            _ => {
                if self.query.apply_key(&press.to_event()) == Some(TextInputAction::Changed) {
                    self.selected = None;
                }
            }
        }
        Vec::new()
    }

    /// What to scroll to after the keyboard has moved.
    pub(crate) fn reveal(&self, state: &ShellState) -> Option<NodeKey> {
        selection(self, &matches(self, state)).map(item_key)
    }
}

fn end(pid: u32, force: bool) -> Command {
    let signal = if force { Signal::Kill } else { Signal::Term };
    Command::SignalProcess {
        pid,
        signal,
        tree: false,
    }
}

fn send(msg: ProcMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Processes(msg.clone()))
}

/// Memory as people read it.
fn memory(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let mib = bytes as f64 / MIB;
    if mib >= 1024.0 {
        format!("{:.1} GB", mib / 1024.0)
    } else if mib >= 1.0 {
        format!("{mib:.0} MB")
    } else {
        format!("{} kB", bytes / 1024)
    }
}

fn cpu(tenths: u16) -> String {
    format!("{}.{}%", tenths / 10, tenths % 10)
}

fn chips(view: &State, theme: &Theme) -> Element<ShellMessage> {
    let sorts = Sort::ALL.map(|sort| {
        chip(
            theme,
            Chip {
                key: NodeKey::named(&format!("processes-sort-{}", sort.label())),
                label: sort.label().to_owned(),
                kind: ChipKind::Tag,
                selected: view.sort == sort,
                on_click: Some(send(ProcMsg::Sort(sort))),
                ..Chip::default()
            },
        )
    });
    let everyone = chip(
        theme,
        Chip {
            key: NodeKey::named("processes-everyone"),
            label: "All users".to_owned(),
            kind: ChipKind::Filter,
            selected: view.everyone,
            on_click: Some(send(ProcMsg::Everyone(!view.everyone))),
            ..Chip::default()
        },
    );
    row()
        .h(m::CHIPS)
        .w_full()
        .flex_shrink(0.0)
        .gap(m::CHIP_GAP)
        .items_center()
        .children(sorts)
        .child(box_().flex_1())
        .child(everyone)
}

fn columns(ink: Rgba, cpu: String, memory: String) -> Element<ShellMessage> {
    let cell = |value: String| {
        row()
            .w(m::COLUMN)
            .flex_shrink(0.0)
            .justify_end()
            .child(text(value, TypeStyle::BODY_M, ink))
    };
    row().flex_shrink(0.0).child(cell(cpu)).child(cell(memory))
}

fn process_row(p: &Process, selected: bool, theme: &Theme) -> Element<ShellMessage> {
    let (ink, sub) = picker_inks(selected, theme);
    let initial = p
        .name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    let leading = picker_disc(picker::DISC, text(initial, TypeStyle::LABEL_L, ink), theme);
    let below = if p.mine {
        p.pid.to_string()
    } else {
        format!("{} · another user", p.pid)
    };
    col()
        .id(item_key(p.pid))
        .w_full()
        .flex_shrink(0.0)
        .child(picker_row(
            PickerRow {
                key: NodeKey::named(&format!("processes-row-{}", p.pid)),
                leading,
                title: p.name.clone(),
                below: Some(text(below, TypeStyle::BODY_S, sub).truncate()),
                selected,
                trailing: Some(columns(ink, cpu(p.cpu), memory(p.memory))),
                on_click: send(ProcMsg::Select(p.pid)),
            },
            theme,
        ))
}

fn hints() -> Vec<KeyHint> {
    vec![
        KeyHint::new(&[CapPart::Word("Del")], "Quit"),
        KeyHint::new(
            &[CapPart::Word("Shift"), CapPart::Word("Del")],
            "Force quit",
        ),
        KeyHint::new(&[CapPart::Word("Ctrl"), CapPart::Word("1–3")], "Sort"),
    ]
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let found = matches(view, state);
    let selected = selection(view, &found);
    let muted = Rgba::from_color(theme.scheme.on_surface_variant);
    let search = search_field(
        &view.query,
        SearchField {
            key: search_key(),
            placeholder: "Search processes".to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        },
        theme,
        ctx.interaction,
        ctx.text,
    );
    let header = row()
        .h(m::HEADER)
        .w_full()
        .flex_shrink(0.0)
        .px(picker::PAD)
        .items_center()
        .child(
            box_()
                .flex_1()
                .child(text("NAME", TypeStyle::LABEL_S, muted)),
        )
        .child(
            row()
                .w(m::COLUMN)
                .justify_end()
                .child(text("CPU", TypeStyle::LABEL_S, muted)),
        )
        .child(
            row()
                .w(m::COLUMN)
                .justify_end()
                .child(text("MEMORY", TypeStyle::LABEL_S, muted)),
        );
    let list_height =
        m::HEIGHT - 2.0 * m::PAD - m::SEARCH - m::CHIPS - m::HEADER - m::ACTIONS - 4.0 * m::GAP;
    let list: Element<ShellMessage> = if state.system.processes.is_none() {
        col()
            .h(list_height)
            .w_full()
            .items_center()
            .justify_center()
            .child(text("Reading…", TypeStyle::BODY_M, muted))
    } else if found.is_empty() {
        col()
            .h(list_height)
            .w_full()
            .items_center()
            .justify_center()
            .child(text("Nothing running matches", TypeStyle::BODY_M, muted))
    } else {
        let rows: Vec<Element<ShellMessage>> = found
            .iter()
            .map(|p| process_row(p, Some(p.pid) == selected, theme))
            .collect();
        scroll_area(
            NodeKey::named("processes-list"),
            list_height,
            ScrollAreaOptions {
                bleed: m::PAD,
                ..ScrollAreaOptions::default()
            },
            theme,
            ctx.interaction,
            ctx.anim,
            rows,
        )
    };
    let mut action = |key: &str, label: &str, tone, force| {
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named(key),
                label: label.to_owned(),
                tone,
                disabled: selected.is_none(),
                on_click: selected.map(|pid| send(ProcMsg::End { pid, force })),
                ..Button::default()
            },
        )
    };
    let actions = row()
        .h(m::ACTIONS)
        .w_full()
        .flex_shrink(0.0)
        .gap(m::GAP)
        .items_center()
        .justify_end()
        .child(action("processes-quit", "Quit", ButtonTone::Tonal, false))
        .child(action(
            "processes-kill",
            "Force quit",
            ButtonTone::Destructive,
            true,
        ));
    let element = panel(Material::Thick, RADII.lg, theme)
        .id(NodeKey::named("processes-panel"))
        .w(m::WIDTH)
        .h(m::HEIGHT)
        .p(m::PAD)
        .gap(m::GAP)
        .clip()
        .child(search)
        .child(chips(view, theme))
        .child(header)
        .child(list)
        .child(actions);
    Card {
        element,
        hints: hints(),
        placement: Placement::Center,
        backdrop: ShellMessage::DismissPanel,
        // Every key is the list's, `Esc` included.
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Processes(ProcMsg::Key(press.clone())))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_shares_read_as_people_say_them() {
        assert_eq!(memory(1310 * 1024 * 1024), "1.3 GB");
        assert_eq!(memory(96 * 1024 * 1024), "96 MB");
        assert_eq!(memory(300 * 1024), "300 kB");
        assert_eq!(cpu(611), "61.1%");
        assert_eq!(cpu(0), "0.0%");
    }
}
