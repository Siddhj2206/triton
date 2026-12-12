//! The system monitor: how busy the machine is (processors, memory, graphics,
//! drives, network, sensors) and what runs on it, read from `/proc` and
//! `/sys` every few seconds while something shows it. Shares follow GNOME
//! System Monitor: a process's processor share is of the whole machine, its
//! memory is what it holds of its own.
//!
//! Ending a process sends it a signal; another user's goes through `pkexec`,
//! as dux-shell does.

mod gpu;
mod health;
pub(crate) mod procs;
mod sensors;
mod system;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;
use tracing::{debug, warn};

use crate::model::{Event, Failure};
use crate::runtime::Sink;
use crate::{Command, Update};

pub use procs::users;

/// How often the machine is read while watched.
pub const EVERY: Duration = Duration::from_secs(2);

/// A share, in tenths of a percent (0 to 1000).
pub type Tenths = u16;

/// A temperature in tenths of a degree Celsius.
pub type Celsius = i32;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cpu {
    pub model: String,
    pub cores: u16,
    /// What each logical processor did since the last reading.
    pub threads: Vec<Tenths>,
    pub usage: Tenths,
    /// The average clock now, and the fastest it can go, in MHz.
    pub mhz: u32,
    pub max_mhz: u32,
    pub temp: Option<Celsius>,
    pub governor: Option<String>,
}

/// Memory, in bytes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Memory {
    pub total: u64,
    /// What programs hold: all of it less what could be had back.
    pub used: u64,
    pub available: u64,
    pub cached: u64,
    pub shared: u64,
    pub buffers: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Gpu {
    /// `card1`.
    pub card: String,
    pub name: String,
    pub driver: String,
    pub usage: Option<Tenths>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub temp: Option<Celsius>,
    /// Watts drawn, in milliwatts.
    pub power: Option<u32>,
    pub mhz: Option<u32>,
}

/// A drive, by its kernel name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Disk {
    pub name: String,
    pub model: Option<String>,
    /// Bytes a second since the last reading.
    pub read: u64,
    pub write: u64,
    /// Bytes since boot.
    pub read_total: u64,
    pub written_total: u64,
    pub removable: bool,
    pub size: u64,
}

/// A filesystem and how full it is, in bytes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filesystem {
    pub mount: String,
    pub device: String,
    pub kind: String,
    pub total: u64,
    pub used: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Network {
    pub name: String,
    /// Bytes a second since the last reading.
    pub down: u64,
    pub up: u64,
    /// Bytes since the link came up.
    pub received: u64,
    pub sent: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorKind {
    /// Tenths of a degree Celsius.
    Temperature,
    /// Revolutions a minute.
    Fan,
    /// Milliwatts.
    Power,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sensor {
    /// The chip, as the kernel names it (`k10temp`, `nvme`).
    pub chip: String,
    pub label: String,
    pub kind: SensorKind,
    pub value: i64,
}

/// One reading of the whole machine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stats {
    pub cpu: Cpu,
    pub memory: Memory,
    pub gpus: Vec<Gpu>,
    pub disks: Vec<Disk>,
    pub filesystems: Vec<Filesystem>,
    pub networks: Vec<Network>,
    pub sensors: Vec<Sensor>,
    /// Seconds since boot.
    pub uptime: u64,
    /// The load averages over 1, 5 and 15 minutes, in hundredths.
    pub load: [u32; 3],
    pub tasks: u32,
}

/// How a drive is wearing, from SMART.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DriveHealth {
    /// Its kernel name, as [`Disk::name`].
    pub name: String,
    pub model: Option<String>,
    pub temp: Option<Celsius>,
    pub power_on_hours: Option<u64>,
    /// How much of its rated life is used, in percent (NVMe).
    pub used: Option<u8>,
    /// Spare blocks left, in percent (NVMe).
    pub spare: Option<u8>,
    /// What the drive warns of; none when it is well.
    pub warnings: Vec<String>,
    pub media_errors: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub power_cycles: Option<u64>,
}

/// How often drive health is read while the monitor is open.
pub const HEALTH_EVERY: Duration = Duration::from_secs(60);

/// What a process is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcState {
    Running,
    #[default]
    Sleeping,
    /// Waiting on a drive, and cannot be interrupted.
    Waiting,
    /// Paused (`STOP`).
    Stopped,
    Zombie,
    Idle,
}

/// A running program.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    /// Its command line, cut short.
    pub command: String,
    pub user: String,
    /// It runs as the user; another user's takes a password to end.
    pub mine: bool,
    pub state: ProcState,
    pub threads: u32,
    pub nice: i8,
    /// Its share of the whole machine since the last reading.
    pub cpu: Tenths,
    /// Seconds on a processor since it started.
    pub cpu_time: u64,
    /// Memory of its own, in bytes.
    pub memory: u64,
    /// Its share of the busiest graphics engine; `None` when it uses none.
    pub gpu: Option<Tenths>,
    pub vram: Option<u64>,
    /// Bytes a second from and to drives; `None` when not readable.
    pub read: Option<u64>,
    pub write: Option<u64>,
    /// When it started, in seconds since the epoch.
    pub started: u64,
}

/// More about one process, read while it is selected.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessDetail {
    pub pid: u32,
    pub exe: Option<String>,
    pub cwd: Option<String>,
    /// The systemd unit it runs in.
    pub unit: Option<String>,
    pub cgroup: Option<String>,
    pub open_files: Option<u32>,
    pub read_total: Option<u64>,
    pub written_total: Option<u64>,
    pub swap: Option<u64>,
}

/// How a process is told to stop or go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Ask it to quit.
    Term,
    /// End it at once.
    Kill,
    /// Pause it.
    Stop,
    /// Let a paused one go on.
    Cont,
}

impl Signal {
    const fn name(self) -> &'static str {
        match self {
            Self::Term => "TERM",
            Self::Kill => "KILL",
            Self::Stop => "STOP",
            Self::Cont => "CONT",
        }
    }
}

/// Where the machine is read and how processes are acted on.
#[derive(Debug, Clone)]
pub struct MonitorTools {
    pub proc: PathBuf,
    pub sys: PathBuf,
    pub kill: PathBuf,
    pub renice: PathBuf,
    pub elevate: PathBuf,
}

impl Default for MonitorTools {
    fn default() -> Self {
        Self {
            proc: PathBuf::from("/proc"),
            sys: PathBuf::from("/sys"),
            kill: PathBuf::from("kill"),
            renice: PathBuf::from("renice"),
            elevate: PathBuf::from("pkexec"),
        }
    }
}

impl MonitorTools {
    async fn elevated(&self, program: &PathBuf, args: &[String]) -> bool {
        let mut command = tokio::process::Command::new(&self.elevate);
        command
            .arg(program)
            .args(args)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .env("LC_ALL", "C");
        match command.status().await {
            Ok(status) => status.success(),
            Err(err) => {
                warn!(%err, "cannot act on the process");
                false
            }
        }
    }
}

/// What the sampler remembers between readings.
#[derive(Debug, Default)]
struct Sampler {
    system: system::Before,
    procs: procs::Before,
    users: std::collections::HashMap<u32, String>,
}

pub(crate) async fn run(
    tools: MonitorTools,
    me: u32,
    conn: Option<zbus::Connection>,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut stats = false;
    let mut processes = false;
    let mut inspect: Option<u32> = None;
    let mut sampler = Sampler {
        users: users(&PathBuf::from("/etc/passwd")),
        ..Sampler::default()
    };
    let mut tick = tokio::time::interval(EVERY);
    let mut health = tokio::time::interval(HEALTH_EVERY);
    // Ticks missed while nobody watched are not owed.
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    health.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = tick.tick(), if stats || processes => {}
            _ = health.tick(), if processes && conn.is_some() => {
                if let Some(conn) = &conn {
                    sink.update(Update::DriveHealth(Some(health::read(conn).await)));
                }
                continue;
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                let was = stats || processes;
                match command {
                    Command::WatchStats(on) => {
                        stats = on;
                        if !on {
                            sink.update(Update::Stats(None));
                        }
                    }
                    Command::WatchProcesses(on) => {
                        processes = on;
                        // Read health at once, then every so often.
                        health.reset_immediately();
                        if !on {
                            sink.update(Update::DriveHealth(None));
                            inspect = None;
                            sampler.procs = procs::Before::default();
                            sink.update(Update::Processes(None));
                            sink.update(Update::ProcessDetail(None));
                        }
                    }
                    Command::InspectProcess(pid) => {
                        inspect = pid;
                        if pid.is_none() {
                            sink.update(Update::ProcessDetail(None));
                        }
                    }
                    Command::SignalProcess { pid, signal, tree } => {
                        let (tools, sink) = (tools.clone(), sink.clone());
                        tokio::spawn(async move {
                            if !signal_process(&tools, me, pid, signal, tree).await {
                                sink.event(Event::Failed(Failure::Process));
                            }
                        });
                    }
                    Command::SetPriority { pid, nice } => {
                        let (tools, sink) = (tools.clone(), sink.clone());
                        tokio::spawn(async move {
                            if !set_priority(&tools, me, pid, nice).await {
                                sink.event(Event::Failed(Failure::Process));
                            }
                        });
                    }
                    other => {
                        debug!(?other, "not a monitor command");
                        continue;
                    }
                }
                if !(stats || processes) {
                    continue;
                }
                // Read below at once: the next tick is a full period away.
                if !was {
                    tick.reset();
                }
            }
        }
        if !(stats || processes) {
            continue;
        }
        let tools2 = tools.clone();
        let mut owned = std::mem::take(&mut sampler);
        let read = tokio::task::spawn_blocking(move || {
            let now = Instant::now();
            let reading = system::read(&tools2, &mut owned.system, processes, now);
            let total = owned.system.total_ticks();
            let list = processes
                .then(|| procs::read(&tools2, &mut owned.procs, &owned.users, me, total, now));
            let detail = inspect.and_then(|pid| procs::detail(&tools2.proc, pid));
            (owned, reading, list, detail)
        });
        // A reading that fails is skipped; the next starts afresh.
        let Ok((back, reading, list, detail)) = read.await else {
            warn!("the system monitor could not read the machine");
            sampler.users = users(&PathBuf::from("/etc/passwd"));
            continue;
        };
        sampler = back;
        if stats || processes {
            sink.update(Update::Stats(Some(Box::new(reading))));
        }
        if let Some(list) = list {
            sink.update(Update::Processes(Some(list)));
        }
        if inspect.is_some() {
            sink.update(Update::ProcessDetail(detail));
        }
    }
}

/// `pid`, and with `tree` everything it started, most distant first.
fn targets(proc: &std::path::Path, pid: u32, tree: bool) -> Vec<u32> {
    let mut out = Vec::new();
    if tree {
        let parents = procs::parents(proc);
        let mut stack = vec![pid];
        while let Some(at) = stack.pop() {
            for (&child, &parent) in &parents {
                if parent == at && child != pid && !out.contains(&child) {
                    out.push(child);
                    stack.push(child);
                }
            }
        }
        out.reverse();
    }
    out.push(pid);
    out
}

async fn signal_process(
    tools: &MonitorTools,
    me: u32,
    pid: u32,
    signal: Signal,
    tree: bool,
) -> bool {
    // The first process and the kernel's own are never touched.
    if pid <= 2 {
        return false;
    }
    let pids = targets(&tools.proc, pid, tree);
    let elevated = pids
        .iter()
        .any(|pid| procs::owner(&tools.proc, *pid).is_some_and(|uid| uid != me));
    if !elevated {
        use rustix::process::{Pid, Signal as Sig, kill_process};
        let sig = match signal {
            Signal::Term => Sig::TERM,
            Signal::Kill => Sig::KILL,
            Signal::Stop => Sig::STOP,
            Signal::Cont => Sig::CONT,
        };
        let mut done = true;
        for raw in pids {
            let Some(pid) = i32::try_from(raw).ok().and_then(Pid::from_raw) else {
                return false;
            };
            if kill_process(pid, sig).is_err() {
                done = false;
            } else if signal == Signal::Term {
                let _ = kill_process(pid, Sig::CONT);
            }
        }
        return done;
    }
    let mut args = vec!["-s".to_owned(), signal.name().to_owned()];
    args.extend(pids.iter().map(u32::to_string));
    let done = tools.elevated(&tools.kill, &args).await;
    // A paused process asked to quit has to run to hear it.
    if done && signal == Signal::Term {
        let mut go = vec!["-s".to_owned(), "CONT".to_owned()];
        go.extend(pids.iter().map(u32::to_string));
        let _ = tools.elevated(&tools.kill, &go).await;
    }
    done
}

async fn set_priority(tools: &MonitorTools, me: u32, pid: u32, nice: i8) -> bool {
    let nice = nice.clamp(-20, 19);
    let mine = procs::owner(&tools.proc, pid) == Some(me);
    // Only a password makes a process more urgent than it was.
    let was = procs::nice(&tools.proc, pid).unwrap_or(0);
    if pid <= 2 {
        return false;
    }
    if mine && nice >= was {
        return i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
            .is_some_and(|pid| {
                rustix::process::setpriority_process(Some(pid), i32::from(nice)).is_ok()
            });
    }
    let args = [
        "-n".to_owned(),
        nice.to_string(),
        "-p".to_owned(),
        pid.to_string(),
    ];
    tools.elevated(&tools.renice, &args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_ends_from_its_leaves() {
        let root = tempfile::tempdir().unwrap();
        let stat = |pid: u32, ppid: u32| {
            let dir = root.path().join(pid.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            // All 52 fields, as the kernel writes them.
            let rest = ["0"; 48].join(" ");
            let line = format!("{pid} (p) S {ppid} {rest}");
            std::fs::write(dir.join("stat"), line).unwrap();
        };
        stat(10, 1);
        stat(11, 10);
        stat(12, 11);
        stat(13, 1);
        assert_eq!(targets(root.path(), 10, true), [12, 11, 10]);
        assert_eq!(targets(root.path(), 10, false), [10]);
    }

    #[test]
    fn targets_terminates_on_cyclic_parent_links() {
        let root = tempfile::tempdir().unwrap();
        let stat = |pid: u32, ppid: u32| {
            let dir = root.path().join(pid.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            let rest = ["0"; 48].join(" ");
            let line = format!("{pid} (p) S {ppid} {rest}");
            std::fs::write(dir.join("stat"), line).unwrap();
        };
        stat(10, 11);
        stat(11, 10);
        let list = targets(root.path(), 10, true);
        assert_eq!(list, [11, 10]);
    }
}
