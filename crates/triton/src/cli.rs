//! The `triton` command line.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use triton_design::color::Variant;

use crate::headless::HeadlessArgs;
use crate::ipc::IpcCommand;
use crate::session::greeter::GreeterOptions;
use crate::session::installer::InstallerOptions;
use crate::session::oobe::OobeOptions;
use crate::state::{BackendMode, SurfaceRole};
use crate::surfaces::osd::OsdPayload;
use crate::surfaces::panel::PanelKind;

/// A desktop shell for niri. With no command, runs the shell.
#[derive(Debug, Parser)]
#[command(name = "triton", version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Sub>,
    /// Use the real system, not the fake development backend.
    #[arg(long)]
    real_services: bool,
    /// IPC socket [default: $TRITON_SOCKET or $XDG_RUNTIME_DIR/triton.sock].
    #[arg(long)]
    socket: Option<PathBuf>,
    #[command(flatten)]
    headless: HeadlessArgs,
}

#[derive(Debug, Subcommand)]
enum Sub {
    /// Tell the running shell to do something.
    Msg(MsgArgs),
    /// Check that niri, its config, PAM and portals are as Triton needs them.
    Doctor,
    /// Set this account up for Triton: niri's config and includes, theming
    /// of GTK and Qt apps, and the service. Safe to run again.
    Init(InitArgs),
    /// Lock the session until the password is given.
    Lock {
        /// No PAM: the password is "triton".
        #[arg(long)]
        fake_auth: bool,
    },
    /// What the lock screen runs to wait for a finger.
    #[command(hide = true)]
    FingerWait { service: String },
    /// The login screen greetd runs.
    Greeter(GreeterOptions),
    /// Mercury's fullscreen Live ISO installer.
    Installer(InstallerOptions),
    /// Mercury's fullscreen First-Boot OOBE.
    Oobe(OobeOptions),
}

/// Options for `triton init`.
#[derive(Debug, Clone, PartialEq, Eq, Args)]
pub struct InitArgs {
    /// Set up an image or package root instead of this account: the seed for
    /// new accounts in ROOT/etc/skel, the service for every user, Qt's session
    /// variable. For image builds; needs no session.
    #[arg(long, value_name = "ROOT")]
    pub root: Option<PathBuf>,
    /// Where Triton is installed under ROOT [default: /usr].
    #[arg(long, requires = "root")]
    pub prefix: Option<PathBuf>,
    /// Start niri's config from this file when there is none, instead of
    /// Triton's starter.
    #[arg(long, value_name = "FILE")]
    pub niri_config: Option<PathBuf>,
    /// Mask other shells' units (DMS, waybar, mako...) that start with the session.
    #[arg(long, conflicts_with = "root")]
    pub replace: bool,
    /// Leave systemd alone.
    #[arg(long)]
    pub no_service: bool,
}

/// Options for running the `triton` daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonArgs {
    pub backend: BackendMode,
    pub socket: Option<PathBuf>,
}

/// Options for running `triton msg`.
#[derive(Debug, Clone, PartialEq, Args)]
pub struct MsgArgs {
    /// IPC socket of the shell to talk to.
    #[arg(long)]
    pub socket: Option<PathBuf>,
    /// Print the whole reply as JSON.
    #[arg(long)]
    pub json: bool,
    #[command(subcommand)]
    pub command: IpcCommand,
}

/// Top-level parsed CLI command.
#[derive(Debug, Clone, PartialEq)]
pub enum CliCommand {
    Daemon(DaemonArgs),
    Msg(MsgArgs),
    Doctor,
    Init(InitArgs),
    /// Offscreen dev loop (`--snap`/`--tree`/`--script`): no daemon, no Wayland.
    Headless(Box<HeadlessArgs>),
    Greeter(GreeterOptions),
    Installer(InstallerOptions),
    Oobe(OobeOptions),
    Lock {
        fake_auth: bool,
    },
    FingerWait {
        service: String,
    },
}

/// Parse the arguments after the program name. `--help` and `--version` come
/// back as errors too; [`clap::Error::exit`] prints either kind.
pub fn parse_args<I, S>(args: I) -> Result<CliCommand, clap::Error>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let argv = std::iter::once(OsString::from("triton")).chain(args.into_iter().map(Into::into));
    let cli = Cli::try_parse_from(argv)?;
    Ok(match cli.command {
        Some(Sub::Msg(args)) => CliCommand::Msg(args),
        Some(Sub::Doctor) => CliCommand::Doctor,
        Some(Sub::Init(args)) => CliCommand::Init(args),
        Some(Sub::Lock { fake_auth }) => CliCommand::Lock { fake_auth },
        Some(Sub::FingerWait { service }) => CliCommand::FingerWait { service },
        Some(Sub::Greeter(options)) => CliCommand::Greeter(options),
        Some(Sub::Installer(options)) => CliCommand::Installer(options),
        Some(Sub::Oobe(options)) => CliCommand::Oobe(options),
        None if cli.headless.has_target() => CliCommand::Headless(Box::new(cli.headless)),
        None => CliCommand::Daemon(DaemonArgs {
            backend: if cli.real_services {
                BackendMode::RealServices
            } else {
                BackendMode::Fake
            },
            socket: cli.socket,
        }),
    })
}

/// `--surface <name>`, as `triton` and its layer namespaces call them.
pub(crate) fn surface_role(raw: &str) -> Result<SurfaceRole, String> {
    Ok(match raw {
        "bar" => SurfaceRole::Bar,
        "osd" => SurfaceRole::Osd,
        "toasts" => SurfaceRole::Toasts,
        "screenshot" => SurfaceRole::Screenshot,
        "preview" => SurfaceRole::Preview,
        "switcher" => SurfaceRole::Switcher,
        "lock" => SurfaceRole::Lock,
        "greeter" => SurfaceRole::Greeter,
        "installer" => SurfaceRole::Installer,
        "oobe" => SurfaceRole::Oobe,
        "settings" => SurfaceRole::Settings,
        "monitor" => SurfaceRole::Monitor,
        "wallpaper" => SurfaceRole::Background,
        other => PanelKind::from_name(other)
            .map(SurfaceRole::Panel)
            .ok_or_else(|| format!("no surface called {other}"))?,
    })
}

pub(crate) fn variant(raw: &str) -> Result<Variant, String> {
    match raw {
        "dark" => Ok(Variant::Dark),
        "light" => Ok(Variant::Light),
        _ => Err("expected dark or light".to_owned()),
    }
}

/// `--osd <kind>`: a canned payload so the OSD pill has something to show.
pub(crate) fn osd_sample(raw: &str) -> Result<OsdPayload, String> {
    Ok(match raw {
        "volume" => OsdPayload::Volume {
            level: 0.65,
            muted: false,
        },
        "muted" => OsdPayload::Volume {
            level: 0.65,
            muted: true,
        },
        "brightness" => OsdPayload::Brightness { level: 0.7 },
        "keyboard-light" => OsdPayload::KeyboardLight { level: 0.67 },
        "mic" => OsdPayload::Mic { muted: true },
        "layout" => OsdPayload::KeyboardLayout {
            name: "English (US)".to_owned(),
        },
        "workspace" => OsdPayload::Workspace {
            label: "3".to_owned(),
        },
        "battery" => OsdPayload::LowBattery {
            percent: 14,
            minutes: Some(40),
        },
        "track" => OsdPayload::Track {
            title: "Triton Rising".to_owned(),
            artist: "The Moons".to_owned(),
            playing: true,
        },
        "caps-lock" => OsdPayload::Toggle {
            what: crate::surfaces::osd::Switch::CapsLock,
            on: true,
        },
        "touchpad" => OsdPayload::Toggle {
            what: crate::surfaces::osd::Switch::Touchpad,
            on: false,
        },
        "power-mode" => OsdPayload::PowerMode {
            mode: crate::surfaces::osd::PowerMode::Performance,
        },
        "output" => OsdPayload::Output {
            name: "WH-1000XM4".to_owned(),
            headphones: true,
        },
        "mic-level" => OsdPayload::MicLevel { level: 0.45 },
        "media-volume" => OsdPayload::MediaVolume { level: 0.8 },
        other => return Err(format!("no OSD sample called {other}")),
    })
}

/// `--size 1920x1080`.
pub(crate) fn size(raw: &str) -> Result<(u32, u32), String> {
    raw.split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|(w, h)| *w > 0 && *h > 0)
        .ok_or_else(|| "expected WIDTHxHEIGHT".to_owned())
}

pub(crate) fn scale(raw: &str) -> Result<f32, String> {
    raw.parse()
        .ok()
        .filter(|scale: &f32| scale.is_finite() && *scale > 0.0)
        .ok_or_else(|| "expected a positive number".to_owned())
}
