//! A page for each device, laid out as the Resources app lays them: a
//! heading, its graphs under "Usage" each with what it reads now, and its
//! properties. Drives add how they are wearing (GNOME Disks' SMART data) and
//! their filesystems; the System page is what the machine is, to copy into a
//! bug report.

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as sm;
use triton_design::metric::system_monitor as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, NodeKey, Rgba, ViewContext, box_, col, icon, row, text,
};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, ListFill, ScrollAreaOptions, button, chart_card, list_group,
    scroll_area,
};
use triton_services::sysmon::{Disk, Network, SensorKind};
use triton_services::{DriveHealth, Stats};

use super::{MonitorMsg, Page, send};
use crate::monitor::{self, Gauge, HISTORY, Level};
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// Inside a row of a grouped list.
const ROW_PAD: f32 = 12.0;

fn ink(theme: &Theme) -> (Rgba, Rgba) {
    (
        Rgba::from_color(theme.scheme.on_surface),
        Rgba::from_color(theme.scheme.on_surface_variant),
    )
}

/// Each device keeps one colour, in the sidebar and on its page.
fn hue(page: &Page, theme: &Theme) -> Rgba {
    let s = &theme.scheme;
    Rgba::from_color(match page {
        Page::Memory => s.tertiary,
        Page::Graphics => s.secondary,
        Page::Drive(_) => s.signal_warn,
        Page::Network(_) => s.signal_info,
        Page::Processes | Page::Processor | Page::System => s.primary,
    })
}

fn level_tone(level: Level, theme: &Theme) -> Rgba {
    Rgba::from_color(match level {
        Level::Calm => theme.scheme.primary,
        Level::Warn => theme.scheme.tertiary,
        Level::Danger => theme.scheme.error,
    })
}

fn ghz(mhz: u32) -> String {
    format!("{}.{:02} GHz", mhz / 1000, mhz % 1000 / 10)
}

fn of(used: u64, total: u64) -> String {
    format!(
        "{} of {} · {}",
        monitor::bytes(used),
        monitor::bytes(total),
        monitor::percent(monitor::tenths(used, total))
    )
}

fn disk<'a>(stats: &'a Stats, name: &str) -> Option<&'a Disk> {
    stats.disks.iter().find(|d| d.name == name)
}

fn link<'a>(stats: &'a Stats, name: &str) -> Option<&'a Network> {
    stats.networks.iter().find(|n| n.name == name)
}

fn link_kind(name: &str) -> &'static str {
    if name.starts_with("wl") {
        "Wi-Fi"
    } else if name.starts_with("en") || name.starts_with("eth") {
        "Ethernet"
    } else if name.starts_with("ww") {
        "Mobile broadband"
    } else {
        "Network"
    }
}

/// What the sidebar calls a page.
fn name(page: &Page, state: &ShellState) -> String {
    let stats = state.system.stats.as_deref();
    match page {
        Page::Processes => "Processes".to_owned(),
        Page::Processor => "Processor".to_owned(),
        Page::Memory => "Memory".to_owned(),
        Page::Graphics => "Graphics".to_owned(),
        Page::Drive(name) => stats.and_then(|s| disk(s, name)).map_or_else(
            || name.clone(),
            |d| format!("{} Drive", monitor::bytes(d.size)),
        ),
        Page::Network(name) => link_kind(name).to_owned(),
        Page::System => "System".to_owned(),
    }
}

fn glyph(page: &Page) -> Icon {
    match page {
        Page::Processes => Icon::AccountTree,
        Page::Processor => Icon::DeveloperBoard,
        Page::Memory => Icon::Memory,
        Page::Graphics => Icon::GraphicsCard,
        Page::Drive(_) => Icon::HardDrive,
        Page::Network(name) if name.starts_with("wl") => Icon::Wifi,
        Page::Network(_) => Icon::Lan,
        Page::System => Icon::Info,
    }
}

/// What the sidebar graphs for a page, 0 to 1 (empty for none), and its
/// figure now.
fn glance(page: &Page, state: &ShellState) -> Option<(Vec<f32>, String)> {
    if *page == Page::Processes {
        let count = state.system.processes.as_ref().map(Vec::len)?;
        return Some((Vec::new(), count.to_string()));
    }
    let stats = state.system.stats.as_deref()?;
    let h = &state.monitor;
    Some(match page {
        Page::Processor => (monitor::shares(&h.cpu), monitor::percent(stats.cpu.usage)),
        Page::Memory => (
            monitor::shares(&h.memory),
            monitor::percent(monitor::tenths(stats.memory.used, stats.memory.total)),
        ),
        Page::Graphics => (
            monitor::shares(&h.gpu),
            monitor::percent(stats.gpus.first()?.usage?),
        ),
        Page::Drive(name) => {
            let d = disk(stats, name)?;
            let sum = h
                .drives
                .get(name)
                .map(monitor::Pair::sum)
                .unwrap_or_default();
            let values = monitor::rates(&[&sum]).pop().unwrap_or_default();
            (values, monitor::rate(d.read + d.write))
        }
        Page::Network(name) => {
            let n = link(stats, name)?;
            let sum = h
                .links
                .get(name)
                .map(monitor::Pair::sum)
                .unwrap_or_default();
            let values = monitor::rates(&[&sum]).pop().unwrap_or_default();
            (values, monitor::rate(n.down + n.up))
        }
        Page::Processes | Page::System => return None,
    })
}

fn nav_key(page: &Page) -> String {
    match page {
        Page::Drive(name) => format!("drive-{name}"),
        Page::Network(name) => format!("network-{name}"),
        other => format!("{other:?}").to_lowercase(),
    }
}

/// A page in the sidebar: its name and figure, and for a device its last
/// two minutes under them.
pub(super) fn nav_item(page: &Page, selected: bool, state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let s = &theme.scheme;
    let (fill, fg, sub) = if selected {
        (
            Rgba::from_color(s.secondary_container),
            Rgba::from_color(s.on_secondary_container),
            Rgba::from_color(s.on_secondary_container),
        )
    } else {
        (
            Rgba::from_color(s.surface_container_low),
            Rgba::from_color(s.on_surface),
            Rgba::from_color(s.on_surface_variant),
        )
    };
    let style = if selected {
        IconStyle::Filled
    } else {
        IconStyle::Outlined
    };
    let (values, figure) = glance(page, state).unwrap_or_default();
    let line = row()
        .h(m::NAV)
        .w_full()
        .gap(sm::ROW_GAP)
        .items_center()
        .child(icon(glyph(page), style, SIZE.icon_m, fg))
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(name(page, state), TypeStyle::LABEL_L, fg).truncate()),
        )
        .child(text(
            figure,
            FontSpec::from(TypeStyle::BODY_S).tabular(),
            sub,
        ));
    let width = m::SIDEBAR - 2.0 * sm::PAD_SIDE - 2.0 * sm::ROW_PAD;
    let device = !matches!(page, Page::Processes | Page::System);
    let graph = device.then(|| {
        chart_card(
            &[&values],
            &[hue(page, theme)],
            HISTORY,
            width,
            m::NAV_CHART,
            RADII.sm,
        )
    });
    let bottom = if device { sm::ROW_PAD } else { 0.0 };
    col()
        .id(NodeKey::named(&format!("monitor-nav-{}", nav_key(page))))
        .w_full()
        .flex_shrink(0.0)
        .p(Edges::new(0.0, sm::ROW_PAD, bottom, sm::ROW_PAD))
        .rounded(RADII.lg)
        .bg(fill)
        .hover_bg(fill.over(fg, STATE_LAYER.hover))
        .press_bg(fill.over(fg, STATE_LAYER.press))
        .on_click(send(MonitorMsg::Show(page.clone())))
        .child(line)
        .child_opt(graph)
}

/// A titled run of rows, as Settings groups them.
fn section(title: &str, body: Element<ShellMessage>, theme: &Theme) -> Element<ShellMessage> {
    col()
        .w_full()
        .gap(sm::HEADING_GAP)
        .child(row().px(sm::ROW_PAD).child(text(
            title.to_owned(),
            TypeStyle::LABEL_L,
            Rgba::from_color(theme.scheme.primary),
        )))
        .child(body)
}

/// A graph across the row, with what it is and what it reads now under it.
fn graph_row(
    values: &[f32],
    color: Rgba,
    label: &str,
    figure: String,
    width: f32,
    theme: &Theme,
) -> Element<ShellMessage> {
    let (strong, muted) = ink(theme);
    let inner = width - 2.0 * ROW_PAD;
    col()
        .w(width)
        .p(Edges::all(ROW_PAD))
        .gap(m::SMALL_GAP)
        .child(chart_card(
            &[values],
            &[color],
            HISTORY,
            inner,
            m::CHART,
            RADII.md,
        ))
        .child(
            col()
                .child(text(label.to_owned(), TypeStyle::BODY_S, muted))
                .child(text(
                    figure,
                    FontSpec::from(TypeStyle::BODY_L).tabular(),
                    strong,
                )),
        )
}

fn group(rows: Vec<Element<ShellMessage>>, theme: &Theme) -> Element<ShellMessage> {
    list_group(ListFill::Container, theme, rows)
}

/// Properties two to a row, label over value.
fn properties(facts: Vec<(&str, String)>, width: f32, theme: &Theme) -> Element<ShellMessage> {
    let (strong, muted) = ink(theme);
    let cell = (width - 2.0 * ROW_PAD) / 2.0;
    let rows: Vec<Element<ShellMessage>> = facts
        .chunks(2)
        .map(|pair| {
            row()
                .w(width)
                .px(ROW_PAD)
                .py(m::SMALL_GAP)
                .children(pair.iter().map(|(label, value)| {
                    col()
                        .w(cell)
                        .flex_shrink(0.0)
                        .p(Edges::new(0.0, m::SMALL_GAP, 0.0, 0.0))
                        .child(text((*label).to_owned(), TypeStyle::BODY_S, muted))
                        .child(text(value.clone(), TypeStyle::BODY_L, strong).truncate())
                }))
        })
        .collect();
    group(rows, theme)
}

fn heading(title: String, subtitle: String, theme: &Theme) -> Element<ShellMessage> {
    let (strong, muted) = ink(theme);
    col()
        .flex_1()
        .min_w(0.0)
        .px(sm::ROW_PAD)
        .child(text(title, TypeStyle::TITLE_L, strong).truncate())
        .child(text(subtitle, TypeStyle::BODY_M, muted).truncate())
}

/// Each logical processor's last two minutes, small, in a grid.
fn threads(state: &ShellState, width: f32) -> Option<Element<ShellMessage>> {
    let lists = &state.monitor.threads;
    if lists.is_empty() {
        return None;
    }
    let theme = &state.theme;
    let (strong, muted) = ink(theme);
    let gap = m::SMALL_GAP;
    let per_row = ((width + gap) / (m::THREAD_CELL + gap)).floor().max(1.0) as usize;
    let cell = (width - gap * (per_row as f32 - 1.0)) / per_row as f32;
    let color = hue(&Page::Processor, theme);
    let cards: Vec<Element<ShellMessage>> = lists
        .iter()
        .enumerate()
        .map(|(i, list)| {
            let now = list.back().copied().unwrap_or(0);
            col()
                .w(cell)
                .flex_shrink(0.0)
                .p(Edges::all(ROW_PAD))
                .gap(6.0)
                .rounded(RADII.lg)
                .bg(Rgba::from_color(theme.scheme.surface_container))
                .child(chart_card(
                    &[&monitor::shares(list)],
                    &[color],
                    HISTORY,
                    cell - 2.0 * ROW_PAD,
                    m::THREAD_CHART,
                    RADII.sm,
                ))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(text(format!("CPU {}", i + 1), TypeStyle::BODY_S, muted))
                        .child(text(
                            monitor::percent(now),
                            FontSpec::from(TypeStyle::LABEL_L).tabular(),
                            strong,
                        )),
                )
        })
        .collect();
    let mut rows = Vec::new();
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        rows.push(
            row()
                .w(width)
                .gap(gap)
                .children(cards.by_ref().take(per_row)),
        );
    }
    Some(col().w(width).gap(gap).children(rows))
}

fn processor(stats: &Stats, state: &ShellState, width: f32) -> Vec<Element<ShellMessage>> {
    let theme = &state.theme;
    let cpu = &stats.cpu;
    let h = &state.monitor;
    let mut usage = vec![graph_row(
        &monitor::shares(&h.cpu),
        hue(&Page::Processor, theme),
        "Usage",
        format!("{} · {}", monitor::percent(cpu.usage), ghz(cpu.mhz)),
        width,
        theme,
    )];
    if let Some(t) = cpu.temp {
        usage.push(graph_row(
            &monitor::shares(&h.cpu_temp),
            level_tone(Gauge::CpuTemp.level(i64::from(t)), theme),
            "Temperature",
            monitor::degrees(t),
            width,
            theme,
        ));
    }
    let load = |l: u32| format!("{}.{:02}", l / 100, l % 100);
    let mut facts = vec![
        ("Cores", cpu.cores.to_string()),
        ("Threads", cpu.threads.len().to_string()),
        ("Clock", ghz(cpu.mhz)),
    ];
    if cpu.max_mhz > 0 {
        facts.push(("Fastest", ghz(cpu.max_mhz)));
    }
    facts.extend(cpu.governor.clone().map(|g| ("Governor", g)));
    facts.push((
        "Load",
        format!(
            "{} · {} · {}",
            load(stats.load[0]),
            load(stats.load[1]),
            load(stats.load[2])
        ),
    ));
    facts.push(("Tasks", stats.tasks.to_string()));
    facts.push(("Up", monitor::duration(stats.uptime)));
    let mut out = vec![
        heading(cpu.model.clone(), "Processor".to_owned(), theme),
        section("Usage", group(usage, theme), theme),
    ];
    if let Some(grid) = threads(state, width) {
        out.push(section("Logical processors", grid, theme));
    }
    out.push(section(
        "Properties",
        properties(facts, width, theme),
        theme,
    ));
    out
}

fn memory(stats: &Stats, state: &ShellState, width: f32) -> Vec<Element<ShellMessage>> {
    let theme = &state.theme;
    let mem = &stats.memory;
    let h = &state.monitor;
    let color = hue(&Page::Memory, theme);
    let mut usage = vec![graph_row(
        &monitor::shares(&h.memory),
        color,
        "Memory",
        of(mem.used, mem.total),
        width,
        theme,
    )];
    if mem.swap_total > 0 {
        usage.push(graph_row(
            &monitor::shares(&h.swap),
            color,
            "Swap",
            of(mem.swap_used, mem.swap_total),
            width,
            theme,
        ));
    }
    let facts = vec![
        ("Installed", monitor::bytes(mem.total)),
        ("Available", monitor::bytes(mem.available)),
        ("Cached", monitor::bytes(mem.cached + mem.buffers)),
        ("Shared", monitor::bytes(mem.shared)),
    ];
    vec![
        heading(
            "Memory".to_owned(),
            format!("{} installed", monitor::bytes(mem.total)),
            theme,
        ),
        section("Usage", group(usage, theme), theme),
        section("Properties", properties(facts, width, theme), theme),
    ]
}

fn graphics(stats: &Stats, state: &ShellState, width: f32) -> Vec<Element<ShellMessage>> {
    let theme = &state.theme;
    let Some(gpu) = stats.gpus.first() else {
        return Vec::new();
    };
    let h = &state.monitor;
    let mut usage = vec![graph_row(
        &monitor::shares(&h.gpu),
        hue(&Page::Graphics, theme),
        "Usage",
        monitor::percent(gpu.usage.unwrap_or(0)),
        width,
        theme,
    )];
    if let Some(t) = gpu.temp {
        usage.push(graph_row(
            &monitor::shares(&h.gpu_temp),
            level_tone(Gauge::GpuTemp.level(i64::from(t)), theme),
            "Temperature",
            monitor::degrees(t),
            width,
            theme,
        ));
    }
    let mut facts = vec![("Driver", gpu.driver.clone()), ("Card", gpu.card.clone())];
    if let (Some(used), Some(total)) = (gpu.vram_used, gpu.vram_total) {
        facts.push(("Video memory", of(used, total)));
    }
    facts.extend(gpu.mhz.map(|mhz| ("Clock", format!("{mhz} MHz"))));
    facts.extend(
        gpu.power
            .map(|mw| ("Power", format!("{}.{} W", mw / 1000, mw % 1000 / 100))),
    );
    vec![
        heading(gpu.name.clone(), "Graphics".to_owned(), theme),
        section("Usage", group(usage, theme), theme),
        section("Properties", properties(facts, width, theme), theme),
    ]
}

/// How a drive is doing, in a word and a level.
fn verdict(health: &DriveHealth) -> (String, Level) {
    if let Some(first) = health.warnings.first() {
        return (first.clone(), Level::Danger);
    }
    let worn = health.used.unwrap_or(0);
    let spare = health.spare.unwrap_or(100);
    if worn >= 90 || spare < 10 {
        ("Wearing out".to_owned(), Level::Warn)
    } else {
        ("Healthy".to_owned(), Level::Calm)
    }
}

/// A share as a thin bar.
fn meter(share: u16, width: f32, color: Rgba, theme: &Theme) -> Element<ShellMessage> {
    box_()
        .w(width)
        .h(m::BAR)
        .flex_shrink(0.0)
        .rounded(m::BAR / 2.0)
        .bg(Rgba::from_color(theme.scheme.surface_container_highest))
        .clip()
        .child(
            box_()
                .h_full()
                .w(width * f32::from(share.min(1000)) / 1000.0)
                .rounded(m::BAR / 2.0)
                .bg(color),
        )
}

fn health_rows(health: &DriveHealth, width: f32, theme: &Theme) -> Element<ShellMessage> {
    let (strong, muted) = ink(theme);
    let s = &theme.scheme;
    let inner = width - 2.0 * ROW_PAD;
    let (word, level) = verdict(health);
    let (bg, fg, mark) = match level {
        Level::Calm => (
            s.primary_container,
            s.on_primary_container,
            Icon::CheckCircle,
        ),
        Level::Warn => (s.tertiary_container, s.on_tertiary_container, Icon::Warning),
        Level::Danger => (s.error_container, s.on_error_container, Icon::Error),
    };
    let fg = Rgba::from_color(fg);
    let badge = row()
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .rounded(14.0)
        .bg(Rgba::from_color(bg))
        .child(icon(mark, IconStyle::Filled, SIZE.icon_s, fg))
        .child(text(word, TypeStyle::LABEL_L, fg));
    let used = health
        .used
        .map_or_else(|| "—".to_owned(), |u| format!("{u}%"));
    let mut top = col()
        .w(width)
        .p(Edges::all(ROW_PAD))
        .gap(m::SMALL_GAP)
        .child(
            row()
                .w(inner)
                .items_center()
                .gap(m::GAP)
                .child(
                    col()
                        .flex_1()
                        .min_w(0.0)
                        .child(text("Life used", TypeStyle::BODY_S, muted))
                        .child(text(
                            used,
                            FontSpec::from(TypeStyle::BODY_L).tabular(),
                            strong,
                        )),
                )
                .child(badge),
        );
    if let Some(used) = health.used {
        let share = u16::from(used.min(100)) * 10;
        top = top.child(meter(share, inner, level_tone(level, theme), theme));
    }
    let mut facts = Vec::new();
    facts.extend(health.temp.map(|t| ("Temperature", monitor::degrees(t))));
    facts.extend(
        health
            .power_on_hours
            .map(|hours| ("Powered on", monitor::duration(hours * 3600))),
    );
    facts.extend(health.spare.map(|n| ("Spare blocks", format!("{n}%"))));
    facts.extend(health.media_errors.map(|n| ("Media errors", n.to_string())));
    facts.extend(health.power_cycles.map(|n| ("Power cycles", n.to_string())));
    facts.extend(
        health
            .unsafe_shutdowns
            .map(|n| ("Unsafe shutdowns", n.to_string())),
    );
    col()
        .w(width)
        .gap(sm::HEADING_GAP / 2.0)
        .child(group(vec![top], theme))
        .child(properties(facts, width, theme))
}

fn filesystem_rows(
    stats: &Stats,
    name: &str,
    width: f32,
    theme: &Theme,
) -> Option<Element<ShellMessage>> {
    let (strong, muted) = ink(theme);
    let inner = width - 2.0 * ROW_PAD;
    let device = format!("/dev/{name}");
    let rows: Vec<Element<ShellMessage>> = stats
        .filesystems
        .iter()
        .filter(|fs| fs.device.starts_with(&device))
        .map(|fs| {
            let share = monitor::tenths(fs.used, fs.total);
            let color = level_tone(Gauge::Disk.level(i64::from(share)), theme);
            col()
                .w(width)
                .p(Edges::all(ROW_PAD))
                .gap(6.0)
                .child(
                    row()
                        .w(inner)
                        .gap(m::SMALL_GAP)
                        .items_center()
                        .child(text(fs.mount.clone(), TypeStyle::BODY_L, strong))
                        .child(
                            row().flex_1().min_w(0.0).child(
                                text(
                                    format!("{} · {}", fs.device, fs.kind),
                                    TypeStyle::BODY_S,
                                    muted,
                                )
                                .truncate(),
                            ),
                        )
                        .child(text(
                            of(fs.used, fs.total),
                            FontSpec::from(TypeStyle::BODY_S).tabular(),
                            muted,
                        )),
                )
                .child(meter(share, inner, color, theme))
        })
        .collect();
    (!rows.is_empty()).then(|| group(rows, theme))
}

/// Two rates of one device, each its own graph on a shared scale.
fn pair_rows(
    pair: Option<&monitor::Pair>,
    now: [(&str, u64); 2],
    color: Rgba,
    width: f32,
    theme: &Theme,
) -> Element<ShellMessage> {
    let pair = pair.cloned().unwrap_or_default();
    let scaled = monitor::rates(&[&pair.a, &pair.b]);
    let rows = scaled
        .iter()
        .zip(now)
        .map(|(values, (label, rate))| {
            graph_row(values, color, label, monitor::rate(rate), width, theme)
        })
        .collect();
    group(rows, theme)
}

fn drive(name: &str, stats: &Stats, state: &ShellState, width: f32) -> Vec<Element<ShellMessage>> {
    let theme = &state.theme;
    let Some(d) = disk(stats, name) else {
        return Vec::new();
    };
    let health = state
        .system
        .drive_health
        .iter()
        .flatten()
        .find(|h| h.name == d.name);
    let model = d
        .model
        .clone()
        .or_else(|| health.and_then(|h| h.model.clone()))
        .unwrap_or_else(|| d.name.clone());
    let usage = pair_rows(
        state.monitor.drives.get(name),
        [("Reading", d.read), ("Writing", d.write)],
        hue(&Page::Drive(String::new()), theme),
        width,
        theme,
    );
    let mut subtitle = format!("Drive · {} · {}", monitor::bytes(d.size), d.name);
    if d.removable {
        subtitle.push_str(" · removable");
    }
    let mut out = vec![
        heading(model, subtitle, theme),
        section("Usage", usage, theme),
    ];
    if let Some(h) = health {
        out.push(section("Health", health_rows(h, width, theme), theme));
    }
    if let Some(rows) = filesystem_rows(stats, name, width, theme) {
        out.push(section("Filesystems", rows, theme));
    }
    let facts = vec![
        ("Read since boot", monitor::bytes(d.read_total)),
        ("Written since boot", monitor::bytes(d.written_total)),
    ];
    out.push(section(
        "Properties",
        properties(facts, width, theme),
        theme,
    ));
    out
}

fn network(
    name: &str,
    stats: &Stats,
    state: &ShellState,
    width: f32,
) -> Vec<Element<ShellMessage>> {
    let theme = &state.theme;
    let Some(n) = link(stats, name) else {
        return Vec::new();
    };
    let usage = pair_rows(
        state.monitor.links.get(name),
        [("Receiving", n.down), ("Sending", n.up)],
        hue(&Page::Network(String::new()), theme),
        width,
        theme,
    );
    let facts = vec![
        ("Received", monitor::bytes(n.received)),
        ("Sent", monitor::bytes(n.sent)),
    ];
    vec![
        heading(
            link_kind(name).to_owned(),
            format!("Network interface · {name}"),
            theme,
        ),
        section("Usage", usage, theme),
        section("Properties", properties(facts, width, theme), theme),
    ]
}

/// What the machine is, as lines to read and to copy.
pub(crate) fn report(state: &ShellState) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(host) = &state.system.host {
        out.push(("Name", host.name.clone()));
        if host.hostname != host.name {
            out.push(("Hostname", host.hostname.clone()));
        }
        out.extend(host.model.clone().map(|m| ("Model", m)));
        out.extend(host.system.clone().map(|s| ("System", s)));
        out.extend(host.kernel.clone().map(|k| ("Kernel", k)));
        out.extend(host.firmware.clone().map(|f| ("Firmware", f)));
    }
    if let Some(stats) = state.system.stats.as_deref() {
        let cpu = &stats.cpu;
        out.push((
            "Processor",
            format!(
                "{} ({} cores, {} threads)",
                cpu.model,
                cpu.cores,
                cpu.threads.len()
            ),
        ));
        out.push(("Memory", monitor::bytes(stats.memory.total)));
        if stats.memory.swap_total > 0 {
            out.push(("Swap", monitor::bytes(stats.memory.swap_total)));
        }
        for gpu in &stats.gpus {
            let mut line = format!("{} ({})", gpu.name, gpu.driver);
            if let Some(vram) = gpu.vram_total {
                line.push_str(&format!(", {}", monitor::bytes(vram)));
            }
            out.push(("Graphics", line));
        }
        for disk in stats.disks.iter().filter(|d| !d.removable) {
            let name = disk.model.clone().unwrap_or_else(|| disk.name.clone());
            out.push(("Drive", format!("{name}, {}", monitor::bytes(disk.size))));
        }
        out.push(("Up", monitor::duration(stats.uptime)));
    }
    out
}

fn sensor_value(kind: SensorKind, value: i64) -> String {
    match kind {
        SensorKind::Temperature => monitor::degrees(i32::try_from(value).unwrap_or(0)),
        SensorKind::Fan => format!("{value} rpm"),
        SensorKind::Power => format!("{}.{} W", value / 1000, value % 1000 / 100),
    }
}

fn system(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Vec<Element<ShellMessage>> {
    let theme = &state.theme;
    let (strong, muted) = ink(theme);
    let lines = report(state);
    if lines.is_empty() {
        return Vec::new();
    }
    let copy: String = lines
        .iter()
        .map(|(label, value)| format!("{label}: {value}\n"))
        .collect();
    let title = state
        .system
        .host
        .as_ref()
        .map_or_else(|| "This computer".to_owned(), |h| h.name.clone());
    let head = row()
        .w(width)
        .items_center()
        .child(heading(
            title,
            "What this computer is, to paste into a bug report".to_owned(),
            theme,
        ))
        .child(button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("monitor-copy-report"),
                label: "Copy".to_owned(),
                lead_icon: Some(Icon::ContentCopy),
                tone: ButtonTone::Tonal,
                size: ButtonSize::S,
                on_click: Some(Box::new(send(MonitorMsg::Copy(copy)))),
                ..Button::default()
            },
        ));
    let rows = lines
        .into_iter()
        .map(|(label, value)| {
            row()
                .w(width)
                .px(ROW_PAD)
                .py(m::SMALL_GAP + 2.0)
                .gap(m::GAP)
                .child(row().w(m::LABEL).flex_shrink(0.0).child(text(
                    label,
                    TypeStyle::BODY_M,
                    muted,
                )))
                .child(
                    row()
                        .flex_1()
                        .min_w(0.0)
                        .child(text(value, TypeStyle::BODY_M, strong).truncate()),
                )
        })
        .collect();
    let mut out = vec![head, section("Properties", group(rows, theme), theme)];
    let sensors: Vec<(&str, String)> = state
        .system
        .stats
        .iter()
        .flat_map(|s| s.sensors.iter())
        .map(|s| (s.label.as_str(), sensor_value(s.kind, s.value)))
        .collect();
    if !sensors.is_empty() {
        out.push(section("Sensors", properties(sensors, width, theme), theme));
    }
    out
}

/// A device's page, or the System page.
pub(super) fn device(
    page: &Page,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let items = match (page, state.system.stats.as_deref()) {
        (Page::System, _) => system(state, width, ctx),
        (Page::Processor, Some(stats)) => processor(stats, state, width),
        (Page::Memory, Some(stats)) => memory(stats, state, width),
        (Page::Graphics, Some(stats)) => graphics(stats, state, width),
        (Page::Drive(name), Some(stats)) => drive(name, stats, state, width),
        (Page::Network(name), Some(stats)) => network(name, stats, state, width),
        (Page::Processes, _) | (_, None) => Vec::new(),
    };
    if items.is_empty() {
        let (_, muted) = ink(theme);
        return col()
            .w_full()
            .h(height)
            .items_center()
            .justify_center()
            .child(text("Reading…", TypeStyle::BODY_M, muted));
    }
    scroll_area(
        NodeKey::named("monitor-page"),
        height,
        ScrollAreaOptions {
            gap: m::SECTION_GAP,
            bleed: m::PAD,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        items,
    )
}
