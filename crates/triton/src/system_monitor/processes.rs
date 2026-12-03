//! The Processes page: every program, sortable by any column, flat or as the
//! tree of what started what, and the picked one at length with what can be
//! done to it (GNOME System Monitor's process list, dux-shell's context menu).

use std::cmp::Ordering;
use std::collections::HashMap;
use triton_design::color::STATE_LAYER;
use triton_kit::StateLayerExt;

use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::system_monitor as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, NodeKey, Rgba, ViewContext, box_, col, icon, row, text,
};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, ScrollAreaOptions, SearchField, SearchMode,
    button, chip, scroll_area, search_field,
};
use triton_services::sysmon::ProcState;
use triton_services::{Process, ProcessDetail, Signal};

use super::{Column, MonitorMsg, State, search_key, send};
use crate::monitor;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Rows drawn at most; a search finds the rest.
const MOST: usize = 300;

fn disk(p: &Process) -> Option<u64> {
    Some(p.read? + p.write?)
}

fn compare(a: &Process, b: &Process, column: Column) -> Ordering {
    match column {
        Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        Column::Cpu => a.cpu.cmp(&b.cpu),
        Column::Memory => a.memory.cmp(&b.memory),
        Column::Gpu => a.gpu.cmp(&b.gpu),
        Column::Disk => disk(a).cmp(&disk(b)),
        Column::Pid => a.pid.cmp(&b.pid),
        Column::User => a.user.cmp(&b.user),
    }
    .then(a.pid.cmp(&b.pid))
}

/// What the search and filters leave, in order, each with how deep in the
/// tree it sits.
pub(crate) fn rows<'a>(view: &State, state: &'a ShellState) -> Vec<(usize, &'a Process)> {
    let Some(list) = state.system.processes.as_ref() else {
        return Vec::new();
    };
    let needle = view.query.value.trim().to_lowercase();
    let mut found: Vec<&Process> = list
        .iter()
        .filter(|p| view.everyone || p.mine)
        .filter(|p| {
            needle.is_empty()
                || p.name.to_lowercase().contains(&needle)
                || p.command.to_lowercase().contains(&needle)
                || p.user.to_lowercase() == needle
                || p.pid.to_string() == needle
        })
        .collect();
    let order = |a: &&Process, b: &&Process| {
        let o = compare(a, b, view.sort);
        if view.descending { o.reverse() } else { o }
    };
    found.sort_by(order);
    // A search shows what it found, not where it sits.
    if !view.tree || !needle.is_empty() {
        return found.into_iter().map(|p| (0, p)).collect();
    }
    let shown: HashMap<u32, &Process> = found.iter().map(|p| (p.pid, *p)).collect();
    let mut children: HashMap<u32, Vec<&Process>> = HashMap::new();
    let mut roots = Vec::new();
    for p in &found {
        if p.ppid != p.pid && shown.contains_key(&p.ppid) {
            children.entry(p.ppid).or_default().push(p);
        } else {
            roots.push(*p);
        }
    }
    let mut out = Vec::with_capacity(found.len());
    let mut stack: Vec<(usize, &Process)> = roots.into_iter().rev().map(|p| (0, p)).collect();
    while let Some((depth, p)) = stack.pop() {
        out.push((depth, p));
        if let Some(kids) = children.get(&p.pid) {
            stack.extend(kids.iter().rev().map(|k| (depth + 1, *k)));
        }
    }
    out
}

fn columns(state: &ShellState) -> Vec<(Column, &'static str, f32)> {
    let gpu = state
        .system
        .stats
        .as_deref()
        .is_some_and(|s| monitor::Device::Gpu.present(s))
        || state
            .system
            .processes
            .iter()
            .flatten()
            .any(|p| p.gpu.is_some());
    let mut out = vec![
        (Column::Cpu, "CPU", m::CPU),
        (Column::Memory, "Memory", m::MEMORY),
    ];
    if gpu {
        out.push((Column::Gpu, "GPU", m::GPU));
    }
    out.extend([
        (Column::Disk, "Disk", m::DISK),
        (Column::Pid, "PID", m::PID),
        (Column::User, "User", m::USER),
    ]);
    out
}

fn cell(p: &Process, column: Column) -> String {
    match column {
        Column::Name => p.name.clone(),
        Column::Cpu => monitor::percent(p.cpu),
        Column::Memory => monitor::bytes(p.memory),
        Column::Gpu => p.gpu.map_or_else(String::new, monitor::percent),
        Column::Disk => match disk(p) {
            Some(0) => String::new(),
            Some(rate) => monitor::rate(rate),
            None => "—".to_owned(),
        },
        Column::Pid => p.pid.to_string(),
        Column::User => p.user.clone(),
    }
}

/// The whole machine's share above its column, as GNOME heads them.
fn total(column: Column, state: &ShellState) -> Option<String> {
    let stats = state.system.stats.as_deref()?;
    match column {
        Column::Cpu => Some(monitor::percent(stats.cpu.usage)),
        Column::Memory => Some(monitor::percent(monitor::tenths(
            stats.memory.used,
            stats.memory.total,
        ))),
        Column::Gpu => stats
            .gpus
            .first()
            .and_then(|g| g.usage)
            .map(monitor::percent),
        _ => None,
    }
}

fn header(view: &State, state: &ShellState) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let muted = Rgba::from_color(s.on_surface_variant);
    let lit = Rgba::from_color(s.primary);
    let strong = Rgba::from_color(s.on_surface);
    let head = |column: Column, label: &str, width: Option<f32>| {
        let on = view.sort == column;
        let color = if on { lit } else { muted };
        let arrow = if view.descending {
            Icon::ArrowDownward
        } else {
            Icon::ArrowUpward
        };
        let mut words = col().child(
            row()
                .gap(2.0)
                .items_center()
                .child_opt(on.then(|| icon(arrow, IconStyle::Outlined, SIZE.icon_s * 0.75, color)))
                .child(text(label.to_owned(), TypeStyle::LABEL_S, color)),
        );
        // Every head is two lines, so the names line up across the row.
        let sum = total(column, state).unwrap_or_default();
        if width.is_some() {
            words = words.items_end();
        }
        words = words.child(text(
            sum,
            FontSpec::from(TypeStyle::LABEL_L).tabular(),
            strong,
        ));
        let mut cell = row()
            .h_full()
            .items_center()
            .rounded(RADII.sm)
            .state_layers(Rgba::TRANSPARENT, strong)
            .on_click(send(MonitorMsg::Sort(column)));
        cell = match width {
            Some(w) => {
                cell.w(w)
                    .flex_shrink(0.0)
                    .justify_end()
                    .p(Edges::new(0.0, m::SMALL_GAP, 0.0, 0.0))
            }
            None => cell
                .flex_1()
                .min_w(0.0)
                .p(Edges::new(0.0, 0.0, 0.0, m::SMALL_GAP)),
        };
        cell.child(words)
    };
    row()
        .h(m::HEADER + 12.0)
        .w_full()
        .flex_shrink(0.0)
        .items_center()
        .child(head(Column::Name, "Name", None))
        .children(
            columns(state)
                .into_iter()
                .map(|(column, label, width)| head(column, label, Some(width))),
        )
}

fn state_tag(p: &Process) -> Option<&'static str> {
    match p.state {
        ProcState::Stopped => Some("Paused"),
        ProcState::Zombie => Some("Ended"),
        ProcState::Waiting => Some("Waiting"),
        _ => None,
    }
}

fn process_row(
    depth: usize,
    p: &Process,
    has_children: bool,
    picked: bool,
    state: &ShellState,
) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let (bg, ink, sub) = if picked {
        (
            Rgba::from_color(s.secondary_container),
            Rgba::from_color(s.on_secondary_container),
            Rgba::from_color(s.on_secondary_container),
        )
    } else {
        (
            Rgba::TRANSPARENT,
            Rgba::from_color(s.on_surface),
            Rgba::from_color(s.on_surface_variant),
        )
    };
    let figures = FontSpec::from(TypeStyle::BODY_M).tabular();
    let indent = m::INDENT * depth.min(8) as f32;
    let mut name = row()
        .flex_1()
        .min_w(0.0)
        .p(Edges::new(0.0, 0.0, 0.0, m::SMALL_GAP + indent))
        .gap(m::SMALL_GAP)
        .items_center();
    if depth > 0 || has_children {
        let glyph = if has_children {
            Icon::ArrowDropDown
        } else {
            Icon::Remove
        };
        name = name.child(icon(glyph, IconStyle::Outlined, SIZE.icon_s, sub));
    }
    name = name.child(text(p.name.clone(), TypeStyle::BODY_M, ink).truncate());
    if let Some(tag) = state_tag(p) {
        name = name.child(
            row()
                .px(6.0)
                .h(18.0)
                .items_center()
                .rounded(9.0)
                .bg(Rgba::from_color(s.tertiary_container))
                .child(text(
                    tag,
                    TypeStyle::LABEL_S,
                    Rgba::from_color(s.on_tertiary_container),
                )),
        );
    }
    let pid = p.pid;
    row()
        .id(NodeKey::named(&format!("monitor-row-{pid}")))
        .h(m::ROW)
        .w_full()
        .flex_shrink(0.0)
        .items_center()
        .rounded(RADII.sm)
        .bg(bg)
        .hover_bg(if picked {
            bg
        } else {
            ink.with_alpha(STATE_LAYER.hover)
        })
        .on_click(send(MonitorMsg::Select(pid)))
        .child(name)
        .children(columns(state).into_iter().map(|(column, _, width)| {
            let color = if column == super::Column::Cpu || column == super::Column::Memory {
                ink
            } else {
                sub
            };
            row()
                .w(width)
                .flex_shrink(0.0)
                .justify_end()
                .p(Edges::new(0.0, m::SMALL_GAP, 0.0, 0.0))
                .child(text(cell(p, column), figures.clone(), color).truncate())
        }))
}

fn filters(view: &State, theme: &Theme) -> [Element<ShellMessage>; 2] {
    [
        chip(
            theme,
            Chip {
                key: NodeKey::named("monitor-tree"),
                label: "Tree".to_owned(),
                icon: Some(Icon::AccountTree),
                kind: ChipKind::Filter,
                selected: view.tree,
                on_click: Some(Box::new(send(MonitorMsg::Tree(!view.tree)))),
                ..Chip::default()
            },
        ),
        chip(
            theme,
            Chip {
                key: NodeKey::named("monitor-everyone"),
                label: "All users".to_owned(),
                kind: ChipKind::Filter,
                selected: view.everyone,
                on_click: Some(Box::new(send(MonitorMsg::Everyone(!view.everyone)))),
                ..Chip::default()
            },
        ),
    ]
}

/// How long ago `started` (seconds since the epoch) was.
fn since(started: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{} ago", monitor::duration(now.saturating_sub(started)))
}

fn priority(nice: i8) -> &'static str {
    match nice {
        i8::MIN..=-10 => "Very high",
        -9..=-1 => "High",
        0 => "Normal",
        1..=9 => "Low",
        _ => "Very low",
    }
}

fn facts(p: &Process, detail: Option<&ProcessDetail>) -> Vec<(&'static str, String)> {
    let mut out = vec![
        ("User", p.user.clone()),
        ("Started", since(p.started)),
        ("CPU time", monitor::duration(p.cpu_time)),
        ("Threads", p.threads.to_string()),
        ("Priority", format!("{} ({})", priority(p.nice), p.nice)),
        ("Memory", monitor::bytes(p.memory)),
    ];
    if let Some(vram) = p.vram {
        out.push(("Video memory", monitor::bytes(vram)));
    }
    let Some(d) = detail.filter(|d| d.pid == p.pid) else {
        return out;
    };
    out.extend(
        d.swap
            .filter(|s| *s > 0)
            .map(|s| ("Swap", monitor::bytes(s))),
    );
    out.extend(d.open_files.map(|n| ("Open files", n.to_string())));
    out.extend(d.read_total.map(|n| ("Read", monitor::bytes(n))));
    out.extend(d.written_total.map(|n| ("Written", monitor::bytes(n))));
    out.extend(d.unit.clone().map(|u| ("Unit", u)));
    out.extend(d.cwd.clone().map(|c| ("Folder", c)));
    out
}

/// The picked process at length, and what can be done to it.
fn detail(
    p: &Process,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let strong = Rgba::from_color(s.on_surface);
    let muted = Rgba::from_color(s.on_surface_variant);
    let pid = p.pid;
    let paused = p.state == ProcState::Stopped;
    let mut act = |key: &str, label: &str, glyph: Icon, tone, msg: MonitorMsg| {
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named(key),
                label: label.to_owned(),
                lead_icon: Some(glyph),
                tone,
                size: ButtonSize::S,
                on_click: Some(Box::new(send(msg))),
                ..Button::default()
            },
        )
    };
    let signal = |signal, tree| MonitorMsg::Signal { pid, signal, tree };
    let actions = row()
        .gap(m::SMALL_GAP)
        .items_center()
        .child(act(
            "monitor-pause",
            if paused { "Continue" } else { "Pause" },
            if paused { Icon::PlayArrow } else { Icon::Pause },
            ButtonTone::Tonal,
            signal(if paused { Signal::Cont } else { Signal::Stop }, false),
        ))
        .child(act(
            "monitor-copy",
            "Copy command",
            Icon::ContentCopy,
            ButtonTone::Tonal,
            MonitorMsg::Copy(p.command.clone()),
        ))
        .child(act(
            "monitor-end-tree",
            "End tree",
            Icon::AccountTree,
            ButtonTone::Tonal,
            signal(Signal::Term, true),
        ))
        .child(act(
            "monitor-quit",
            "End",
            Icon::Close,
            ButtonTone::Tonal,
            signal(Signal::Term, false),
        ))
        .child(act(
            "monitor-kill",
            "Force quit",
            Icon::Stop,
            ButtonTone::Destructive,
            signal(Signal::Kill, false),
        ));
    let levels: [(&str, i8); 3] = [("Low", 10), ("Normal", 0), ("High", -5)];
    let current = match p.nice {
        n if n > 0 => 0,
        0 => 1,
        _ => 2,
    };
    let priorities = row()
        .gap(4.0)
        .items_center()
        .children(levels.iter().enumerate().map(|(i, &(label, nice))| {
            chip(
                theme,
                Chip {
                    key: NodeKey::named(&format!("monitor-priority-{label}")),
                    label: label.to_owned(),
                    kind: ChipKind::Filter,
                    selected: i == current,
                    on_click: Some(Box::new(send(MonitorMsg::Priority { pid, nice }))),
                    ..Chip::default()
                },
            )
        }));
    let heading = row()
        .w_full()
        .gap(m::SMALL_GAP)
        .items_center()
        .child(text(p.name.clone(), TypeStyle::TITLE_M, strong))
        .child(text(
            format!("PID {pid}"),
            FontSpec::from(TypeStyle::BODY_S).tabular(),
            muted,
        ))
        .child(box_().flex_1())
        .child(text("Priority", TypeStyle::BODY_S, muted))
        .child(priorities);
    let command = text(p.command.clone(), FontSpec::from(TypeStyle::MONO), muted).truncate();
    let cells = facts(p, state.system.process_detail.as_ref());
    let per_row = ((width - 2.0 * m::CARD_PAD) / m::LABEL).floor().max(1.0) as usize;
    let grid = col()
        .w_full()
        .gap(4.0)
        .children(cells.chunks(per_row).map(|chunk| {
            row().w_full().children(chunk.iter().map(|(label, value)| {
                col()
                    .w(m::LABEL)
                    .flex_shrink(0.0)
                    .p(Edges::new(0.0, m::SMALL_GAP, 0.0, 0.0))
                    .child(text(*label, TypeStyle::BODY_S, muted))
                    .child(
                        text(
                            value.clone(),
                            FontSpec::from(TypeStyle::BODY_M).tabular(),
                            strong,
                        )
                        .truncate(),
                    )
            }))
        }));
    col()
        .id(NodeKey::named("monitor-detail"))
        .w(width)
        .flex_shrink(0.0)
        .p(Edges::all(m::CARD_PAD))
        .gap(m::SMALL_GAP)
        .rounded(RADII.lg)
        .bg(Rgba::from_color(s.surface_container_low))
        .child(heading)
        .child(command)
        .child(grid)
        .child(row().w_full().justify_end().child(actions))
}

pub(super) fn page(
    view: &State,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let muted = Rgba::from_color(theme.scheme.on_surface_variant);
    let search = search_field(
        &view.query,
        SearchField {
            key: search_key(),
            placeholder: "Search by name, command, user or PID".to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        },
        theme,
        ctx.interaction,
        ctx.text,
    );
    let top = row()
        .w_full()
        .flex_shrink(0.0)
        .gap(m::SMALL_GAP)
        .items_center()
        .child(search.flex_1())
        .children(filters(view, theme));
    let shown = rows(view, state);
    let picked = view.picked(state);
    let detail_el = picked.map(|p| detail(p, state, width, ctx));
    let parents: std::collections::HashSet<u32> = state
        .system
        .processes
        .iter()
        .flatten()
        .map(|p| p.ppid)
        .collect();
    let above = SIZE.search_field + m::HEADER + 12.0 + 2.0 * m::GAP;
    let below = if detail_el.is_some() {
        m::DETAIL + m::GAP
    } else {
        0.0
    };
    let list_height = (height - above - below).max(m::ROW * 3.0);
    let list: Element<ShellMessage> = if state.system.processes.is_none() {
        col()
            .h(list_height)
            .w_full()
            .items_center()
            .justify_center()
            .child(text("Reading…", TypeStyle::BODY_M, muted))
    } else if shown.is_empty() {
        col()
            .h(list_height)
            .w_full()
            .items_center()
            .justify_center()
            .child(text("Nothing running matches", TypeStyle::BODY_M, muted))
    } else {
        let more = shown.len().saturating_sub(MOST);
        let tree = view.tree && view.query.value.trim().is_empty();
        let mut items: Vec<Element<ShellMessage>> = shown
            .iter()
            .take(MOST)
            .map(|&(depth, p)| {
                let has_children = tree && parents.contains(&p.pid);
                process_row(depth, p, has_children, view.selected == Some(p.pid), state)
            })
            .collect();
        if more > 0 {
            items.push(row().h(m::ROW).px(m::SMALL_GAP).items_center().child(text(
                format!("{more} more; search to find them"),
                TypeStyle::BODY_S,
                muted,
            )));
        }
        scroll_area(
            NodeKey::named("monitor-list"),
            list_height,
            ScrollAreaOptions {
                bleed: m::PAD,
                ..ScrollAreaOptions::default()
            },
            theme,
            ctx.interaction,
            ctx.anim,
            items,
        )
    };
    col()
        .w(width)
        .h_full()
        .gap(m::GAP)
        .child(top)
        .child(col().w_full().child(header(view, state)).child(list))
        .child_opt(detail_el)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> crate::TritonShell {
        let mut shell = crate::TritonShell::new(crate::BackendMode::Fake);
        shell.state_mut().system.processes = Some(triton_services::fake::processes());
        shell
    }

    #[test]
    fn the_tree_puts_each_under_what_started_it() {
        let shell = shell();
        let view = State {
            tree: true,
            everyone: true,
            ..State::default()
        };
        let order: Vec<(usize, u32)> = rows(&view, shell.state())
            .into_iter()
            .map(|(depth, p)| (depth, p.pid))
            .collect();
        // systemd, then niri's children by CPU: cargo, firefox and its
        // content process, nautilus; pipewire last.
        assert_eq!(
            order,
            [
                (0, 1),
                (1, 1203),
                (2, 3120),
                (2, 2210),
                (3, 2291),
                (2, 3005),
                (1, 812)
            ]
        );
    }

    #[test]
    fn a_search_flattens_and_only_the_users_own_show_at_first() {
        let shell = shell();
        let mut view = State {
            tree: true,
            ..State::default()
        };
        view.query.value = "fire".to_owned();
        let found: Vec<u32> = rows(&view, shell.state())
            .iter()
            .map(|(_, p)| p.pid)
            .collect();
        assert_eq!(found, [2210]);
        view.query.value.clear();
        view.tree = false;
        assert!(rows(&view, shell.state()).iter().all(|(_, p)| p.mine));
    }
}
