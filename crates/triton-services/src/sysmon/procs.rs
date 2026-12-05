//! Each running program, from `/proc/<pid>`.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Instant;

use procfs::process::{Io, Stat, StatM};
use procfs::{FromRead, FromReadSI};

use super::{MonitorTools, ProcState, Process, ProcessDetail, Tenths, gpu};

/// The longest command line kept.
const COMMAND: usize = 512;

/// The last reading's counters, by pid.
#[derive(Debug, Default)]
pub(crate) struct Before {
    /// Processor ticks of each process, with when it started so a reused
    /// pid is not taken for the one before it.
    ticks: HashMap<u32, (u64, u64)>,
    /// All the machine's ticks.
    total: u64,
    /// Bytes read and written.
    io: HashMap<u32, (u64, u64)>,
    /// Each process's command line as last read, kept while it runs.
    commands: HashMap<u32, Command>,
    at: Option<Instant>,
    gpu: gpu::Before,
}

/// A command line as read, and which process it was read from: a process
/// that `exec`s keeps its pid and start but takes the new program's name.
#[derive(Debug, Clone)]
struct Command {
    started: u64,
    comm: String,
    argv0: String,
    line: String,
}

impl Command {
    /// `None` when the process has no command line.
    fn read(dir: &Path, stat: &Stat) -> Option<Self> {
        let argv = std::fs::read(dir.join("cmdline")).ok()?;
        let (argv0, line) = command_line(&argv)?;
        Some(Self {
            started: stat.starttime,
            comm: stat.comm.clone(),
            argv0,
            line,
        })
    }

    fn is_of(&self, stat: &Stat) -> bool {
        self.started == stat.starttime && self.comm == stat.comm
    }
}

/// The kernel's own threads: `PF_KTHREAD` in a process's flags.
const KERNEL_THREAD: u32 = 0x0020_0000;

/// `argv0` and the whole command line, cut to [`COMMAND`] bytes, from the
/// raw `cmdline`. `None` for an empty one.
fn command_line(argv: &[u8]) -> Option<(String, String)> {
    if argv.is_empty() {
        return None;
    }
    let mut args = argv
        .split(|&b| b == 0)
        .filter(|a| !a.is_empty())
        .map(String::from_utf8_lossy);
    let argv0 = args.next().unwrap_or_default();
    let mut line = std::iter::once(argv0.clone())
        .chain(args)
        .collect::<Vec<_>>()
        .join(" ");
    if line.len() > COMMAND {
        let mut cut = COMMAND;
        while !line.is_char_boundary(cut) {
            cut -= 1;
        }
        line.truncate(cut);
    }
    Some((argv0.into_owned(), line))
}

/// Names by uid, from `passwd`.
pub fn users(passwd: &Path) -> HashMap<u32, String> {
    std::fs::read_to_string(passwd)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            let uid = fields.nth(1)?.parse().ok()?;
            Some((uid, name.to_owned()))
        })
        .collect()
}

/// The program's own name: `comm`, unless the kernel cut it short.
pub(crate) fn name_of(comm: &str, argv0: &str) -> String {
    // The kernel keeps 15 bytes of it.
    if comm.len() >= 15 {
        let base = argv0.rsplit('/').next().unwrap_or_default();
        if base.starts_with(comm) {
            return base.to_owned();
        }
    }
    comm.to_owned()
}

fn state(c: char) -> ProcState {
    match c {
        'R' => ProcState::Running,
        'D' => ProcState::Waiting,
        'T' | 't' => ProcState::Stopped,
        'Z' | 'X' => ProcState::Zombie,
        'I' => ProcState::Idle,
        _ => ProcState::Sleeping,
    }
}

pub(super) fn total_ticks(proc: &Path) -> u64 {
    procfs::KernelStats::from_file(proc.join("stat"), procfs::current_system_info()).map_or(
        0,
        |s| {
            let t = &s.total;
            t.user
                + t.nice
                + t.system
                + t.idle
                + t.iowait.unwrap_or(0)
                + t.irq.unwrap_or(0)
                + t.softirq.unwrap_or(0)
                + t.steal.unwrap_or(0)
        },
    )
}

/// The pids under `proc`.
fn pids(proc: &Path) -> Vec<u32> {
    std::fs::read_dir(proc)
        .map(|dir| {
            dir.flatten()
                .filter_map(|e| e.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn stat_of(proc: &Path, pid: u32) -> Option<Stat> {
    Stat::from_file(proc.join(pid.to_string()).join("stat")).ok()
}

/// Each process's parent.
pub(crate) fn parents(proc: &Path) -> HashMap<u32, u32> {
    pids(proc)
        .into_iter()
        .filter_map(|pid| {
            let stat = stat_of(proc, pid)?;
            Some((pid, u32::try_from(stat.ppid).ok()?))
        })
        .collect()
}

pub(crate) fn owner(proc: &Path, pid: u32) -> Option<u32> {
    std::fs::metadata(proc.join(pid.to_string()))
        .ok()
        .map(|m| m.uid())
}

pub(crate) fn nice(proc: &Path, pid: u32) -> Option<i8> {
    stat_of(proc, pid).and_then(|s| i8::try_from(s.nice).ok())
}

fn share(part: u64, whole: u64) -> Tenths {
    if whole == 0 {
        return 0;
    }
    u16::try_from((part.saturating_mul(1000) / whole).min(1000)).unwrap_or(1000)
}

/// `total` is the machine's ticks when the caller just read them.
pub(super) fn read(
    tools: &MonitorTools,
    before: &mut Before,
    users: &HashMap<u32, String>,
    me: u32,
    total: Option<u64>,
    now: Instant,
) -> Vec<Process> {
    let proc = &tools.proc;
    let page = procfs::page_size();
    let hz = procfs::ticks_per_second().max(1);
    let boot = procfs::boot_time_secs().unwrap_or(0);
    let total = total.unwrap_or_else(|| total_ticks(proc));
    let elapsed_ticks = total.saturating_sub(before.total);
    let secs = before
        .at
        .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f64());
    let mut ticks = HashMap::new();
    let mut io = HashMap::new();
    let mut commands = HashMap::new();
    let mut list = Vec::new();
    for pid in pids(proc) {
        let dir = proc.join(pid.to_string());
        let Some(stat) = stat_of(proc, pid) else {
            continue;
        };
        // Kernel threads have no command line; they are not programs to end.
        if stat.flags & KERNEL_THREAD != 0 {
            continue;
        }
        let known = before.commands.remove(&pid).filter(|c| c.is_of(&stat));
        // Nor do processes that have ended and wait to be reaped.
        let Some(cmd) = known.or_else(|| Command::read(&dir, &stat)) else {
            continue;
        };
        let name = name_of(&stat.comm, &cmd.argv0);
        let command = cmd.line.clone();
        commands.insert(pid, cmd);
        let uid = owner(proc, pid).unwrap_or(u32::MAX);
        let spent = stat.utime + stat.stime;
        let key = (spent, stat.starttime);
        let cpu = before
            .ticks
            .get(&pid)
            .filter(|(_, started)| *started == stat.starttime)
            .map_or(0, |(was, _)| {
                share(spent.saturating_sub(*was), elapsed_ticks)
            });
        ticks.insert(pid, key);
        let memory = StatM::from_file(dir.join("statm"))
            .map_or(0, |m| m.resident.saturating_sub(m.shared) * page);
        // Only the user's own say how much they read and write.
        let (read, write) = match Io::from_file(dir.join("io")) {
            Ok(now_io) => {
                let now_rw = (now_io.read_bytes, now_io.write_bytes);
                io.insert(pid, now_rw);
                match before.io.get(&pid) {
                    Some(&(r, w)) if secs > 0.0 => (
                        Some((now_rw.0.saturating_sub(r) as f64 / secs) as u64),
                        Some((now_rw.1.saturating_sub(w) as f64 / secs) as u64),
                    ),
                    _ => (Some(0), Some(0)),
                }
            }
            Err(_) => (None, None),
        };
        list.push(Process {
            pid,
            ppid: u32::try_from(stat.ppid).unwrap_or(0),
            name,
            command,
            user: users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
            mine: uid == me,
            state: state(stat.state),
            threads: u32::try_from(stat.num_threads).unwrap_or(0),
            nice: i8::try_from(stat.nice).unwrap_or(0),
            cpu,
            cpu_time: spent / hz,
            memory,
            gpu: None,
            vram: None,
            read,
            write,
            started: boot + stat.starttime / hz,
        });
    }
    let pids: Vec<u32> = list.iter().map(|p| p.pid).collect();
    let graphics = gpu::usage(proc, &pids, &mut before.gpu, now);
    for process in &mut list {
        if let Some(&(share, vram)) = graphics.get(&process.pid) {
            process.gpu = Some(share);
            process.vram = Some(vram);
        }
    }
    before.ticks = ticks;
    before.io = io;
    // Those that ended are dropped with the old map.
    before.commands = commands;
    before.total = total;
    before.at = Some(now);
    list.sort_by_key(|p| p.pid);
    list
}

/// The systemd unit a cgroup path ends in.
fn unit_of(cgroup: &str) -> Option<String> {
    cgroup
        .rsplit('/')
        .find(|part| {
            [".service", ".scope", ".slice"]
                .iter()
                .any(|s| part.ends_with(s))
                && !part.ends_with(".slice")
        })
        .map(str::to_owned)
}

pub(super) fn detail(proc: &Path, pid: u32) -> Option<ProcessDetail> {
    let dir = proc.join(pid.to_string());
    if !dir.exists() {
        return None;
    }
    let path = |name: &str| {
        std::fs::read_link(dir.join(name))
            .ok()
            .map(|p| p.display().to_string())
    };
    let cgroup = std::fs::read_to_string(dir.join("cgroup"))
        .ok()
        .and_then(|c| {
            c.lines()
                .find_map(|l| l.strip_prefix("0::"))
                .map(str::to_owned)
        });
    let io = Io::from_file(dir.join("io")).ok();
    let swap = std::fs::read_to_string(dir.join("status"))
        .ok()
        .and_then(|s| {
            let line = s.lines().find(|l| l.starts_with("VmSwap:"))?;
            let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
            Some(kb * 1024)
        });
    Some(ProcessDetail {
        pid,
        exe: path("exe"),
        cwd: path("cwd"),
        unit: cgroup.as_deref().and_then(unit_of),
        cgroup,
        open_files: std::fs::read_dir(dir.join("fd"))
            .ok()
            .and_then(|d| u32::try_from(d.count()).ok()),
        read_total: io.as_ref().map(|io| io.read_bytes),
        written_total: io.map(|io| io.write_bytes),
        swap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_name_is_made_whole_from_the_command() {
        assert_eq!(
            name_of("gnome-text-edit", "/usr/bin/gnome-text-editor"),
            "gnome-text-editor"
        );
        assert_eq!(
            name_of("web (content)", "/usr/lib/firefox/firefox"),
            "web (content)"
        );
    }

    #[test]
    fn a_unit_is_the_service_or_scope_a_process_runs_in() {
        let cgroup =
            "/user.slice/user-1000.slice/user@1000.service/app.slice/app-niri-firefox-1234.scope";
        assert_eq!(
            unit_of(cgroup).as_deref(),
            Some("app-niri-firefox-1234.scope")
        );
        assert_eq!(
            unit_of("/system.slice/cups.service").as_deref(),
            Some("cups.service")
        );
        assert_eq!(unit_of("/user.slice"), None);
    }

    #[test]
    fn a_command_line_is_joined_and_cut() {
        assert_eq!(command_line(b""), None);
        let (argv0, line) = command_line(b"/usr/bin/foot\0--server\0\0").unwrap();
        assert_eq!(
            (argv0.as_str(), line.as_str()),
            ("/usr/bin/foot", "/usr/bin/foot --server")
        );
        let long = "é".repeat(COMMAND);
        let (_, line) = command_line(long.as_bytes()).unwrap();
        assert!(line.len() <= COMMAND && line.len() >= COMMAND - 1);
    }

    #[test]
    fn a_command_line_is_read_once_per_program() {
        let root = tempfile::tempdir().unwrap();
        let tools = MonitorTools {
            proc: root.path().to_owned(),
            ..MonitorTools::default()
        };
        let dir = root.path().join("40");
        std::fs::create_dir_all(&dir).unwrap();
        let stat = |comm: &str, start: u64| {
            let rest = ["0"; 17].join(" ");
            let after = ["0"; 30].join(" ");
            let line = format!("40 ({comm}) S 1 {rest} {start} {after}");
            std::fs::write(dir.join("stat"), line).unwrap();
        };
        let names = |before: &mut Before| -> Vec<String> {
            read(&tools, before, &HashMap::new(), 0, Some(0), Instant::now())
                .into_iter()
                .map(|p| p.command)
                .collect()
        };
        stat("sh", 100);
        std::fs::write(dir.join("cmdline"), b"sh\0-c\0x\0").unwrap();
        let mut before = Before::default();
        assert_eq!(names(&mut before), ["sh -c x"]);
        // Unchanged, the line is not read again.
        std::fs::write(dir.join("cmdline"), b"changed\0").unwrap();
        assert_eq!(names(&mut before), ["sh -c x"]);
        // A new program in the same process is.
        stat("foot", 100);
        assert_eq!(names(&mut before), ["changed"]);
        // As is another process under the same pid.
        std::fs::write(dir.join("cmdline"), b"again\0").unwrap();
        stat("foot", 200);
        assert_eq!(names(&mut before), ["again"]);
        // One that ended is forgotten.
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(names(&mut before).is_empty());
        assert!(before.commands.is_empty());
    }

    #[test]
    fn users_are_named_from_passwd() {
        let root = tempfile::tempdir().unwrap();
        let passwd = root.path().join("passwd");
        std::fs::write(
            &passwd,
            "root:x:0:0:root:/root:/bin/bash\nsid:x:1000:1000::/home/sid:/bin/fish\n",
        )
        .unwrap();
        let users = users(&passwd);
        assert_eq!(users[&1000], "sid");
        assert_eq!(users[&0], "root");
    }

    #[test]
    fn the_real_processes_read_twice_with_shares() {
        let tools = MonitorTools::default();
        let mut before = Before::default();
        let me = owner(Path::new("/proc"), std::process::id()).unwrap();
        let start = Instant::now();
        let first = read(&tools, &mut before, &HashMap::new(), me, None, start);
        let this = first
            .iter()
            .find(|p| p.pid == std::process::id())
            .expect("this test");
        assert!(this.mine);
        assert!(this.memory > 0);
        let second = read(
            &tools,
            &mut before,
            &HashMap::new(),
            me,
            None,
            start + std::time::Duration::from_secs(2),
        );
        assert!(second.iter().all(|p| p.cpu <= 1000));
        assert!(
            detail(Path::new("/proc"), std::process::id()).is_some_and(|d| d.open_files.is_some())
        );
    }
}
