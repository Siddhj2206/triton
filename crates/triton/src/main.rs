//! `triton` binary entry point: daemon mode and `triton msg` CLI client.

#![forbid(unsafe_code)]

use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;
use triton::crash::install_panic_hook;
use triton::lock::LockError;
use triton::locker::{LockerCommand, REFUSED_EXIT};
use triton::{
    BackendMode, CliCommand, DaemonArgs, HeadlessArgs, IpcCommand, IpcError, IpcResponse,
    IpcServer, MsgArgs, NiriIpc, ShellEvent, ThemeSyncConfig, TritonShell, parse_args,
    resolve_socket_path, send_command,
};
use triton::{doctor, headless, niri_config, theme_pipeline};
use triton_engine::{EventSender, event_channel, run_with_events};

/// Set by the nested dev session: live niri, pretend hardware.
const FAKE_SERVICES_ENV: &str = "TRITON_FAKE_SERVICES";

fn main() -> ExitCode {
    match run_cli() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("triton: {err:#}");
            // The shell does not restart a locker the compositor turned down.
            if matches!(err.downcast_ref(), Some(LockError::Refused)) {
                ExitCode::from(REFUSED_EXIT)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn run_cli() -> Result<()> {
    let command = parse_args(std::env::args_os().skip(1)).unwrap_or_else(|err| err.exit());
    match command {
        CliCommand::Msg(args) => run_msg(&args),
        CliCommand::Doctor => run_doctor(),
        CliCommand::Daemon(args) => run_daemon(&args),
        CliCommand::Headless(args) => run_headless(&args),
        CliCommand::Greeter(options) => {
            init_logging();
            install_panic_hook();
            triton::greeter::run(&options).context("login screen")
        }
        CliCommand::FingerWait { service } => {
            triton::lock::finger_wait(&service);
            Ok(())
        }
        CliCommand::Lock { fake_auth } => {
            init_logging();
            install_panic_hook();
            triton::lock::run(fake_auth).context("lock screen")
        }
    }
}

fn run_doctor() -> Result<()> {
    let findings = doctor::run();
    for finding in &findings {
        println!("{finding}");
    }
    if findings.iter().any(|f| f.level == doctor::Level::Fail) {
        anyhow::bail!("something needs fixing");
    }
    Ok(())
}

fn run_headless(args: &HeadlessArgs) -> Result<()> {
    let report = headless::run(args).context("headless run")?;
    for path in &report.snapshots {
        eprintln!("snapped {}", path.display());
    }
    for path in &report.trees {
        if path.as_os_str() != "-" {
            eprintln!("tree {}", path.display());
        }
    }
    if args.script.is_some() {
        eprintln!(
            "script: {} events, {} marks",
            report.events_dispatched,
            report.marks.len()
        );
    }
    Ok(())
}

fn run_msg(args: &MsgArgs) -> Result<()> {
    let socket_path =
        resolve_socket_path(args.socket.as_deref()).context("resolve triton IPC socket path")?;
    let response = match send_command(&socket_path, &args.command) {
        // The lock key must work while the shell is down or restarting: lock
        // without it. A shell that starts finds this lock and watches it.
        Err(err) if matches!(args.command, IpcCommand::Lock) && err.no_shell() => {
            return lock_without_shell(&err);
        }
        sent => sent.with_context(|| format!("send command to {}", socket_path.display()))?,
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&response).context("format IPC response as JSON")?
        );
    } else {
        match &response {
            IpcResponse::Ok {
                data: Some(data), ..
            } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(data).context("format status data as JSON")?
                );
            }
            IpcResponse::Ok {
                message: Some(msg), ..
            } => {
                println!("{msg}");
            }
            IpcResponse::Ok { .. } => {
                println!("ok");
            }
            IpcResponse::Error { message } => {
                anyhow::bail!("{message}");
            }
        }
    }

    if let IpcResponse::Error { message } = response {
        anyhow::bail!("{message}");
    }
    Ok(())
}

/// Become the lock screen, as `triton lock` (with pretend checks in the
/// nested dev session, like the shell's own).
fn lock_without_shell(why: &IpcError) -> Result<()> {
    eprintln!("triton: no shell answered ({why}); locking without it");
    let mut lock = std::process::Command::new(std::env::current_exe()?);
    lock.arg("lock");
    if std::env::var_os(FAKE_SERVICES_ENV).is_some_and(|v| v == "1") {
        lock.arg("--fake-auth");
    }
    Err(std::os::unix::process::CommandExt::exec(&mut lock)).context("start the lock screen")
}

fn run_daemon(args: &DaemonArgs) -> Result<()> {
    init_logging();
    install_panic_hook();

    let socket_path =
        resolve_socket_path(args.socket.as_deref()).context("resolve triton IPC socket path")?;
    let (event_tx, event_rx) = event_channel::<ShellEvent>();
    let _ipc_server = IpcServer::bind(socket_path.clone(), event_tx.clone())
        .with_context(|| format!("bind IPC socket at {}", socket_path.display()))?;

    info!(
        backend = args.backend.as_str(),
        socket = %socket_path.display(),
        "starting triton shell daemon"
    );

    let mut app = TritonShell::new(args.backend);
    // Lets `SetWallpaper` spawn off-thread decode workers that deliver
    // `WallpaperReady`/`WallpaperFailed` back into this same event loop.
    app.set_event_sender(event_tx.clone());

    if args.backend == BackendMode::RealServices
        && let Some(state_home) = triton_services::xdg::state_home()
    {
        app.set_history_path(state_home.join("triton/launcher.json"));
        app.set_wallpaper_file(state_home.join("triton/wallpaper"));
        app.set_dnd_file(state_home.join("triton/dnd"));
        app.set_calendars_file(state_home.join("triton/calendars"));
        app.set_weather_file(state_home.join("triton/weather"));
    }
    if args.backend == BackendMode::RealServices
        && let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
    {
        app.set_lock_notes(triton::notice_apps::lock_file(runtime.as_ref()));
    }
    // After the wallpaper, whose colours the choices may build on.
    if args.backend == BackendMode::RealServices
        && let Some(config_home) = triton_services::xdg::config_home()
    {
        let dir = config_home.join("triton");
        app.set_prefs_file(dir.join("config.kdl"));
        app.set_color_profiles_file(dir.join("color-profiles"));
        watch_prefs(&dir, event_tx.clone());
    }

    // ADR-0004: the only write the host `config.kdl` ever gets, and only under
    // `--real-services`. The fake dev backend never touches niri config, GTK
    // CSS, or host `gsettings`.
    if args.backend == BackendMode::RealServices {
        install_niri_config(&app);
        configure_theme_sync(&mut app);
        app.use_locale_week();
        app.use_locale_units();
    }

    if args.backend == BackendMode::RealServices {
        if std::env::var_os(FAKE_SERVICES_ENV).is_some_and(|v| v == "1") {
            info!("simulating system services");
            app.simulate_services();
        } else {
            connect_services(&mut app, event_tx.clone());
        }
        app.follow_calendars();
        app.follow_color_profiles();
        app.follow_weather();
        // Simulated services must not check the real password either.
        match LockerCommand::this_binary(app.simulates_services()) {
            Ok(locker) => app.set_locker(locker),
            Err(err) => error!(%err, "no lock screen: cannot find this binary"),
        }
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
            app.resume_lock(triton::locker::pid_file(runtime.as_ref()));
        }
    }

    // Live niri IPC only under --real-services; default fake dev mode never
    // touches the host $NIRI_SOCKET.
    let _niri_ipc = if args.backend == BackendMode::RealServices {
        match NiriIpc::connect(event_tx) {
            Ok(ipc) => {
                info!(socket = %ipc.socket_path().display(), "connected to niri IPC");
                app.set_niri_action_sink(ipc.action_sink());
                Some(ipc)
            }
            Err(err) => {
                warn!(error = %err, "niri IPC unavailable; running without compositor integration");
                None
            }
        }
    } else {
        None
    };

    if let Some(address) = std::env::var_os("NOTIFY_SOCKET") {
        app.set_notify_socket(address);
        let usec = std::env::var_os("WATCHDOG_USEC");
        let pid = std::env::var_os("WATCHDOG_PID");
        if let Some(every) =
            triton::ready::watchdog_every(usec.as_deref(), pid.as_deref(), std::process::id())
        {
            app.set_watchdog(every);
        }
    }

    run_with_events(app, event_rx, TritonShell::handle_event)
        .context("triton Wayland event loop exited with error")?;

    Ok(())
}

/// Start the system services and report their events into the shell loop.
///
/// A failure leaves the shell running with the controls it cannot back hidden.
fn connect_services(app: &mut TritonShell, events: EventSender<ShellEvent>) {
    let config = triton_services::Config {
        wayland_socket: triton_services::wayland_socket_from_env(),
        has_locker: true,
        calendar_cache: triton_services::xdg::state_home().map(|home| home.join("triton/calendar")),
        weather_cache: triton_services::xdg::state_home().map(|home| home.join("triton/forecast")),
        ..triton_services::Config::default()
    };
    let sink = move |event| {
        let _ = events.send(ShellEvent::Service(event));
    };
    match triton_services::spawn(config, sink) {
        Ok(handle) => app.set_services(handle),
        Err(err) => error!(%err, "system services failed to start"),
    }
}

/// Take up hand edits to the settings files while running.
fn watch_prefs(dir: &Path, events: EventSender<ShellEvent>) {
    let files = [dir.join("config.kdl"), dir.join("notifications.kdl")];
    let watched = std::fs::create_dir_all(dir).and_then(|()| {
        triton_services::watch_files(&files, move || {
            let _ = events.send(ShellEvent::PrefsEdited);
        })
    });
    if let Err(err) = watched {
        warn!(%err, "hand edits to the settings need a restart");
    }
}

/// ADR-0004 one-time owned-config install at `--real-services` startup.
///
/// A failure degrades blur/xray rules and niri-side colors; it never takes the
/// shell down — the daemon reports it and keeps running.
fn install_niri_config(app: &TritonShell) {
    let Some(config_dir) = niri_config::niri_config_dir() else {
        warn!("HOME/XDG_CONFIG_HOME unset; skipping owned niri config install");
        return;
    };
    let state = app.state();
    let config = config_dir.join("config.kdl");
    let before = std::fs::read_to_string(&config).ok();
    match niri_config::install(
        &config_dir,
        &state.theme.scheme,
        state.theme.variant,
        state.bar_mode,
    ) {
        Ok(()) => info!(dir = %config_dir.display(), "installed owned niri config"),
        Err(err) => {
            error!(dir = %config_dir.display(), error = %err, "owned niri config install failed");
        }
    }
    // An older niri would reject the include and keep the user from the desktop.
    if let Some(before) = before
        && !niri_config::niri_accepts(&config)
        && let Err(err) = niri_config::restore(&config, &before)
    {
        error!(%err, "could not restore the niri config");
    }
}

/// Wire live GTK3/4 `gtk.css`, `triton/colors.kdl`, and `gsettings` syncing
/// under `--real-services`, and perform the initial startup sync.
fn configure_theme_sync(app: &mut TritonShell) {
    let Some(config_root) = triton_services::xdg::config_home() else {
        warn!("HOME/XDG_CONFIG_HOME unset; skipping GTK/gsettings theme sync");
        return;
    };
    let state = app.state();
    if let Err(err) =
        theme_pipeline::write_gtk_css(&config_root, &state.theme.scheme, state.theme.variant)
    {
        error!(dir = %config_root.display(), error = %err, "initial GTK css write failed");
    }
    if let Err(err) = theme_pipeline::apply_gsettings(state.theme.variant, state.backend) {
        warn!(error = %err, "initial gsettings color-scheme update failed");
    }
    app.set_theme_sync(ThemeSyncConfig::real_services(config_root));
}

fn init_logging() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("triton=info,warn"));
    let use_ansi = std::io::stderr().is_terminal();
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(use_ansi)
        .try_init();
}
