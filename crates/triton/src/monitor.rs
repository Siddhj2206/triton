//! What the shell makes of the system monitor's readings: a short history
//! for the graphs, readable units, and when a reading is worth a warning
//! colour (dux-shell's `SysmonCatalog` thresholds).

use std::collections::{BTreeMap, VecDeque};

use triton_design::icon::Icon;
use triton_services::Stats;

use crate::state::BarStats;

/// Readings kept: two minutes at one every two seconds.
pub const HISTORY: usize = 60;

/// The last [`HISTORY`] readings of what the graphs draw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    /// Tenths of a percent.
    pub cpu: VecDeque<u16>,
    pub memory: VecDeque<u16>,
    pub swap: VecDeque<u16>,
    pub gpu: VecDeque<u16>,
    /// Tenths of a degree, 0 to 100 degrees.
    pub cpu_temp: VecDeque<u16>,
    pub gpu_temp: VecDeque<u16>,
    /// Bytes a second.
    pub down: VecDeque<u64>,
    pub up: VecDeque<u64>,
    pub read: VecDeque<u64>,
    pub write: VecDeque<u64>,
    /// Each logical processor's share, as [`Self::cpu`].
    pub threads: Vec<VecDeque<u16>>,
    /// Each drive's reading and writing, by kernel name.
    pub drives: BTreeMap<String, Pair>,
    /// Each network interface's receiving and sending, by name.
    pub links: BTreeMap<String, Pair>,
}

/// Two rates read together: in and out, read and written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pair {
    pub a: VecDeque<u64>,
    pub b: VecDeque<u64>,
}

impl Pair {
    fn record(&mut self, a: u64, b: u64) {
        push(&mut self.a, a);
        push(&mut self.b, b);
    }

    /// Both together, for a small graph.
    pub fn sum(&self) -> VecDeque<u64> {
        self.a.iter().zip(&self.b).map(|(a, b)| a + b).collect()
    }
}

fn push<T>(list: &mut VecDeque<T>, value: T) {
    if list.len() == HISTORY {
        list.pop_front();
    }
    list.push_back(value);
}

/// `part` of `whole`, in tenths of a percent.
pub fn tenths(part: u64, whole: u64) -> u16 {
    if whole == 0 {
        return 0;
    }
    u16::try_from((part.saturating_mul(1000) / whole).min(1000)).unwrap_or(1000)
}

impl History {
    pub fn record(&mut self, stats: &Stats) {
        let m = &stats.memory;
        push(&mut self.cpu, stats.cpu.usage);
        push(&mut self.memory, tenths(m.used, m.total));
        push(&mut self.swap, tenths(m.swap_used, m.swap_total));
        push(
            &mut self.gpu,
            stats.gpus.first().and_then(|g| g.usage).unwrap_or(0),
        );
        let degrees = |t: Option<i32>| u16::try_from(t.unwrap_or(0).clamp(0, 1000)).unwrap_or(0);
        push(&mut self.cpu_temp, degrees(stats.cpu.temp));
        push(
            &mut self.gpu_temp,
            degrees(stats.gpus.first().and_then(|g| g.temp)),
        );
        push(&mut self.down, stats.networks.iter().map(|n| n.down).sum());
        push(&mut self.up, stats.networks.iter().map(|n| n.up).sum());
        push(&mut self.read, stats.disks.iter().map(|d| d.read).sum());
        push(&mut self.write, stats.disks.iter().map(|d| d.write).sum());
        self.threads
            .resize_with(stats.cpu.threads.len(), VecDeque::new);
        for (list, &share) in self.threads.iter_mut().zip(&stats.cpu.threads) {
            push(list, share);
        }
        self.drives
            .retain(|name, _| stats.disks.iter().any(|d| &d.name == name));
        for d in &stats.disks {
            self.drives
                .entry(d.name.clone())
                .or_default()
                .record(d.read, d.write);
        }
        self.links
            .retain(|name, _| stats.networks.iter().any(|n| &n.name == name));
        for n in &stats.networks {
            self.links
                .entry(n.name.clone())
                .or_default()
                .record(n.down, n.up);
        }
    }
}

/// What the bar's readings and the popout under them are about. The popout
/// draws the chosen one's graph and sorts its programs by it, as dux-shell's
/// does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Device {
    #[default]
    Cpu,
    Memory,
    Gpu,
    Network,
    Disk,
}

impl Device {
    pub const ALL: [Self; 5] = [
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::Disk,
        Self::Network,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Cpu => "Processor",
            Self::Memory => "Memory",
            Self::Gpu => "Graphics",
            Self::Network => "Network",
            Self::Disk => "Disk",
        }
    }

    /// Its name where room is short.
    pub const fn short(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            other => other.name(),
        }
    }

    pub const fn icon(self) -> Icon {
        match self {
            Self::Cpu => Icon::DeveloperBoard,
            Self::Memory => Icon::Memory,
            Self::Gpu => Icon::GraphicsCard,
            Self::Network => Icon::Wifi,
            Self::Disk => Icon::HardDrive,
        }
    }

    /// Whether the machine has one to show.
    pub fn present(self, stats: &Stats) -> bool {
        match self {
            Self::Cpu | Self::Memory => true,
            Self::Gpu => stats.gpus.first().is_some_and(|g| g.usage.is_some()),
            Self::Network => !stats.networks.is_empty(),
            Self::Disk => !stats.disks.is_empty(),
        }
    }
}

/// Which way a rate goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrow {
    Down,
    Up,
}

/// One figure in a bar reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figure {
    pub glyph: Icon,
    pub arrow: Option<Arrow>,
    /// "—" before the first reading.
    pub text: String,
    /// The widest the text gets, so the pill keeps its width.
    pub widest: &'static str,
    pub level: Level,
}

const PERCENT: &str = "100%";
const DEGREES: &str = "100°";
const RATE: &str = "999 KB/s";

fn figure(glyph: Icon, widest: &'static str, value: Option<(String, Level)>) -> Figure {
    let (text, level) = value.unwrap_or_else(|| ("—".to_owned(), Level::Calm));
    Figure {
        glyph,
        arrow: None,
        text,
        widest,
        level,
    }
}

fn share(tenths: u16, gauge: Gauge) -> (String, Level) {
    (percent(tenths), gauge.level(i64::from(tenths)))
}

/// The bar's readings, each its own pill: what it is about and its figures.
pub fn bar_readings(shown: BarStats, stats: Option<&Stats>) -> Vec<(Device, Vec<Figure>)> {
    let mut out = Vec::new();
    if shown.cpu || shown.cpu_temp {
        let mut figures = Vec::new();
        if shown.cpu {
            let usage = stats.map(|s| share(s.cpu.usage, Gauge::Cpu));
            figures.push(figure(Icon::DeveloperBoard, PERCENT, usage));
        }
        if shown.cpu_temp {
            let temp = stats
                .and_then(|s| s.cpu.temp)
                .map(|t| (degrees(t), Gauge::CpuTemp.level(i64::from(t))));
            figures.push(figure(Icon::Thermostat, DEGREES, temp));
        }
        out.push((Device::Cpu, figures));
    }
    if shown.memory {
        let used = stats.map(|s| share(tenths(s.memory.used, s.memory.total), Gauge::Memory));
        out.push((Device::Memory, vec![figure(Icon::Memory, PERCENT, used)]));
    }
    if shown.gpu && stats.is_none_or(|s| Device::Gpu.present(s)) {
        let gpu = stats.and_then(|s| s.gpus.first());
        let mut figures = vec![figure(
            Icon::GraphicsCard,
            PERCENT,
            gpu.and_then(|g| g.usage).map(|u| share(u, Gauge::Gpu)),
        )];
        if let Some(t) = gpu.and_then(|g| g.temp) {
            figures.push(figure(
                Icon::Thermostat,
                DEGREES,
                Some((degrees(t), Gauge::GpuTemp.level(i64::from(t)))),
            ));
        }
        out.push((Device::Gpu, figures));
    }
    if shown.network {
        let total = |f: fn(&triton_services::sysmon::Network) -> u64| {
            stats.map(|s| (rate(s.networks.iter().map(f).sum()), Level::Calm))
        };
        let mut down = figure(Icon::ArrowDownward, RATE, total(|n| n.down));
        down.arrow = Some(Arrow::Down);
        let mut up = figure(Icon::ArrowUpward, RATE, total(|n| n.up));
        up.arrow = Some(Arrow::Up);
        out.push((Device::Network, vec![down, up]));
    }
    if shown.disk {
        let full = stats
            .and_then(|s| root_filesystem(s))
            .map(|fs| share(tenths(fs.used, fs.total), Gauge::Disk));
        out.push((Device::Disk, vec![figure(Icon::HardDrive, PERCENT, full)]));
    }
    out
}

/// The filesystem `/` is on, else the first.
pub fn root_filesystem(stats: &Stats) -> Option<&triton_services::sysmon::Filesystem> {
    stats
        .filesystems
        .iter()
        .find(|fs| fs.mount == "/")
        .or_else(|| stats.filesystems.first())
}

/// Shares as 0 to 1, for a chart.
pub fn shares(list: &VecDeque<u16>) -> Vec<f32> {
    list.iter().map(|&v| f32::from(v) / 1000.0).collect()
}

/// Rates as 0 to 1 of the highest of them, for a chart.
pub fn rates(lists: &[&VecDeque<u64>]) -> Vec<Vec<f32>> {
    let top = lists
        .iter()
        .flat_map(|l| l.iter())
        .copied()
        .max()
        .unwrap_or(0)
        .max(1024);
    lists
        .iter()
        .map(|l| l.iter().map(|&v| v as f32 / top as f32).collect())
        .collect()
}

/// How alarming a reading is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Calm,
    Warn,
    Danger,
}

/// Where a reading turns: busy and full shares, and temperatures.
#[derive(Debug, Clone, Copy)]
pub enum Gauge {
    Cpu,
    CpuTemp,
    Memory,
    Swap,
    Gpu,
    GpuTemp,
    Vram,
    Disk,
}

impl Gauge {
    /// The warning and danger points, in percent or degrees.
    const fn limits(self) -> (u32, u32) {
        match self {
            Self::Cpu => (60, 80),
            Self::CpuTemp => (69, 85),
            Self::Memory | Self::Disk => (75, 90),
            Self::Swap => (50, 80),
            Self::Gpu => (70, 90),
            Self::GpuTemp => (65, 80),
            Self::Vram => (80, 92),
        }
    }

    /// The level of `tenths` (of a percent, or of a degree).
    pub fn level(self, tenths: i64) -> Level {
        let (warn, danger) = self.limits();
        let whole = tenths / 10;
        if whole >= i64::from(danger) {
            Level::Danger
        } else if whole >= i64::from(warn) {
            Level::Warn
        } else {
            Level::Calm
        }
    }
}

/// A share as people read it: "18%", or "4.5%" when small.
pub fn percent(tenths: u16) -> String {
    if tenths < 100 {
        format!("{}.{}%", tenths / 10, tenths % 10)
    } else {
        format!("{}%", (tenths + 5) / 10)
    }
}

pub fn degrees(tenths: i32) -> String {
    format!("{}°", (tenths + 5).div_euclid(10))
}

/// Bytes as people read them, in powers of 1024 as GNOME shows memory.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else if value >= 100.0 || unit < 2 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn rate(n: u64) -> String {
    format!("{}/s", bytes(n))
}

/// A span of seconds: "3 h 25 min", "12 min", "40 s".
pub fn duration(secs: u64) -> String {
    let (days, hours, minutes) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    if days > 0 {
        format!("{days} d {hours} h")
    } else if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min")
    } else {
        format!("{secs} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_are_written_as_people_say_them() {
        assert_eq!(percent(186), "19%");
        assert_eq!(percent(45), "4.5%");
        assert_eq!(degrees(587), "59°");
        assert_eq!(bytes(1310 * 1024 * 1024), "1.3 GB");
        assert_eq!(bytes(300 * 1024), "300 KB");
        assert_eq!(bytes(512), "512 B");
        assert_eq!(rate(1_400_000), "1.3 MB/s");
        assert_eq!(duration(3 * 3600 + 25 * 60), "3 h 25 min");
    }

    #[test]
    fn readings_warn_past_their_limits() {
        assert_eq!(Gauge::Cpu.level(590), Level::Calm);
        assert_eq!(Gauge::Cpu.level(600), Level::Warn);
        assert_eq!(Gauge::CpuTemp.level(860), Level::Danger);
    }

    #[test]
    fn each_shown_reading_is_its_own_pill() {
        let stats = triton_services::fake::stats();
        let shown = BarStats {
            cpu_temp: true,
            network: true,
            ..BarStats::default()
        };
        let readings = bar_readings(shown, Some(&stats));
        let devices: Vec<Device> = readings.iter().map(|r| r.0).collect();
        assert_eq!(devices, [Device::Cpu, Device::Memory, Device::Network]);
        assert_eq!(readings[0].1.len(), 2, "usage and temperature");
        assert_eq!(readings[2].1[0].arrow, Some(Arrow::Down));
        let waiting = bar_readings(shown, None);
        assert!(waiting.iter().all(|(_, f)| f.iter().all(|f| f.text == "—")));
    }

    #[test]
    fn the_history_keeps_two_minutes() {
        let mut history = History::default();
        let stats = triton_services::fake::stats();
        for _ in 0..HISTORY + 5 {
            history.record(&stats);
        }
        assert_eq!(history.cpu.len(), HISTORY);
        assert_eq!(history.memory.back(), Some(&562));
    }
}
