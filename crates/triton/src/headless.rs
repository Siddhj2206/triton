//! Rune-style headless dev runner for `triton`: `--snap`, `--tree`, and
//! `--script` backed by `triton-engine`'s [`HeadlessSession`] and offscreen
//! EGL [`HeadlessRenderer`].
//!
//! Bar, OSD, and Wallpaper surfaces render to PNG and semantic
//! `tree_json()` in milliseconds — no Wayland, no compositor, and always the
//! [`BackendMode::Fake`] dev state, so the host `~/.config` and live session
//! are never touched.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use thiserror::Error;
use triton_design::color::Variant;
use triton_engine::{
    AppCommand, CompositeLayer, EngineError, HeadlessRenderer, HeadlessSession, OutputInfo, Rgba,
    Script, ScriptOutcome, ShellApp, SurfaceAnchor, SurfaceSize, SurfaceSpec, composite_surfaces,
    place_surface, write_png,
};

use crate::TimerTag;
use crate::cli;
use crate::clock::Clock;
use crate::displays;
use crate::ipc::PanelCommand;
use crate::session::greeter::{GreeterApp, GreeterMsg};
use crate::session::installer::{InstallerApp, InstallerMsg};
use crate::session::lock::{LockApp, LockMsg};
use crate::session::oobe::{OobeApp, OobeMsg};
use crate::settings::Page;
use crate::shell::{SurfaceId, TritonShell};
use crate::state::{BackendMode, BarMode, FAKE_OUTPUT, ShellEvent, SurfaceRole, variant_as_str};
use crate::surfaces::osd::OsdPayload;
use crate::surfaces::panel::PanelKind;
use crate::worst_case::{self, Dataset};

/// Default logical→physical scale for headless rendering (design canvas).
pub const DEFAULT_SCALE: f32 = 1.75;

/// Default virtual settle budget in milliseconds: timers fire at their
/// deadlines and enter morphs complete before output is written.
pub const DEFAULT_SETTLE_MS: u64 = 800;

/// Deterministic wall clock for snapshots (Wed 15 Oct 2025, 09:41 UTC).
const SNAPSHOT_UNIX_SECS: i64 = 1_760_521_260;

/// Flat backdrops behind `--snap` PNGs.
const BACKDROP_DARK: Rgba = Rgba::new(0.11, 0.12, 0.15, 1.0);
const BACKDROP_LIGHT: Rgba = Rgba::new(0.84, 0.86, 0.90, 1.0);

/// Offscreen dev loop: the fake backend, no Wayland.
#[derive(Debug, Clone, PartialEq, clap::Args)]
#[command(next_help_heading = "Headless dev loop")]
#[group(skip)]
#[command(group = clap::ArgGroup::new("target").multiple(true))]
pub struct HeadlessArgs {
    /// Write PNG snapshot(s) to a file or directory.
    #[arg(long, group = "target", conflicts_with_all = ["real_services", "socket"])]
    pub snap: Option<PathBuf>,
    /// Write the semantic tree as JSON to a file, directory or `-`.
    #[arg(long, group = "target", conflicts_with_all = ["real_services", "socket"])]
    pub tree: Option<PathBuf>,
    /// Replay a timestamped input-event script.
    #[arg(long, group = "target", conflicts_with_all = ["real_services", "socket"])]
    pub script: Option<PathBuf>,
    /// Run the Material 3 Futura headless frame audit on rendered surfaces.
    #[arg(long, group = "target", conflicts_with_all = ["real_services", "socket"])]
    pub audit: bool,
    /// Surface to render; repeatable [default: bar].
    #[arg(long = "surface", value_parser = cli::surface_role, requires = "target")]
    pub surfaces: Vec<SurfaceRole>,
    /// Render every surface.
    #[arg(long, requires = "target", conflicts_with = "surfaces")]
    pub all: bool,
    /// dark or light; repeatable [default: dark].
    #[arg(long = "variant", value_parser = cli::variant, requires = "target")]
    pub variants: Vec<Variant>,
    /// Bar mode during the run.
    #[arg(long = "mode", requires = "target")]
    pub bar_mode: Option<BarMode>,
    /// What the `osd` surface shows: volume, muted, brightness, mic, layout,
    /// workspace, battery or track.
    #[arg(long, value_parser = cli::osd_sample, requires = "target")]
    pub osd: Option<OsdPayload>,
    /// Settings page to render.
    #[arg(long = "page", value_parser = settings_page, requires = "target")]
    pub settings_page: Option<Page>,
    /// System Monitor page to render.
    #[arg(long = "monitor-page", value_parser = monitor_page, requires = "target")]
    pub monitor_page: Option<crate::system_monitor::Page>,
    /// Setup step to render for `installer` or `oobe`.
    #[arg(long = "setup-step", requires = "target")]
    pub setup_step: Option<String>,
    /// Hover the Autohide reveal edge so the Bar shows.
    #[arg(long, requires = "target")]
    pub reveal: bool,
    /// Logical to physical scale.
    #[arg(long, value_parser = cli::scale, default_value_t = DEFAULT_SCALE, requires = "target")]
    pub scale: f32,
    /// Logical size of the output, as WIDTHxHEIGHT [default: 1920x1080].
    #[arg(long, value_parser = cli::size, requires = "target")]
    pub size: Option<(u32, u32)>,
    /// Virtual milliseconds to settle before writing.
    #[arg(long = "settle", default_value_t = DEFAULT_SETTLE_MS, requires = "target")]
    pub settle_ms: u64,
    /// Short linear fades instead of springs.
    #[arg(long, requires = "target")]
    pub reduce_motion: bool,
    /// Keep alpha in PNGs instead of a flat backdrop.
    #[arg(long, requires = "target")]
    pub transparent: bool,
    /// Snap the whole output: the surface in place over the Bar.
    #[arg(long, requires = "target")]
    pub composite: bool,
    /// What the fake backend reports: the demo, the worst case, or nothing.
    #[arg(long = "data", value_enum, default_value_t, requires = "target")]
    pub data: Dataset,
}

impl HeadlessArgs {
    /// Whether anything asks for a headless run.
    pub fn has_target(&self) -> bool {
        self.snap.is_some() || self.tree.is_some() || self.script.is_some() || self.audit
    }
}

fn monitor_page(name: &str) -> Result<crate::system_monitor::Page, String> {
    crate::system_monitor::Page::from_name(name, None)
        .ok_or_else(|| format!("no system monitor page called {name}"))
}

fn settings_page(name: &str) -> Result<Page, String> {
    Page::from_name(name).ok_or_else(|| format!("no settings page called {name}"))
}

impl Default for HeadlessArgs {
    fn default() -> Self {
        Self {
            snap: None,
            tree: None,
            script: None,
            audit: false,
            surfaces: Vec::new(),
            all: false,
            variants: Vec::new(),
            bar_mode: None,
            osd: None,
            settings_page: None,
            monitor_page: None,
            setup_step: None,
            reveal: false,
            scale: DEFAULT_SCALE,
            size: None,
            settle_ms: DEFAULT_SETTLE_MS,
            reduce_motion: false,
            transparent: false,
            composite: false,
            data: Dataset::Demo,
        }
    }
}

/// Everything `--all` renders.
const EVERY_SURFACE: [SurfaceRole; 24] = [
    SurfaceRole::Background,
    SurfaceRole::Bar,
    SurfaceRole::Osd,
    SurfaceRole::Panel(PanelKind::QuickSettings),
    SurfaceRole::Panel(PanelKind::Launcher),
    SurfaceRole::Panel(PanelKind::PowerMenu),
    SurfaceRole::Toasts,
    SurfaceRole::Screenshot,
    SurfaceRole::Panel(PanelKind::Notifications),
    SurfaceRole::Panel(PanelKind::Centre),
    SurfaceRole::Panel(PanelKind::Clipboard),
    SurfaceRole::Panel(PanelKind::Tray),
    SurfaceRole::Panel(PanelKind::Wallpapers),
    SurfaceRole::Panel(PanelKind::Auth),
    SurfaceRole::Panel(PanelKind::KeepDisplay),
    SurfaceRole::Panel(PanelKind::Rename),
    SurfaceRole::Panel(PanelKind::Cheatsheet),
    SurfaceRole::Panel(PanelKind::Stats),
    SurfaceRole::Preview,
    SurfaceRole::Switcher,
    SurfaceRole::Lock,
    SurfaceRole::Greeter,
    SurfaceRole::Settings,
    SurfaceRole::Monitor,
];

/// Errors produced by the headless dev runner.
#[derive(Debug, Error)]
pub enum HeadlessError {
    /// Engine-level failure (EGL init, script parse, layout).
    #[error("headless engine error: {0}")]
    Engine(#[from] EngineError),
    /// Filesystem failure while reading `--script` or writing artifacts.
    #[error("headless I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A requested surface is not mounted (e.g. `bar` under `--mode hidden`).
    #[error("surface '{0}' is not mounted in this shell state")]
    SurfaceNotMounted(&'static str),
}

/// Summary of one headless run: artifacts written and script outcome.
#[derive(Debug, Clone, Default)]
pub struct HeadlessReport {
    /// PNG files written by `--snap`.
    pub snapshots: Vec<PathBuf>,
    /// JSON files written by `--tree` (`PathBuf::from("-")` for stdout).
    pub trees: Vec<PathBuf>,
    /// Input events dispatched by `--script` across all surfaces.
    pub events_dispatched: usize,
    /// Named script marks (`name` → virtual seconds from script start).
    pub marks: HashMap<String, f64>,
    /// Design-system audit violations collected when `--audit` is enabled.
    pub violations: Vec<(String, triton_engine::audit::Violation)>,
}

fn audit_surface<M>(stem: &str, session: &HeadlessSession<M>, report: &mut HeadlessReport) {
    let frame = session.frame();
    let content_w = frame.content_size.0;
    for v in triton_engine::audit::check_all(frame, content_w) {
        report.violations.push((stem.to_owned(), v));
    }
}

/// Run the headless dev loop: build a fake-backend [`TritonShell`], apply the
/// requested state, optionally replay `--script`, then write `--snap` PNGs
/// and `--tree` JSON for every `(--surface, --variant)` combination.
pub fn run(args: &HeadlessArgs) -> Result<HeadlessReport, HeadlessError> {
    let script = args
        .script
        .as_deref()
        .map(|path| -> Result<Script, HeadlessError> {
            Ok(Script::from_json(&fs::read_to_string(path)?)?)
        })
        .transpose()?;
    let mut renderer = args
        .snap
        .is_some()
        .then(HeadlessRenderer::new)
        .transpose()?;

    let variants = if args.variants.is_empty() {
        vec![Variant::Dark]
    } else {
        args.variants.clone()
    };
    let surfaces = if args.all {
        EVERY_SURFACE.to_vec()
    } else if args.surfaces.is_empty() {
        vec![SurfaceRole::Bar]
    } else {
        dedup_roles(&args.surfaces)
    };
    let single_target = surfaces.len() == 1 && variants.len() == 1;

    let mut report = HeadlessReport::default();

    for &variant in &variants {
        let mut session =
            HeadlessSession::<crate::ShellMessage>::new(session_size(args), args.scale);
        session.set_reduce_motion(args.reduce_motion);

        let mut app = TritonShell::new(BackendMode::Fake);
        app.set_bar_clock(Clock::fixed(SNAPSHOT_UNIX_SECS, 0, 0, session.now()));
        worst_case::apply(app.state_mut(), args.data, session.now());
        app.state_mut().triton_binds = crate::niri::binds::default_binds();

        let settle_until = session.now() + Duration::from_millis(args.settle_ms);
        let mut cmds = setup_events(&mut app, args, variant, &surfaces, session.now());
        // A hover on the reveal edge raises the Autohide islands for snaps.
        if args.reveal
            && surfaces.contains(&SurfaceRole::Bar)
            && let Some((id, _)) = find_surface(&app, SurfaceRole::Bar)
        {
            cmds.extend(session.pointer_enter(&mut app, id, (10.0, 1.0)));
        }
        pump_commands(&mut app, &mut session, cmds, settle_until);
        if args.data != Dataset::Demo && app.state().system.processes.is_some() {
            app.state_mut().system.processes = Some(worst_case::processes(args.data));
        }
        if session.now() < settle_until {
            session.advance(settle_until - session.now());
        }

        for &role in &surfaces {
            if let Some(snap) = own_app(role) {
                snap(args, variant, single_target, renderer.as_mut(), &mut report)?;
                continue;
            }
            if role == SurfaceRole::Panel(PanelKind::Auth) {
                ask_password(&mut app, session.now());
            }
            if role == SurfaceRole::Panel(PanelKind::KeepDisplay) {
                try_displays(&mut app, session.now());
            }
            if matches!(
                role,
                SurfaceRole::Bar | SurfaceRole::Monitor | SurfaceRole::Panel(PanelKind::Stats)
            ) {
                read_machine(&mut app, args.data, session.now());
            }
            // One panel at a time: open each as its turn comes.
            if let SurfaceRole::Panel(kind) = role {
                let until = session.now() + Duration::from_millis(args.settle_ms);
                let cmds = app.handle_event(
                    ShellEvent::Panel {
                        kind,
                        action: PanelCommand::Show,
                        output: None,
                    },
                    session.now(),
                );
                pump_commands(&mut app, &mut session, cmds, until);
                if session.now() < until {
                    session.advance(until - session.now());
                }
            }
            let Some((id, spec)) = find_surface(&app, role) else {
                // `--all` takes what can be up together.
                if args.all {
                    continue;
                }
                return Err(HeadlessError::SurfaceNotMounted(role.as_str()));
            };

            // A stretched surface takes the output, not the last one's size.
            session.set_size(session_size(args));
            // Entry motion starts with the first frame, so let it finish.
            session.render_surface(&mut app, id, spec.sizing);
            session.advance(Duration::from_millis(args.settle_ms));
            session.render_surface(&mut app, id, spec.sizing);
            if let Some(ref script) = script {
                let pending = replay(script, id, &mut app, &mut session, &mut report)?;
                // Fire any timers the interactions armed, then settle.
                pump_commands(&mut app, &mut session, pending, settle_until);
            }
            session.render_surface(&mut app, id, spec.sizing);
            // Taken before `--composite` renders the Bar over this frame.
            let tree = args.tree.is_some().then(|| session.tree_json());

            let stem = format!("{}-{}", role.as_str(), variant_as_str(variant));
            let target = Target {
                stem: &stem,
                single: single_target,
            };
            if let (Some(base), Some(renderer)) = (&args.snap, renderer.as_mut()) {
                let out = prepare(base, "png", &target)?;
                let shot = Shot {
                    id,
                    spec: &spec,
                    variant,
                };
                snap(args, &shot, &mut app, &mut session, renderer, &out)?;
                report.snapshots.push(out);
            }
            if let (Some(base), Some(json)) = (&args.tree, tree) {
                write_tree(base, &target, &json, &mut report)?;
            }
            if args.audit {
                audit_surface(&stem, &session, &mut report);
            }
        }
    }

    Ok(report)
}

/// There is nothing to keep until a change is tried.
fn try_displays(app: &mut TritonShell, now: Instant) {
    app.state_mut().display_trial = Some(crate::state::DisplayTrial {
        before: displays::fake(),
        wanted: displays::fake(),
        since: now,
    });
}

/// How an app other than the shell is snapshotted.
type SnapApp = fn(
    &HeadlessArgs,
    Variant,
    bool,
    Option<&mut HeadlessRenderer>,
    &mut HeadlessReport,
) -> Result<(), HeadlessError>;

/// The login screen and the lock are apps of their own.
fn own_app(role: SurfaceRole) -> Option<SnapApp> {
    match role {
        SurfaceRole::Greeter => Some(snap_greeter),
        SurfaceRole::Lock => Some(snap_lock),
        SurfaceRole::Installer => Some(snap_installer),
        SurfaceRole::Oobe => Some(snap_oobe),
        _ => None,
    }
}

/// The password prompt appears only when something asks.
/// Two minutes of made-up readings, so the graphs have lines.
fn read_machine(app: &mut TritonShell, data: Dataset, now: Instant) {
    let mut stats = worst_case::stats(data);
    let base = stats.clone();
    for i in 0..crate::monitor::HISTORY {
        let wave = |amp: f32, period: f32, phase: f32| {
            (amp * ((i as f32 / period + phase) * std::f32::consts::TAU).sin()) as i64
        };
        let tenths = |v: i64| u16::try_from(v.clamp(0, 1000)).unwrap_or(0);
        stats.cpu.usage =
            tenths(i64::from(base.cpu.usage) + wave(120.0, 17.0, 0.0) + wave(60.0, 5.0, 0.3));
        stats.cpu.temp = base
            .cpu
            .temp
            .map(|t| t + i32::try_from(wave(60.0, 23.0, 0.6)).unwrap_or(0));
        stats.memory.used = base.memory.used + (wave(400.0, 40.0, 0.1).max(0) as u64) * 1024 * 1024;
        for gpu in &mut stats.gpus {
            gpu.usage = Some(tenths(140 + wave(110.0, 11.0, 0.5)));
        }
        for link in &mut stats.networks {
            link.down = (1_400_000 + wave(1_200_000.0, 9.0, 0.2))
                .max(0)
                .unsigned_abs();
            link.up = (96_000 + wave(80_000.0, 13.0, 0.7)).max(0).unsigned_abs();
        }
        for disk in &mut stats.disks {
            disk.read = (2_000_000 + wave(1_800_000.0, 7.0, 0.0))
                .max(0)
                .unsigned_abs();
            disk.write = (500_000 + wave(450_000.0, 15.0, 0.4)).max(0).unsigned_abs();
        }
        let update = triton_services::Update::Stats(Some(Box::new(stats.clone())));
        let event = triton_services::Event::Update(update);
        let _ = app.handle_event(ShellEvent::Service(event), now);
    }
}

fn ask_password(app: &mut TritonShell, now: Instant) {
    let request = triton_services::fake::auth_request();
    let update = triton_services::Update::Auth(Some(request));
    let event = triton_services::Event::Update(update);
    let _ = app.handle_event(ShellEvent::Service(event), now);
}

/// Snapshot the lock screen, a few characters typed, over a sample picture.
/// It is always dark.
fn snap_lock(
    args: &HeadlessArgs,
    variant: Variant,
    single: bool,
    renderer: Option<&mut HeadlessRenderer>,
    report: &mut HeadlessReport,
) -> Result<(), HeadlessError> {
    let stem = format!("{}-{}", SurfaceRole::Lock.as_str(), variant_as_str(variant));
    let target = Target {
        stem: &stem,
        single,
    };
    let target = &target;
    let mut session = HeadlessSession::<LockMsg>::new(session_size(args), args.scale);
    let now = session.now();
    let clock = Clock::fixed(SNAPSHOT_UNIX_SECS, 0, 0, now);
    let mut app = LockApp::sample(clock, now, args.data);
    let sizing = SurfaceSize::Stretch;
    session.render_surface(&mut app, 0, sizing);
    if let Some(path) = &args.script {
        let script = Script::from_json(&fs::read_to_string(path)?)?;
        let cell = RefCell::new(&mut app);
        let outcome = session.run_script(
            &script,
            |ctx| cell.borrow().view(0, ctx),
            |msg, now| {
                cell.borrow_mut().update(0, msg, now);
            },
        )?;
        report.events_dispatched += outcome.events_dispatched;
        session.render_surface(&mut app, 0, sizing);
    }
    session.advance(Duration::from_millis(args.settle_ms));
    session.render_surface(&mut app, 0, sizing);
    if let (Some(base), Some(renderer)) = (&args.snap, renderer) {
        let out = prepare(base, "png", target)?;
        renderer.snap_png_with_backdrop(&mut session, backdrop(args, Variant::Dark), &out)?;
        report.snapshots.push(out);
    }
    if let Some(base) = &args.tree {
        write_tree(base, target, &session.tree_json(), report)?;
    }
    if args.audit {
        audit_surface(&stem, &session, report);
    }
    Ok(())
}

/// Snapshot the login screen with made-up people. It is always dark.
fn snap_greeter(
    args: &HeadlessArgs,
    variant: Variant,
    single: bool,
    renderer: Option<&mut HeadlessRenderer>,
    report: &mut HeadlessReport,
) -> Result<(), HeadlessError> {
    let stem = format!(
        "{}-{}",
        SurfaceRole::Greeter.as_str(),
        variant_as_str(variant)
    );
    let target = Target {
        stem: &stem,
        single,
    };
    let target = &target;
    let mut session = HeadlessSession::<GreeterMsg>::new(session_size(args), args.scale);
    let clock = Clock::fixed(SNAPSHOT_UNIX_SECS, 0, 0, session.now());
    let mut app = GreeterApp::sample(clock, args.data);
    let sizing = SurfaceSize::Stretch;
    session.render_surface(&mut app, 0, sizing);
    if let Some(path) = &args.script {
        let script = Script::from_json(&fs::read_to_string(path)?)?;
        let cell = RefCell::new(&mut app);
        let outcome = session.run_script(
            &script,
            |ctx| cell.borrow().view(0, ctx),
            |msg, now| {
                cell.borrow_mut().update(0, msg, now);
            },
        )?;
        report.events_dispatched += outcome.events_dispatched;
    }
    session.render_surface(&mut app, 0, sizing);
    session.advance(Duration::from_millis(args.settle_ms));
    session.render_surface(&mut app, 0, sizing);
    if let (Some(base), Some(renderer)) = (&args.snap, renderer) {
        let out = prepare(base, "png", target)?;
        renderer.snap_png_with_backdrop(&mut session, backdrop(args, Variant::Dark), &out)?;
        report.snapshots.push(out);
    }
    if let Some(base) = &args.tree {
        write_tree(base, target, &session.tree_json(), report)?;
    }
    if args.audit {
        audit_surface(&stem, &session, report);
    }
    Ok(())
}

/// Snapshot Mercury's Live ISO installer.
fn snap_installer(
    args: &HeadlessArgs,
    variant: Variant,
    single: bool,
    renderer: Option<&mut HeadlessRenderer>,
    report: &mut HeadlessReport,
) -> Result<(), HeadlessError> {
    let stem = format!(
        "{}-{}",
        SurfaceRole::Installer.as_str(),
        variant_as_str(variant)
    );
    let target = Target {
        stem: &stem,
        single,
    };
    let mut session = HeadlessSession::<InstallerMsg>::new(session_size(args), args.scale);
    let mut app = InstallerApp::sample_at(args.setup_step.as_deref());
    let sizing = SurfaceSize::Stretch;
    session.render_surface(&mut app, 0, sizing);
    if let Some(path) = &args.script {
        let script = Script::from_json(&fs::read_to_string(path)?)?;
        let cell = RefCell::new(&mut app);
        let outcome = session.run_script(
            &script,
            |ctx| cell.borrow().view(0, ctx),
            |msg, now| {
                cell.borrow_mut().update(0, msg, now);
            },
        )?;
        report.events_dispatched += outcome.events_dispatched;
    }
    session.render_surface(&mut app, 0, sizing);
    session.advance(Duration::from_millis(args.settle_ms));
    session.render_surface(&mut app, 0, sizing);
    if let (Some(base), Some(renderer)) = (&args.snap, renderer) {
        let out = prepare(base, "png", &target)?;
        renderer.snap_png_with_backdrop(&mut session, backdrop(args, Variant::Dark), &out)?;
        report.snapshots.push(out);
    }
    if let Some(base) = &args.tree {
        write_tree(base, &target, &session.tree_json(), report)?;
    }
    if args.audit {
        audit_surface(&stem, &session, report);
    }
    Ok(())
}

/// Snapshot Mercury's First-Boot OOBE.
fn snap_oobe(
    args: &HeadlessArgs,
    variant: Variant,
    single: bool,
    renderer: Option<&mut HeadlessRenderer>,
    report: &mut HeadlessReport,
) -> Result<(), HeadlessError> {
    let stem = format!("{}-{}", SurfaceRole::Oobe.as_str(), variant_as_str(variant));
    let target = Target {
        stem: &stem,
        single,
    };
    let mut session = HeadlessSession::<OobeMsg>::new(session_size(args), args.scale);
    let mut app = OobeApp::sample_at(args.setup_step.as_deref());
    let sizing = SurfaceSize::Stretch;
    session.render_surface(&mut app, 0, sizing);
    if let Some(path) = &args.script {
        let script = Script::from_json(&fs::read_to_string(path)?)?;
        let cell = RefCell::new(&mut app);
        let outcome = session.run_script(
            &script,
            |ctx| cell.borrow().view(0, ctx),
            |msg, now| {
                cell.borrow_mut().update(0, msg, now);
            },
        )?;
        report.events_dispatched += outcome.events_dispatched;
    }
    session.render_surface(&mut app, 0, sizing);
    session.advance(Duration::from_millis(args.settle_ms));
    session.render_surface(&mut app, 0, sizing);
    if let (Some(base), Some(renderer)) = (&args.snap, renderer) {
        let out = prepare(base, "png", &target)?;
        renderer.snap_png_with_backdrop(&mut session, backdrop(args, Variant::Dark), &out)?;
        report.snapshots.push(out);
    }
    if let Some(base) = &args.tree {
        write_tree(base, &target, &session.tree_json(), report)?;
    }
    if args.audit {
        audit_surface(&stem, &session, report);
    }
    Ok(())
}

/// Replay `--script` against surface `id`, returning the commands its
/// messages produced.
fn replay(
    script: &Script,
    id: SurfaceId,
    app: &mut TritonShell,
    session: &mut HeadlessSession<crate::ShellMessage>,
    report: &mut HeadlessReport,
) -> Result<Vec<AppCommand<SurfaceId, TimerTag>>, HeadlessError> {
    let mut pending = Vec::new();
    // `view` borrows `app` while `update` needs it mutably; the RefCell borrows
    // never overlap because run_script calls the two closures strictly in
    // alternation.
    let outcome: ScriptOutcome = {
        let cell = RefCell::new(app);
        session.run_script(
            script,
            |ctx| cell.borrow().view(id, ctx),
            |msg, now| pending.extend(cell.borrow_mut().update(id, msg, now)),
        )?
    };
    report.events_dispatched += outcome.events_dispatched;
    report.marks.extend(outcome.marks);
    Ok(pending)
}

/// Which `(surface, variant)` is being written out.
struct Target<'a> {
    stem: &'a str,
    single: bool,
}

/// The output path for one artifact, with its directory created.
fn prepare(base: &Path, ext: &str, target: &Target<'_>) -> Result<PathBuf, HeadlessError> {
    let is_file = has_extension(Some(base), ext);
    let out = artifact_path(base, is_file, target.single, target.stem, ext);
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    Ok(out)
}

/// Write the `--tree` JSON, to stdout for `-`.
fn write_tree(
    base: &Path,
    target: &Target<'_>,
    json: &str,
    report: &mut HeadlessReport,
) -> Result<(), HeadlessError> {
    if base.as_os_str() == "-" {
        println!("{json}");
        report.trees.push(PathBuf::from("-"));
    } else {
        let out = prepare(base, "json", target)?;
        fs::write(&out, json)?;
        report.trees.push(out);
    }
    Ok(())
}

/// The surface a `--snap` is about.
struct Shot<'a> {
    id: SurfaceId,
    spec: &'a SurfaceSpec,
    variant: Variant,
}

/// Write the `--snap` PNG for the frame in `session`.
fn snap(
    args: &HeadlessArgs,
    shot: &Shot<'_>,
    app: &mut TritonShell,
    session: &mut HeadlessSession<crate::ShellMessage>,
    renderer: &mut HeadlessRenderer,
    out: &Path,
) -> Result<(), HeadlessError> {
    if args.composite && shot.id.role != SurfaceRole::Bar {
        return snap_output(args, shot, app, session, renderer, out);
    }
    renderer.snap_png_with_backdrop(session, backdrop(args, shot.variant), out)?;
    Ok(())
}

/// One surface's pixels and where they land on the output.
struct Placed {
    at: (f32, f32),
    size: (u32, u32),
    rgba: Vec<u8>,
}

/// Rasterize the frame in `session` and place it by `spec` below a Bar that
/// reserves `reserved` px.
fn placed(
    args: &HeadlessArgs,
    spec: &SurfaceSpec,
    reserved: i32,
    session: &mut HeadlessSession<crate::ShellMessage>,
    renderer: &mut HeadlessRenderer,
) -> Result<Placed, HeadlessError> {
    let (w, h, rgba) = renderer.render_rgba(session)?;
    let mut spec = spec.clone();
    // The compositor moves a surface that respects exclusive zones.
    if spec.exclusive_zone == 0 && spec.anchor.contains(SurfaceAnchor::TOP) {
        spec.margin.top += reserved;
    }
    let size = (w as f32 / args.scale, h as f32 / args.scale);
    let rect = place_surface(&spec, size, session_size(args));
    Ok(Placed {
        at: (rect.x, rect.y),
        size: (w, h),
        rgba,
    })
}

/// Write the whole output: the backdrop, the Bar, then the surface in `shot`.
/// Under `--mode hidden` there is no Bar to draw.
fn snap_output(
    args: &HeadlessArgs,
    shot: &Shot<'_>,
    app: &mut TritonShell,
    session: &mut HeadlessSession<crate::ShellMessage>,
    renderer: &mut HeadlessRenderer,
    out: &Path,
) -> Result<(), HeadlessError> {
    let bar = find_surface(app, SurfaceRole::Bar).filter(|(id, _)| id.output == shot.id.output);
    let reserved = bar
        .as_ref()
        .map_or(0, |(_, spec)| spec.exclusive_zone.max(0));
    let mut layers = vec![placed(args, shot.spec, reserved, session, renderer)?];
    if let Some((id, spec)) = bar {
        session.set_size(session_size(args));
        session.render_surface(app, id, spec.sizing);
        session.advance(Duration::from_millis(args.settle_ms));
        session.render_surface(app, id, spec.sizing);
        layers.insert(0, placed(args, &spec, 0, session, renderer)?);
    }
    let layers: Vec<_> = layers
        .iter()
        .map(|layer| CompositeLayer {
            at: layer.at,
            size: layer.size,
            rgba: &layer.rgba,
        })
        .collect();
    let (w, h, rgba) = composite_surfaces(
        session_size(args),
        args.scale,
        backdrop(args, shot.variant),
        &layers,
    );
    write_png(out, w, h, &rgba)?;
    Ok(())
}

fn dedup_roles(surfaces: &[SurfaceRole]) -> Vec<SurfaceRole> {
    let mut out = Vec::with_capacity(surfaces.len());
    for &role in surfaces {
        if !out.contains(&role) {
            out.push(role);
        }
    }
    out
}

fn has_extension(path: Option<&Path>, ext: &str) -> bool {
    path.is_some_and(|p| p.extension().is_some_and(|e| e == ext))
}

fn artifact_path(
    base: &Path,
    is_file: bool,
    single_target: bool,
    stem: &str,
    ext: &str,
) -> PathBuf {
    if single_target && is_file {
        base.to_path_buf()
    } else {
        base.join(format!("{stem}.{ext}"))
    }
}

fn find_surface(app: &TritonShell, role: SurfaceRole) -> Option<(SurfaceId, SurfaceSpec)> {
    // A panel that hangs from the bar is on the surface they share.
    let role = match role {
        SurfaceRole::Panel(kind) => kind.role(),
        other => other,
    };
    app.surfaces().into_iter().find(|(id, _)| id.role == role)
}

fn session_size(args: &HeadlessArgs) -> (f32, f32) {
    args.size
        .map_or((1920.0, 1080.0), |(w, h)| (w as f32, h as f32))
}

fn backdrop(args: &HeadlessArgs, variant: Variant) -> Rgba {
    if args.transparent {
        Rgba::TRANSPARENT
    } else {
        match variant {
            Variant::Dark => BACKDROP_DARK,
            Variant::Light => BACKDROP_LIGHT,
        }
    }
}

/// Apply the requested shell state (theme variant, reduce-motion, Bar mode,
/// canned OSD payload) and return the resulting [`AppCommand`]s for the
/// timer pump.
fn setup_events(
    app: &mut TritonShell,
    args: &HeadlessArgs,
    variant: Variant,
    surfaces: &[SurfaceRole],
    now: Instant,
) -> Vec<AppCommand<SurfaceId, TimerTag>> {
    let mut cmds = Vec::new();
    // The dev output takes `--size`, so the Bar spans the same canvas.
    if let Some((w, h)) = args.size {
        let output = OutputInfo::new(FAKE_OUTPUT.to_owned(), (w, h));
        cmds.extend(app.on_outputs_changed(&[output], now));
    }
    if args.reduce_motion {
        cmds.extend(app.handle_event(ShellEvent::SetReduceMotion(true), now));
    }
    cmds.extend(app.handle_event(
        ShellEvent::ApplyTheme {
            scheme: None,
            variant: Some(variant),
            mean_luminance: None,
        },
        now,
    ));
    if let Some(mode) = args.bar_mode {
        cmds.extend(app.handle_event(ShellEvent::SetBarMode(mode), now));
    }
    let notified = surfaces.iter().any(|role| {
        matches!(
            role,
            SurfaceRole::Toasts | SurfaceRole::Panel(PanelKind::Notifications)
        )
    });
    if notified {
        for note in worst_case::notifications(args.data) {
            let event = triton_services::Event::Notified(Box::new(note));
            cmds.extend(app.handle_event(ShellEvent::Service(event), now));
        }
    }
    if surfaces.contains(&SurfaceRole::Preview) {
        cmds.extend(app.sample_preview(now));
    }
    if surfaces.contains(&SurfaceRole::Settings) {
        cmds.extend(app.open_settings(args.settings_page, now));
    }
    if surfaces.contains(&SurfaceRole::Monitor) {
        cmds.extend(app.open_monitor(args.monitor_page.clone(), now));
        cmds.extend(app.sample_monitor(now));
    }
    if surfaces.contains(&SurfaceRole::Switcher) {
        cmds.extend(app.sample_switcher(now));
    }
    if surfaces.contains(&SurfaceRole::Screenshot) {
        let path = std::path::PathBuf::from("/sample/Screenshot.png");
        cmds.extend(app.handle_event(ShellEvent::ScreenshotTaken(Some(path)), now));
    }
    if surfaces.contains(&SurfaceRole::Osd) {
        let mut payload = args.osd.clone().unwrap_or(OsdPayload::Volume {
            level: 0.65,
            muted: false,
        });
        // The track shown is the dataset's own player's.
        if let OsdPayload::Track { title, artist, .. } = &mut payload
            && args.data != Dataset::Demo
            && let Some(player) = app.state().system.media.first()
        {
            player.title.clone_into(title);
            player.artist.clone_into(artist);
        }
        cmds.extend(app.handle_event(
            ShellEvent::ShowOsd {
                payload,
                output: None,
            },
            now,
        ));
    }
    cmds
}

/// Drain [`AppCommand`]s into a pending-timer table, then fire timers at their
/// virtual deadlines until none remain before `until`. `ScheduleTimer` re-arms
/// refresh the deadline exactly like the live event loop; `PauseTimer` /
/// `ResumeTimer` carry remaining time so hover-pause semantics survive.
fn pump_commands(
    app: &mut TritonShell,
    session: &mut HeadlessSession<crate::ShellMessage>,
    mut cmds: Vec<AppCommand<SurfaceId, TimerTag>>,
    until: Instant,
) {
    let mut pending: HashMap<TimerTag, Instant> = HashMap::new();
    let mut paused: HashMap<TimerTag, Duration> = HashMap::new();

    loop {
        for cmd in cmds.drain(..) {
            match cmd {
                AppCommand::ScheduleTimer { tag, delay } => {
                    pending.insert(tag, session.now() + delay);
                }
                AppCommand::CancelTimer(tag) => {
                    pending.remove(&tag);
                    paused.remove(&tag);
                }
                AppCommand::PauseTimer(tag) => {
                    if let Some(deadline) = pending.remove(&tag) {
                        paused.insert(tag, deadline.saturating_duration_since(session.now()));
                    }
                }
                AppCommand::ResumeTimer(tag) => {
                    if let Some(remaining) = paused.remove(&tag) {
                        pending.insert(tag, session.now() + remaining);
                    }
                }
                AppCommand::SetReduceMotion(enabled) => session.set_reduce_motion(enabled),
                // Nothing presses keys here.
                AppCommand::RecordShortcut(_) => {}
                AppCommand::ScrollIntoView(_, key) => session.scroll_into_view(key),
                AppCommand::ScrollIntoViewAligned(_, key, align) => {
                    session.scroll_into_view_aligned(key, align);
                }
                AppCommand::Quit => return,
                // Redraw/Focus and any future command kinds need no headless
                // handling — the frame is re-rendered explicitly afterwards.
                _ => {}
            }
        }

        let next = pending
            .iter()
            .min_by_key(|(_, deadline)| *deadline)
            .map(|(&tag, &deadline)| (tag, deadline));
        let Some((tag, deadline)) = next else { break };
        if deadline > until {
            break;
        }
        pending.remove(&tag);
        if deadline > session.now() {
            session.advance(deadline - session.now());
        }
        cmds = app.on_timer(tag, session.now());
    }
}
