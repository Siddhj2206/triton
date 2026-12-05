//! The Processes page: every program, sortable by any column, flat or as the
//! tree of what started what, and the picked one at length with what can be
//! done to it (GNOME System Monitor's process list, dux-shell's context menu).

use std::cmp::Ordering;
use std::collections::HashMap;
use triton_engine::ui::ClickHandler;
use triton_kit::{PillStatus, TagSize};
use triton_kit::{empty_state, loading_state};

use crate::metric::system_monitor as m;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, NodeKey, Rgba, ViewContext, box_, col, icon, row, text,
};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, ScrollAreaOptions, ScrollExtent, SearchField,
    SearchMode, SortDir, TableColumn, TableDensity, button, chip, row_inks, scroll_area,
    search_field, table_header, table_row,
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

fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().flat_map(char::to_lowercase);
    let mut bi = b.chars().flat_map(char::to_lowercase);
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) => match ac.cmp(&bc) {
                Ordering::Equal => {}
                ord => return ord,
            },
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

fn compare(a: &Process, b: &Process, column: Column) -> Ordering {
    match column {
        Column::Name => cmp_ignore_case(&a.name, &b.name),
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

fn header(
    view: &State,
    state: &ShellState,
    cols: &[(Column, &'static str, f32)],
) -> Element<ShellMessage> {
    let head = |column: Column, label: &str, width: Option<f32>| TableColumn {
        label: label.to_owned(),
        width,
        sorted: (view.sort == column).then_some(if view.descending {
            SortDir::Descending
        } else {
            SortDir::Ascending
        }),
        total: total(column, state),
        on_click: Some(ClickHandler::new(send(MonitorMsg::Sort(column)))),
    };
    let columns = std::iter::once(head(Column::Name, "Name", None))
        .chain(
            cols.iter()
                .map(|&(column, label, width)| head(column, label, Some(width))),
        )
        .collect();
    table_header(&state.theme, TableDensity::Regular, columns)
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
    cols: &[(Column, &'static str, f32)],
    state: &ShellState,
) -> Element<ShellMessage> {
    let (ink, sub) = row_inks(picked, &state.theme);
    let figures = FontSpec::from(TypeStyle::BODY_M).tabular();
    let indent = m::INDENT * depth.min(8) as f32;
    let mut name = row()
        .min_w(0.0)
        .p(Edges::new(0.0, 0.0, 0.0, indent))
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
        name = name.child(triton_kit::tag(
            tag,
            None,
            PillStatus::Attention,
            TagSize::S,
            &state.theme,
        ));
    }
    let pid = p.pid;
    let cells = std::iter::once((name, None))
        .chain(cols.iter().map(|&(column, _, width)| {
            let color = if column == super::Column::Cpu || column == super::Column::Memory {
                ink
            } else {
                sub
            };
            (
                text(cell(p, column), figures.clone(), color).truncate(),
                Some(width),
            )
        }))
        .collect();
    table_row(
        NodeKey::named(&format!("monitor-row-{pid}")),
        TableDensity::Regular,
        picked,
        &state.theme,
        Some(ClickHandler::new(send(MonitorMsg::Select(pid)))),
        cells,
    )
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
                on_click: Some(ClickHandler::new(send(MonitorMsg::Tree(!view.tree)))),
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
                on_click: Some(ClickHandler::new(send(MonitorMsg::Everyone(
                    !view.everyone,
                )))),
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
                on_click: Some(ClickHandler::new(send(msg))),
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
    let priorities =
        row()
            .gap(m::TIGHT_GAP)
            .items_center()
            .children(levels.iter().enumerate().map(|(i, &(label, nice))| {
                chip(
                    theme,
                    Chip {
                        key: NodeKey::named(&format!("monitor-priority-{label}")),
                        label: label.to_owned(),
                        kind: ChipKind::Filter,
                        selected: i == current,
                        on_click: Some(ClickHandler::new(send(MonitorMsg::Priority { pid, nice }))),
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
        .gap(m::TIGHT_GAP)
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
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let muted = Rgba::from_color(theme.scheme.on_surface_variant);
    let search = search_field(
        theme,
        ctx.interaction,
        ctx.text,
        &view.query,
        SearchField {
            key: search_key(),
            placeholder: "Search by name, command, user or PID".to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        },
    );
    let top = row()
        .w_full()
        .flex_shrink(0.0)
        .gap(m::SMALL_GAP)
        .items_center()
        .child(search.flex_1())
        .children(filters(view, theme));
    let shown = rows(view, state);
    let cols = columns(state);
    let picked = view.picked(state);
    let detail_el = picked.map(|p| detail(p, state, width, ctx));
    let tree = view.tree && view.query.value.trim().is_empty();
    let parents: std::collections::HashSet<u32> = if tree {
        state
            .system
            .processes
            .iter()
            .flatten()
            .map(|p| p.ppid)
            .collect()
    } else {
        std::collections::HashSet::new()
    };
    let list_key = NodeKey::named("monitor-list");
    let list: Element<ShellMessage> = if state.system.processes.is_none() {
        loading_state("Reading…", theme, ctx.anim)
    } else if shown.is_empty() {
        empty_state(Some(Icon::Search), "Nothing running matches", None, theme)
    } else {
        let count = shown.len().min(MOST);
        let more = shown.len().saturating_sub(MOST);
        let row_h = crate::metric::table::ROW;
        let scroll_y = ctx.interaction.scroll_offset(list_key).max(0.0);
        let viewport_h = if ctx.logical_size.1 > 0 {
            ctx.logical_size.1 as f32
        } else {
            m::HEIGHT
        };
        let overscan = 6usize;
        let first = ((scroll_y / row_h).floor() as usize)
            .saturating_sub(overscan)
            .min(count);
        let visible = (viewport_h / row_h).ceil() as usize + overscan * 2 + 1;
        let end = (first + visible).min(count);

        let mut items: Vec<Element<ShellMessage>> = Vec::with_capacity(end - first + 3);
        if first > 0 {
            items.push(box_().w_full().h(first as f32 * row_h).flex_shrink(0.0));
        }
        items.extend(shown[first..end].iter().map(|&(depth, p)| {
            let has_children = tree && parents.contains(&p.pid);
            process_row(
                depth,
                p,
                has_children,
                view.selected == Some(p.pid),
                &cols,
                state,
            )
        }));
        if end < count {
            items.push(
                box_()
                    .w_full()
                    .h((count - end) as f32 * row_h)
                    .flex_shrink(0.0),
            );
        }
        if more > 0 {
            items.push(
                row()
                    .h(row_h)
                    .px(m::SMALL_GAP)
                    .items_center()
                    .flex_shrink(0.0)
                    .child(text(
                        format!("{more} more; search to find them"),
                        TypeStyle::BODY_S,
                        muted,
                    )),
            );
        }
        scroll_area(
            list_key,
            ScrollExtent::Fill,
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
        // The list takes what the details leave.
        .child(
            col()
                .w_full()
                .flex_1()
                .min_h(0.0)
                .child(header(view, state, &cols))
                .child(list),
        )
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
