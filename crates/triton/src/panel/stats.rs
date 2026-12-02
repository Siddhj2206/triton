//! What hangs under the bar's readings: one popout for all of them. A tile
//! per device across the top, each with its last two minutes, picks what the
//! rest shows: that device's graph and figures, and the programs sorted by
//! how much of it they take (dux-shell's system monitor popout). A program
//! picked in the list can be ended from here.

use std::cmp::Reverse;
use std::collections::VecDeque;

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::stats as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, NodeKey, Rgba, Theme, ViewContext, box_, col, icon, row, text,
};
use triton_kit::{Button, ButtonTone, area_chart, button, chart_card, panel};
use triton_services::{Process, Stats};

use super::{Card, Placement};
use crate::keys::KeyPress;
use crate::monitor::{self, Device, Gauge, HISTORY, Level};
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Programs listed.
const ROWS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatsMsg {
    /// Open the system monitor.
    Monitor,
    /// Show this device and sort by it.
    Show(Device),
    /// Pick a program in the list, or let it go.
    Select(u32),
    /// Ask the picked program to quit.
    End(u32),
}

fn tone(level: Level, theme: &Theme) -> Rgba {
    Rgba::from_color(match level {
        Level::Calm => theme.scheme.primary,
        Level::Warn => theme.scheme.tertiary,
        Level::Danger => theme.scheme.error,
    })
}

fn inner_width() -> f32 {
    m::WIDTH - 2.0 * m::PAD
}

/// The graph, with the figures beside it.
fn graph_width() -> f32 {
    inner_width() - m::FACTS - m::GAP
}

/// A device's headline figure, how alarming it is, and its graph for a tile.
fn summary(device: Device, stats: &Stats, state: &ShellState) -> (String, Level, Vec<f32>) {
    let history = &state.monitor;
    match device {
        Device::Cpu => (
            monitor::percent(stats.cpu.usage),
            Gauge::Cpu.level(i64::from(stats.cpu.usage)),
            monitor::shares(&history.cpu),
        ),
        Device::Memory => {
            let used = monitor::tenths(stats.memory.used, stats.memory.total);
            (
                monitor::percent(used),
                Gauge::Memory.level(i64::from(used)),
                monitor::shares(&history.memory),
            )
        }
        Device::Gpu => {
            let usage = stats.gpus.first().and_then(|g| g.usage).unwrap_or(0);
            (
                monitor::percent(usage),
                Gauge::Gpu.level(i64::from(usage)),
                monitor::shares(&history.gpu),
            )
        }
        Device::Network => {
            let down = stats.networks.iter().map(|n| n.down).sum();
            let mut lines = monitor::rates(&[&history.down]);
            (monitor::rate(down), Level::Calm, lines.remove(0))
        }
        Device::Disk => {
            let busy: u64 = stats.disks.iter().map(|d| d.read + d.write).sum();
            let sums: VecDeque<u64> = history
                .read
                .iter()
                .zip(&history.write)
                .map(|(r, w)| r + w)
                .collect();
            let mut lines = monitor::rates(&[&sums]);
            (monitor::rate(busy), Level::Calm, lines.remove(0))
        }
    }
}

/// The row of devices; the chosen one is lit.
fn tiles(stats: &Stats, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let devices: Vec<Device> = Device::ALL
        .into_iter()
        .filter(|d| d.present(stats))
        .collect();
    let count = devices.len().max(1) as f32;
    let width = (inner_width() - m::TILE_GAP * (count - 1.0)) / count;
    let tiles = devices.into_iter().map(|device| {
        let chosen = device == state.stats_device;
        let (figure, level, values) = summary(device, stats, state);
        let (bg, fg) = if chosen {
            (s.primary_container, s.on_primary_container)
        } else {
            (s.surface_container_highest, s.on_surface)
        };
        let (bg, fg) = (Rgba::from_color(bg), Rgba::from_color(fg));
        let line = if chosen { fg } else { tone(level, theme) };
        let key = NodeKey::named(&format!("stats-tile-{device:?}"));
        col()
            .id(key)
            .w(width)
            .h(m::TILE)
            .flex_shrink(0.0)
            .rounded(RADII.md)
            .bg(bg)
            .hover_bg(bg.over(fg, STATE_LAYER.hover))
            .press_bg(bg.over(fg, STATE_LAYER.press))
            .clip()
            .on_click(move || ShellMessage::Stats(StatsMsg::Show(device)))
            .child(
                col()
                    .p(Edges::new(8.0, 10.0, 0.0, 10.0))
                    .child(
                        row()
                            .gap(4.0)
                            .items_center()
                            .child(icon(device.icon(), IconStyle::Outlined, SIZE.icon_s, fg))
                            .child(text(device.short(), TypeStyle::LABEL_S, fg).truncate()),
                    )
                    .child(text(
                        figure,
                        FontSpec::from(TypeStyle::LABEL_L).tabular(),
                        fg,
                    )),
            )
            .child(
                box_()
                    .absolute()
                    .inset_xy(0.0, m::TILE - m::TILE_CHART)
                    .child(area_chart(&values, HISTORY, width, m::TILE_CHART, line)),
            )
    });
    row().w_full().gap(m::TILE_GAP).children(tiles)
}

/// One line on the graph, with what it is and its figure now.
struct Line {
    values: Vec<f32>,
    label: &'static str,
    figure: String,
}

/// The chosen device, at length.
struct Pane {
    title: String,
    subtitle: String,
    level: Level,
    lines: Vec<Line>,
    facts: Vec<(&'static str, String)>,
}

fn ghz(mhz: u32) -> String {
    format!("{}.{:02} GHz", mhz / 1000, mhz % 1000 / 10)
}

fn watts(mw: u32) -> String {
    format!("{}.{} W", mw / 1000, mw % 1000 / 100)
}

fn of(used: u64, total: u64) -> String {
    format!("{} of {}", monitor::bytes(used), monitor::bytes(total))
}

fn cpu_pane(stats: &Stats, state: &ShellState) -> Pane {
    let cpu = &stats.cpu;
    let mut lines = vec![Line {
        values: monitor::shares(&state.monitor.cpu),
        label: "Usage",
        figure: monitor::percent(cpu.usage),
    }];
    if let Some(t) = cpu.temp {
        lines.push(Line {
            values: monitor::shares(&state.monitor.cpu_temp),
            label: "Temperature",
            figure: monitor::degrees(t),
        });
    }
    let mut facts = vec![("Clock", ghz(cpu.mhz))];
    if cpu.max_mhz > 0 {
        facts.push(("Fastest", ghz(cpu.max_mhz)));
    }
    let load = stats.load[0];
    facts.push(("Load", format!("{}.{:02}", load / 100, load % 100)));
    facts.push(("Tasks", stats.tasks.to_string()));
    facts.push(("Up", monitor::duration(stats.uptime)));
    let mut subtitle = format!("{} cores, {} threads", cpu.cores, cpu.threads.len());
    if let Some(governor) = &cpu.governor {
        subtitle.push_str(&format!(" · {governor}"));
    }
    Pane {
        title: cpu.model.clone(),
        subtitle,
        level: Gauge::Cpu.level(i64::from(cpu.usage)),
        lines,
        facts,
    }
}

fn memory_pane(stats: &Stats, state: &ShellState) -> Pane {
    let mem = &stats.memory;
    let used = monitor::tenths(mem.used, mem.total);
    let mut lines = vec![Line {
        values: monitor::shares(&state.monitor.memory),
        label: "In use",
        figure: of(mem.used, mem.total),
    }];
    if mem.swap_total > 0 {
        lines.push(Line {
            values: monitor::shares(&state.monitor.swap),
            label: "Swap",
            figure: of(mem.swap_used, mem.swap_total),
        });
    }
    Pane {
        title: "Memory".to_owned(),
        subtitle: format!("{} installed", monitor::bytes(mem.total)),
        level: Gauge::Memory.level(i64::from(used)),
        lines,
        facts: vec![
            ("Available", monitor::bytes(mem.available)),
            ("Cached", monitor::bytes(mem.cached + mem.buffers)),
            ("Shared", monitor::bytes(mem.shared)),
        ],
    }
}

fn gpu_pane(stats: &Stats, state: &ShellState) -> Option<Pane> {
    let gpu = stats.gpus.first()?;
    let usage = gpu.usage.unwrap_or(0);
    let mut lines = vec![Line {
        values: monitor::shares(&state.monitor.gpu),
        label: "Usage",
        figure: monitor::percent(usage),
    }];
    if let Some(t) = gpu.temp {
        lines.push(Line {
            values: monitor::shares(&state.monitor.gpu_temp),
            label: "Temperature",
            figure: monitor::degrees(t),
        });
    }
    let mut facts = Vec::new();
    if let (Some(used), Some(total)) = (gpu.vram_used, gpu.vram_total) {
        facts.push(("Video memory", of(used, total)));
    }
    facts.extend(gpu.mhz.map(|mhz| ("Clock", format!("{mhz} MHz"))));
    facts.extend(gpu.power.map(|mw| ("Power", watts(mw))));
    Some(Pane {
        title: gpu.name.clone(),
        subtitle: format!("{} · {}", gpu.driver, gpu.card),
        level: Gauge::Gpu.level(i64::from(usage)),
        lines,
        facts,
    })
}

fn network_pane(stats: &Stats, state: &ShellState) -> Pane {
    let down: u64 = stats.networks.iter().map(|n| n.down).sum();
    let up: u64 = stats.networks.iter().map(|n| n.up).sum();
    let mut scaled = monitor::rates(&[&state.monitor.down, &state.monitor.up]).into_iter();
    let names: Vec<&str> = stats.networks.iter().map(|n| n.name.as_str()).collect();
    Pane {
        title: "Network".to_owned(),
        subtitle: names.join(", "),
        level: Level::Calm,
        lines: vec![
            Line {
                values: scaled.next().unwrap_or_default(),
                label: "Down",
                figure: monitor::rate(down),
            },
            Line {
                values: scaled.next().unwrap_or_default(),
                label: "Up",
                figure: monitor::rate(up),
            },
        ],
        facts: vec![
            (
                "Received",
                monitor::bytes(stats.networks.iter().map(|n| n.received).sum()),
            ),
            (
                "Sent",
                monitor::bytes(stats.networks.iter().map(|n| n.sent).sum()),
            ),
        ],
    }
}

fn disk_pane(stats: &Stats, state: &ShellState) -> Option<Pane> {
    let drive = stats.disks.first()?;
    let read: u64 = stats.disks.iter().map(|d| d.read).sum();
    let write: u64 = stats.disks.iter().map(|d| d.write).sum();
    let mut scaled = monitor::rates(&[&state.monitor.read, &state.monitor.write]).into_iter();
    let mut facts = Vec::new();
    let root = monitor::root_filesystem(stats);
    if let Some(fs) = root {
        facts.push(("Space used", of(fs.used, fs.total)));
    }
    facts.push(("Read since boot", monitor::bytes(drive.read_total)));
    facts.push(("Written", monitor::bytes(drive.written_total)));
    let temp = stats
        .sensors
        .iter()
        .find(|s| s.chip == "nvme" && s.kind == triton_services::sysmon::SensorKind::Temperature);
    facts.extend(
        temp.and_then(|t| i32::try_from(t.value).ok())
            .map(|t| ("Temperature", monitor::degrees(t))),
    );
    let level = root.map_or(Level::Calm, |fs| {
        Gauge::Disk.level(i64::from(monitor::tenths(fs.used, fs.total)))
    });
    Some(Pane {
        title: drive.model.clone().unwrap_or_else(|| drive.name.clone()),
        subtitle: format!("{} · {}", monitor::bytes(drive.size), drive.name),
        level,
        lines: vec![
            Line {
                values: scaled.next().unwrap_or_default(),
                label: "Read",
                figure: monitor::rate(read),
            },
            Line {
                values: scaled.next().unwrap_or_default(),
                label: "Write",
                figure: monitor::rate(write),
            },
        ],
        facts,
    })
}

/// Each logical processor's share now, as a row of small bars.
fn threads(stats: &Stats, theme: &Theme) -> Option<Element<ShellMessage>> {
    let list = &stats.cpu.threads;
    if list.is_empty() {
        return None;
    }
    let count = list.len() as f32;
    let width = ((graph_width() - m::THREAD_GAP * (count - 1.0)) / count).max(2.0);
    let track = Rgba::from_color(theme.scheme.surface_container_highest);
    let bars = list.iter().map(|&share| {
        let fill = m::THREADS * f32::from(share.min(1000)) / 1000.0;
        col()
            .w(width)
            .h(m::THREADS)
            .flex_shrink(0.0)
            .rounded(RADII.xs)
            .bg(track)
            .justify_end()
            .clip()
            .child(
                box_()
                    .w_full()
                    .h(fill)
                    .bg(tone(Gauge::Cpu.level(i64::from(share)), theme)),
            )
    });
    Some(row().w_full().gap(m::THREAD_GAP).children(bars))
}

fn pane_view(
    pane: Pane,
    extra: Option<Element<ShellMessage>>,
    theme: &Theme,
) -> Element<ShellMessage> {
    let s = &theme.scheme;
    let strong = Rgba::from_color(s.on_surface);
    let muted = Rgba::from_color(s.on_surface_variant);
    let figures = FontSpec::from(TypeStyle::LABEL_L).tabular();
    let colors = [
        tone(pane.level, theme),
        Rgba::from_color(if pane.level == Level::Calm {
            s.tertiary
        } else {
            s.primary
        }),
    ];
    // What the lines are, and what they read now, beside the name.
    let legend = col()
        .gap(2.0)
        .items_end()
        .children(pane.lines.iter().zip(colors).map(|(line, color)| {
            row()
                .gap(m::LINE_GAP)
                .items_center()
                .child(
                    box_()
                        .size(m::SWATCH, m::SWATCH)
                        .rounded(m::SWATCH / 2.0)
                        .bg(color),
                )
                .child(text(line.label, TypeStyle::BODY_S, muted))
                .child(text(line.figure.clone(), figures.clone(), strong))
        }));
    let heading = row()
        .w_full()
        .gap(m::GAP)
        .items_center()
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .child(text(pane.title, TypeStyle::TITLE_M, strong).truncate())
                .child(text(pane.subtitle, TypeStyle::BODY_S, muted).truncate()),
        )
        .child(legend);
    // The second line goes under the first, so the headline one stays clear.
    let values: Vec<&[f32]> = pane
        .lines
        .iter()
        .rev()
        .map(|l| l.values.as_slice())
        .collect();
    let under: Vec<Rgba> = colors[..pane.lines.len()].iter().rev().copied().collect();
    let chart = chart_card(&values, &under, HISTORY, graph_width(), m::CHART, RADII.md);
    let graph = col()
        .w(graph_width())
        .flex_shrink(0.0)
        .gap(m::LINE_GAP)
        .child(chart)
        .child_opt(extra);
    // The figures in a column beside the graph, as tall as it.
    let facts = col()
        .flex_1()
        .min_w(0.0)
        .justify_between()
        .children(pane.facts.into_iter().map(|(label, value)| {
            row()
                .w_full()
                .gap(m::LINE_GAP)
                .items_center()
                .child(
                    row()
                        .flex_1()
                        .min_w(0.0)
                        .child(text(label, TypeStyle::BODY_S, muted).truncate()),
                )
                .child(text(value, figures.clone(), strong))
        }));
    col()
        .w_full()
        .gap(m::GAP)
        .child(heading)
        .child(row().w_full().gap(m::GAP).child(graph).child(facts))
}

/// How much of the chosen device a program takes, to sort by.
fn weight(device: Device, p: &Process) -> u64 {
    match device {
        Device::Cpu | Device::Network => u64::from(p.cpu),
        Device::Memory => p.memory,
        Device::Gpu => u64::from(p.gpu.unwrap_or(0)),
        Device::Disk => p.read.unwrap_or(0) + p.write.unwrap_or(0),
    }
}

/// The columns, and the device each sorts by.
const COLUMNS: [(&str, Device); 4] = [
    ("CPU", Device::Cpu),
    ("Memory", Device::Memory),
    ("GPU", Device::Gpu),
    ("Disk", Device::Disk),
];

fn cell(p: &Process, device: Device) -> String {
    match device {
        Device::Cpu | Device::Network => monitor::percent(p.cpu),
        Device::Memory => monitor::bytes(p.memory),
        Device::Gpu => p.gpu.map_or_else(|| "—".to_owned(), monitor::percent),
        Device::Disk => match (p.read, p.write) {
            (Some(r), Some(w)) if r + w > 0 => monitor::rate(r + w),
            (Some(_), Some(_)) => "0".to_owned(),
            _ => "—".to_owned(),
        },
    }
}

/// The programs taking the most of the chosen device.
fn programs(stats: &Stats, state: &ShellState) -> Option<Element<ShellMessage>> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let list = state.system.processes.as_ref()?;
    let device = state.stats_device;
    let columns: Vec<_> = COLUMNS
        .into_iter()
        .filter(|(_, d)| *d != Device::Gpu || Device::Gpu.present(stats))
        .collect();
    let mut top: Vec<&Process> = list.iter().collect();
    top.sort_by_key(|p| {
        (
            Reverse(weight(device, p)),
            Reverse(p.cpu),
            Reverse(p.memory),
        )
    });
    let strong = Rgba::from_color(s.on_surface);
    let muted = Rgba::from_color(s.on_surface_variant);
    let lit = Rgba::from_color(s.primary);
    let figures = FontSpec::from(TypeStyle::BODY_S).tabular();
    let sorted_by = if device == Device::Network {
        Device::Cpu
    } else {
        device
    };
    let header = row()
        .h(m::ROW)
        .w_full()
        .px(m::LINE_GAP)
        .items_center()
        .child(
            row()
                .flex_1()
                .child(text("Program", TypeStyle::LABEL_S, muted)),
        )
        .children(columns.iter().map(|&(label, d)| {
            let on = d == sorted_by;
            let color = if on { lit } else { muted };
            let mut cell = row().w(m::COLUMN).gap(2.0).items_center().justify_end();
            if on {
                cell = cell.child(icon(
                    Icon::ArrowDownward,
                    IconStyle::Outlined,
                    SIZE.icon_s * 0.75,
                    color,
                ));
            }
            cell.child(text(label, TypeStyle::LABEL_S, color))
                .on_click(move || ShellMessage::Stats(StatsMsg::Show(d)))
        }));
    let rows = top.into_iter().take(ROWS).map(|p| {
        let pid = p.pid;
        let picked = state.stats_selected == Some(pid);
        let key = NodeKey::named(&format!("stats-proc-{pid}"));
        let bg = if picked {
            Rgba::from_color(s.secondary_container)
        } else {
            Rgba::TRANSPARENT
        };
        let fg = if picked {
            Rgba::from_color(s.on_secondary_container)
        } else {
            strong
        };
        row()
            .id(key)
            .h(m::ROW)
            .w_full()
            .px(m::LINE_GAP)
            .rounded(RADII.sm)
            .bg(bg)
            .hover_bg(if picked {
                bg
            } else {
                strong.with_alpha(STATE_LAYER.hover)
            })
            .items_center()
            .on_click(move || ShellMessage::Stats(StatsMsg::Select(pid)))
            .child(
                row()
                    .flex_1()
                    .min_w(0.0)
                    .gap(m::LINE_GAP)
                    .items_center()
                    .child(text(p.name.clone(), TypeStyle::BODY_M, fg).truncate())
                    .child(text(pid.to_string(), figures.clone(), muted)),
            )
            .children(columns.iter().map(|&(_, d)| {
                let color = if d == sorted_by { fg } else { muted };
                row()
                    .w(m::COLUMN)
                    .justify_end()
                    .child(text(cell(p, d), figures.clone(), color))
            }))
    });
    let rule = box_()
        .w_full()
        .h(1.0)
        .bg(Rgba::from_color(s.outline_variant).with_alpha(0.6));
    Some(
        col()
            .w_full()
            .child(rule)
            .child(row().h(m::LINE_GAP))
            .child(header)
            .children(rows),
    )
}

pub(crate) fn card(state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let muted = Rgba::from_color(theme.scheme.on_surface_variant);
    let mut body = panel(Material::Glass, RADII.panel, theme)
        .id(NodeKey::named("stats-panel"))
        .w(m::WIDTH)
        .p(Edges::all(m::PAD))
        .gap(m::GAP);
    match state.system.stats.as_deref() {
        Some(stats) => {
            let device = if state.stats_device.present(stats) {
                state.stats_device
            } else {
                Device::Cpu
            };
            let pane = match device {
                Device::Cpu => Some(cpu_pane(stats, state)),
                Device::Memory => Some(memory_pane(stats, state)),
                Device::Gpu => gpu_pane(stats, state),
                Device::Network => Some(network_pane(stats, state)),
                Device::Disk => disk_pane(stats, state),
            };
            let extra = (device == Device::Cpu)
                .then(|| threads(stats, theme))
                .flatten();
            body = body
                .child(tiles(stats, state))
                .child_opt(pane.map(|p| pane_view(p, extra, theme)))
                .child_opt(programs(stats, state));
        }
        None => {
            body = body.child(text("Reading…", TypeStyle::BODY_M, muted));
        }
    }
    let picked = state.stats_selected.and_then(|pid| {
        state
            .system
            .processes
            .as_ref()?
            .iter()
            .find(|p| p.pid == pid)
    });
    let mut footer = row().w_full().gap(m::GAP).items_center();
    footer = match picked {
        Some(p) => {
            let pid = p.pid;
            footer
                .child(
                    row().flex_1().min_w(0.0).child(
                        text(
                            format!("{} · {}", p.user, p.command),
                            TypeStyle::BODY_S,
                            muted,
                        )
                        .truncate(),
                    ),
                )
                .child(button(
                    theme,
                    ctx.interaction,
                    ctx.anim,
                    Button {
                        key: NodeKey::named("stats-end"),
                        label: "End process".to_owned(),
                        tone: ButtonTone::Destructive,
                        on_click: Some(Box::new(move || ShellMessage::Stats(StatsMsg::End(pid)))),
                        ..Button::default()
                    },
                ))
        }
        None => {
            let count = state.system.processes.as_ref().map_or(0, Vec::len);
            footer.child(row().flex_1().child(text(
                format!("{count} programs"),
                TypeStyle::BODY_S,
                muted,
            )))
        }
    };
    let open = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("stats-monitor"),
            label: "System monitor".to_owned(),
            tone: ButtonTone::Tonal,
            on_click: Some(Box::new(|| ShellMessage::Stats(StatsMsg::Monitor))),
            ..Button::default()
        },
    );
    let element = body.child(footer.child(open));
    let placement = match &state.stats_button {
        Some((output, center)) if Some(output.as_str()) == state.target_output_name() => {
            Placement::Under {
                center: *center,
                width: m::WIDTH,
            }
        }
        _ => Placement::TopRight,
    };
    Card {
        element,
        hints: Vec::new(),
        placement,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|_: &KeyPress| None),
    }
}
