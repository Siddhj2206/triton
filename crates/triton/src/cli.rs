//! CLI argument parsing for `triton` daemon and `triton msg` subcommands.

use std::path::PathBuf;

use thiserror::Error;
use triton_design::color::Variant;

use crate::greeter::GreeterOptions;
use crate::headless::{Capture, HeadlessArgs};
use crate::ipc::{
    BarCommand, DndCommand, IpcCommand, LevelKey, MediaKey, OsdCommand, PanelCommand, ThemeCommand,
};
use crate::osd::OsdPayload;
use crate::panel::PanelKind;
use crate::settings::Page;
use crate::state::{BackendMode, BarMode, SurfaceRole};
use crate::switcher::SwitcherStep;

/// Usage text printed for `triton --help`.
pub const USAGE: &str = "\
triton — Triton desktop shell for niri

USAGE:
    triton [--real-services] [--socket <PATH>]
    triton --snap <FILE.png|DIR> [HEADLESS FLAGS]
    triton --tree <FILE.json|DIR|-> [HEADLESS FLAGS]
    triton --script <FILE.json> [--snap ...] [--tree ...]
    triton msg [--socket <PATH>] [--json] <SUBCOMMAND>
    triton lock [--fake-auth]    Lock the session until the password is given
    triton greeter [--demo] [--wallpaper <path>]
                                 The login screen greetd runs
                                 (--fake-auth: no PAM, the password is \"triton\")

DAEMON FLAGS:
    --real-services       Enable live system integrations (default: safe fake dev backend)
    --socket <PATH>       Override Unix socket path (default: $TRITON_SOCKET or $XDG_RUNTIME_DIR/triton.sock)
    -h, --help            Print this help message

HEADLESS FLAGS (offscreen dev loop; always the fake backend, no Wayland):
    --snap <PATH>         Write offscreen EGL PNG snapshot(s) to a file or directory
    --tree <PATH>         Write semantic tree JSON to a file, directory, or `-` for stdout
    --script <PATH>       Replay a timestamped input-event script (JSON `events` array)
    --surface <ROLE>      bar | osd | toasts | quick-settings | launcher | power-menu | notifications | player | clipboard | tray | wallpapers | preview | lock | greeter | wallpaper | all (repeatable; default: bar)
    --variant <V>         dark | light | both (default: dark)
    --mode <MODE>         autohide | pinned | hidden (Bar mode during the run)
    --osd <KIND>          volume | brightness | mic | layout | workspace | battery | track
    --page <NAME>         Settings page to show, such as appearance or bar
    --reveal              Simulate a hover on the Autohide reveal edge (shows islands)
    --scale <N>           Logical to physical scale (default: 1.75)
    --size <WxH>          Logical size of the dev output (default: 1920x1080)
    --settle <MS>         Virtual settle budget before output (default: 800)
    --reduce-motion       Use 120ms linear fades instead of springs
    --transparent         Keep alpha in PNGs instead of a flat backdrop
    --composite           Snap the whole output: the surface in place over the Bar

MSG SUBCOMMANDS:
    status                                 Show daemon status and active surfaces
    bar <autohide|pinned|hidden|toggle>    Change or toggle bar mode
    osd volume <0..100|0..1> [--muted] [--output <NAME>]
    osd brightness <0..100|0..1> [--output <NAME>]
    osd mic <muted|unmuted> [--output <NAME>]
    osd layout <NAME> [--output <NAME>]
    osd workspace <LABEL> [--output <NAME>]
    osd battery <PERCENT> [--output <NAME>]
    osd hide
    quick-settings [show|hide|toggle] [--output <NAME>]
    launcher [show|hide|toggle] [--output <NAME>]
    power-menu [show|hide|toggle] [--output <NAME>]
    notifications [show|hide|toggle] [--output <NAME>]
    player [show|hide|toggle] [--output <NAME>]
    media <play-pause|next|previous>       Media keys; the OSD says what plays
    volume <up|down|mute|0..100>           Volume keys, with the OSD
    brightness <up|down|0..100>            Brightness keys, with the OSD
    mic mute                               Mute or unmute the microphone
    dnd [on|off|toggle]                    Do not disturb
    wallpaper <PATH> [--output <NAME>]     Set wallpaper globally or per output
    theme <dark|light|toggle>              Switch theme variant
    theme reduce-motion <on|off>           Toggle reduced motion
    lock                                   Lock the session
    switcher <next|previous|same-app>      Alt+Tab through the windows
    settings [page]                        Open Settings
    quit                                   Shut down the running daemon
";

/// Errors produced while parsing CLI arguments.
#[derive(Debug, Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum CliError {
    #[error("unknown argument: {0}")]
    UnknownArgument(String),
    #[error("missing value for {0}")]
    MissingValue(String),
    #[error("invalid value for {flag}: {value}")]
    InvalidValue { flag: String, value: String },
    #[error("missing subcommand for `triton msg`")]
    MissingMsgSubcommand,
    #[error("{0} cannot be combined with headless dev flags (--snap/--tree/--script)")]
    IncompatibleWithHeadless(String),
    #[error("{0} only applies to a headless run; pass --snap, --tree, or --script")]
    MissingHeadlessTarget(String),
}

/// Options for running the `triton` daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonArgs {
    pub backend: BackendMode,
    pub socket: Option<PathBuf>,
}

/// Options for running `triton msg`.
#[derive(Debug, Clone, PartialEq)]
pub struct MsgArgs {
    pub socket: Option<PathBuf>,
    pub command: IpcCommand,
    pub json: bool,
}

/// Top-level parsed CLI command.
#[derive(Debug, Clone, PartialEq)]
pub enum CliCommand {
    Daemon(DaemonArgs),
    Msg(MsgArgs),
    /// Offscreen dev loop (`--snap`/`--tree`/`--script`) — no daemon, no Wayland.
    Headless(HeadlessArgs),
    /// `triton greeter`.
    Greeter(GreeterOptions),
    /// `triton lock`.
    Lock {
        fake_auth: bool,
    },
    Help,
}

/// Parse CLI arguments (excluding `argv[0]`).
pub fn parse_args<I, S>(args: I) -> Result<CliCommand, CliError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let tokens: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    let Some(first) = tokens.first().map(String::as_str) else {
        return Ok(CliCommand::Daemon(DaemonArgs {
            backend: BackendMode::Fake,
            socket: None,
        }));
    };

    if matches!(first, "-h" | "--help" | "help") {
        return Ok(CliCommand::Help);
    }

    if first == "msg" {
        return parse_msg_args(&tokens[1..]).map(CliCommand::Msg);
    }

    if first == "greeter" {
        return parse_greeter_args(&tokens[1..]).map(CliCommand::Greeter);
    }

    if first == "lock" {
        return match &tokens[1..] {
            [] => Ok(CliCommand::Lock { fake_auth: false }),
            [flag] if flag == "--fake-auth" => Ok(CliCommand::Lock { fake_auth: true }),
            [other, ..] => Err(CliError::UnknownArgument(other.clone())),
        };
    }

    parse_daemon_args(&tokens)
}

fn parse_greeter_args(tokens: &[String]) -> Result<GreeterOptions, CliError> {
    let mut options = GreeterOptions::default();
    let mut i = 0;
    while let Some(token) = tokens.get(i) {
        let (flag, inline) = match token.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (token.as_str(), None),
        };
        match flag {
            "--demo" if inline.is_none() => options.demo = true,
            "--wallpaper" => {
                let value = flag_value(&mut i, tokens, inline, flag)?;
                options.wallpaper = Some(PathBuf::from(value));
            }
            _ => return Err(CliError::UnknownArgument(token.clone())),
        }
        i += 1;
    }
    Ok(options)
}

/// Fetch a flag's value: inline `--flag=value`, or the next token `--flag v`.
fn flag_value<'a>(
    i: &mut usize,
    tokens: &'a [String],
    inline: Option<&'a str>,
    flag: &str,
) -> Result<&'a str, CliError> {
    if let Some(value) = inline {
        if value.is_empty() {
            return Err(CliError::MissingValue(flag.to_owned()));
        }
        return Ok(value);
    }
    *i += 1;
    tokens
        .get(*i)
        .map(String::as_str)
        .ok_or_else(|| CliError::MissingValue(flag.to_owned()))
}

fn parse_daemon_args(tokens: &[String]) -> Result<CliCommand, CliError> {
    let mut backend = BackendMode::Fake;
    let mut socket = None;
    let mut headless = HeadlessArgs::default();
    let mut saw_headless_modifier: Option<String> = None;
    let mut i = 0;
    while i < tokens.len() {
        let arg = tokens[i].as_str();
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (arg, None),
        };
        match name {
            "--real-services" => {
                backend = BackendMode::RealServices;
            }
            "--socket" => {
                socket = Some(PathBuf::from(flag_value(&mut i, tokens, inline, name)?));
            }
            _ => {
                let matched = parse_headless_flag(
                    &mut i,
                    tokens,
                    name,
                    inline,
                    &mut headless,
                    &mut saw_headless_modifier,
                )?;
                if !matched {
                    return Err(CliError::UnknownArgument(name.to_owned()));
                }
            }
        }
        i += 1;
    }

    let headless_requested =
        headless.snap.is_some() || headless.tree.is_some() || headless.script.is_some();
    if !headless_requested {
        if let Some(flag) = saw_headless_modifier {
            return Err(CliError::MissingHeadlessTarget(flag));
        }
        return Ok(CliCommand::Daemon(DaemonArgs { backend, socket }));
    }
    if backend == BackendMode::RealServices {
        return Err(CliError::IncompatibleWithHeadless(
            "--real-services".to_owned(),
        ));
    }
    if socket.is_some() {
        return Err(CliError::IncompatibleWithHeadless("--socket".to_owned()));
    }
    Ok(CliCommand::Headless(headless))
}

/// Parse one headless dev flag (`--snap`, `--tree`, `--script`, and the
/// modifiers that configure them) into `headless`. Returns `false` when
/// `name` is not a headless flag so the caller can report it as unknown.
/// `saw_modifier` records the first modifier flag seen so a bare
/// `triton --surface bar` can fail with a targeted error.
fn parse_headless_flag(
    i: &mut usize,
    tokens: &[String],
    name: &str,
    inline: Option<&str>,
    headless: &mut HeadlessArgs,
    saw_modifier: &mut Option<String>,
) -> Result<bool, CliError> {
    let mut modifier = || {
        saw_modifier.get_or_insert_with(|| name.to_owned());
    };
    match name {
        "--snap" => {
            headless.snap = Some(PathBuf::from(flag_value(i, tokens, inline, name)?));
        }
        "--tree" => {
            headless.tree = Some(PathBuf::from(flag_value(i, tokens, inline, name)?));
        }
        "--script" => {
            headless.script = Some(PathBuf::from(flag_value(i, tokens, inline, name)?));
        }
        "--surface" => {
            headless
                .surfaces
                .extend(parse_surface_flag(flag_value(i, tokens, inline, name)?)?);
            modifier();
        }
        "--variant" => {
            headless.variants = parse_variant_flag(flag_value(i, tokens, inline, name)?)?;
            modifier();
        }
        "--mode" => {
            headless.bar_mode = Some(parse_mode_flag(flag_value(i, tokens, inline, name)?)?);
            modifier();
        }
        "--osd" => {
            headless.osd = Some(parse_osd_flag(flag_value(i, tokens, inline, name)?)?);
            modifier();
        }
        "--scale" => {
            let raw = flag_value(i, tokens, inline, name)?;
            headless.scale = raw.parse::<f32>().map_err(|_| CliError::InvalidValue {
                flag: name.to_owned(),
                value: raw.to_owned(),
            })?;
            if headless.scale <= 0.0 || !headless.scale.is_finite() {
                return Err(CliError::InvalidValue {
                    flag: name.to_owned(),
                    value: raw.to_owned(),
                });
            }
            modifier();
        }
        "--size" => {
            headless.size = Some(parse_size_flag(flag_value(i, tokens, inline, name)?)?);
            modifier();
        }
        "--settle" => {
            let raw = flag_value(i, tokens, inline, name)?;
            headless.settle_ms = raw.parse::<u64>().map_err(|_| CliError::InvalidValue {
                flag: name.to_owned(),
                value: raw.to_owned(),
            })?;
            modifier();
        }
        "--reduce-motion" => {
            headless.reduce_motion = true;
            modifier();
        }
        "--page" => {
            let name_given = flag_value(i, tokens, inline, name)?;
            headless.settings_page =
                Some(
                    Page::from_name(name_given).ok_or_else(|| CliError::InvalidValue {
                        flag: "--page".to_owned(),
                        value: name_given.to_owned(),
                    })?,
                );
            modifier();
        }
        "--reveal" => {
            headless.reveal = true;
            modifier();
        }
        "--composite" => {
            headless.capture = Capture::Output;
            modifier();
        }
        "--transparent" => {
            headless.transparent = true;
            modifier();
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `--surface bar|osd|quick-settings|wallpaper|all`; `all` expands in `surfaces()` order.
fn parse_surface_flag(raw: &str) -> Result<Vec<SurfaceRole>, CliError> {
    match raw {
        "all" => Ok(vec![
            SurfaceRole::Background,
            SurfaceRole::Bar,
            SurfaceRole::Osd,
            SurfaceRole::Panel(PanelKind::QuickSettings),
            SurfaceRole::Panel(PanelKind::Launcher),
            SurfaceRole::Panel(PanelKind::PowerMenu),
            SurfaceRole::Toasts,
            SurfaceRole::Screenshot,
            SurfaceRole::Panel(PanelKind::Notifications),
            SurfaceRole::Panel(PanelKind::Media),
            SurfaceRole::Panel(PanelKind::Clipboard),
            SurfaceRole::Panel(PanelKind::Tray),
            SurfaceRole::Panel(PanelKind::Wallpapers),
            SurfaceRole::Panel(PanelKind::Auth),
            SurfaceRole::Preview,
            SurfaceRole::Switcher,
            SurfaceRole::Lock,
            SurfaceRole::Greeter,
            SurfaceRole::Settings,
        ]),
        "bar" => Ok(vec![SurfaceRole::Bar]),
        "osd" => Ok(vec![SurfaceRole::Osd]),
        "toasts" => Ok(vec![SurfaceRole::Toasts]),
        "screenshot" => Ok(vec![SurfaceRole::Screenshot]),
        "preview" => Ok(vec![SurfaceRole::Preview]),
        "switcher" => Ok(vec![SurfaceRole::Switcher]),
        "lock" => Ok(vec![SurfaceRole::Lock]),
        "greeter" => Ok(vec![SurfaceRole::Greeter]),
        "settings" => Ok(vec![SurfaceRole::Settings]),
        "wallpaper" | "background" => Ok(vec![SurfaceRole::Background]),
        other => PanelKind::from_name(other)
            .map(|kind| vec![SurfaceRole::Panel(kind)])
            .ok_or_else(|| CliError::InvalidValue {
                flag: "--surface".to_owned(),
                value: other.to_owned(),
            }),
    }
}

fn parse_variant_flag(raw: &str) -> Result<Vec<Variant>, CliError> {
    match raw {
        "dark" => Ok(vec![Variant::Dark]),
        "light" => Ok(vec![Variant::Light]),
        "both" => Ok(vec![Variant::Dark, Variant::Light]),
        other => Err(CliError::InvalidValue {
            flag: "--variant".to_owned(),
            value: other.to_owned(),
        }),
    }
}

fn parse_mode_flag(raw: &str) -> Result<BarMode, CliError> {
    match raw {
        "autohide" => Ok(BarMode::Autohide),
        "pinned" => Ok(BarMode::Pinned),
        "hidden" => Ok(BarMode::Hidden),
        other => Err(CliError::InvalidValue {
            flag: "--mode".to_owned(),
            value: other.to_owned(),
        }),
    }
}

/// `--osd <kind>`: a canned payload so the OSD pill has something to show.
fn parse_osd_flag(raw: &str) -> Result<OsdPayload, CliError> {
    match raw {
        "volume" => Ok(OsdPayload::Volume {
            level: 0.65,
            muted: false,
        }),
        "volume-muted" | "muted" => Ok(OsdPayload::Volume {
            level: 0.65,
            muted: true,
        }),
        "brightness" => Ok(OsdPayload::Brightness { level: 0.7 }),
        "mic" => Ok(OsdPayload::Mic { muted: true }),
        "layout" => Ok(OsdPayload::KeyboardLayout {
            name: "English (US)".to_owned(),
        }),
        "workspace" => Ok(OsdPayload::Workspace {
            label: "3".to_owned(),
        }),
        "battery" => Ok(OsdPayload::LowBattery {
            percent: 14,
            minutes: Some(40),
        }),
        "track" => Ok(OsdPayload::Track {
            title: "Triton Rising".to_owned(),
            artist: "The Moons".to_owned(),
            playing: true,
        }),
        other => Err(CliError::InvalidValue {
            flag: "--osd".to_owned(),
            value: other.to_owned(),
        }),
    }
}

/// `--size 1920x1080` -> `(1920, 1080)`.
fn parse_size_flag(raw: &str) -> Result<(u32, u32), CliError> {
    let invalid = || CliError::InvalidValue {
        flag: "--size".to_owned(),
        value: raw.to_owned(),
    };
    let (w, h) = raw.split_once(['x', 'X']).ok_or_else(invalid)?;
    let w = w.parse::<u32>().map_err(|_| invalid())?;
    let h = h.parse::<u32>().map_err(|_| invalid())?;
    if w == 0 || h == 0 {
        return Err(invalid());
    }
    Ok((w, h))
}

fn parse_msg_args(tokens: &[String]) -> Result<MsgArgs, CliError> {
    let mut socket = None;
    let mut json = false;
    let mut i = 0;

    while i < tokens.len() {
        match tokens[i].as_str() {
            "--socket" => {
                let value = tokens
                    .get(i + 1)
                    .ok_or_else(|| CliError::MissingValue("--socket".to_owned()))?;
                socket = Some(PathBuf::from(value));
                i += 2;
            }
            arg if arg.starts_with("--socket=") => {
                let value = &arg["--socket=".len()..];
                if value.is_empty() {
                    return Err(CliError::MissingValue("--socket".to_owned()));
                }
                socket = Some(PathBuf::from(value));
                i += 1;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            _ => break,
        }
    }

    let rest = &tokens[i..];
    let Some(sub) = rest.first().map(String::as_str) else {
        return Err(CliError::MissingMsgSubcommand);
    };

    let command = match sub {
        "status" => {
            ensure_no_extra(&rest[1..])?;
            IpcCommand::Status
        }
        "lock" => {
            ensure_no_extra(&rest[1..])?;
            IpcCommand::Lock
        }
        "quit" => {
            ensure_no_extra(&rest[1..])?;
            IpcCommand::Quit
        }
        "switcher" => parse_switcher_command(&rest[1..])?,
        "settings" => {
            ensure_no_extra(rest.get(2..).unwrap_or_default())?;
            IpcCommand::Settings {
                page: rest.get(1).cloned(),
            }
        }
        "bar" => parse_bar_command(&rest[1..])?,
        "osd" => parse_osd_command(&rest[1..])?,
        name if PanelKind::from_name(name).is_some() => {
            let kind = PanelKind::from_name(name).ok_or(CliError::MissingMsgSubcommand)?;
            parse_panel_command(kind, &rest[1..])?
        }
        "wallpaper" => parse_wallpaper_command(&rest[1..])?,
        "theme" => parse_theme_command(&rest[1..])?,
        "dnd" => parse_dnd_command(&rest[1..])?,
        "media" => parse_media_command(&rest[1..])?,
        "volume" => IpcCommand::Volume {
            action: parse_level_key("volume", &rest[1..])?,
        },
        "brightness" => match parse_level_key("brightness", &rest[1..])? {
            LevelKey::Mute => {
                return Err(CliError::InvalidValue {
                    flag: "brightness".to_owned(),
                    value: "mute".to_owned(),
                });
            }
            action => IpcCommand::Brightness { action },
        },
        "mic" => match rest.get(1).map(String::as_str) {
            Some("mute") => {
                ensure_no_extra(&rest[2..])?;
                IpcCommand::MicMute
            }
            _ => return Err(CliError::MissingValue("mic mute".to_owned())),
        },
        other => return Err(CliError::UnknownArgument(other.to_owned())),
    };

    Ok(MsgArgs {
        socket,
        command,
        json,
    })
}

fn parse_switcher_command(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let Some(word) = tokens.first() else {
        return Err(CliError::MissingMsgSubcommand);
    };
    ensure_no_extra(&tokens[1..])?;
    let step = match word.as_str() {
        "next" => SwitcherStep::Next,
        "previous" => SwitcherStep::Previous,
        "same-app" => SwitcherStep::SameApp,
        _ => return Err(CliError::UnknownArgument(word.clone())),
    };
    Ok(IpcCommand::Switcher { step })
}

fn parse_bar_command(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let action_str = tokens
        .first()
        .ok_or_else(|| CliError::MissingValue("bar <autohide|pinned|hidden|toggle>".to_owned()))?;
    ensure_no_extra(&tokens[1..])?;
    let action = match action_str.as_str() {
        "autohide" => BarCommand::Autohide,
        "pinned" => BarCommand::Pinned,
        "hidden" => BarCommand::Hidden,
        "toggle" => BarCommand::Toggle,
        other => {
            return Err(CliError::InvalidValue {
                flag: "bar".to_owned(),
                value: other.to_owned(),
            });
        }
    };
    Ok(IpcCommand::Bar { action })
}

/// `volume|brightness <up|down|mute|0..100>`.
fn parse_level_key(name: &str, tokens: &[String]) -> Result<LevelKey, CliError> {
    let word = tokens
        .first()
        .ok_or_else(|| CliError::MissingValue(format!("{name} <up|down|0..100>")))?;
    ensure_no_extra(&tokens[1..])?;
    match word.as_str() {
        "up" => Ok(LevelKey::Up),
        "down" => Ok(LevelKey::Down),
        "mute" => Ok(LevelKey::Mute),
        other => other
            .parse()
            .ok()
            .filter(|value| *value <= 100)
            .map(|value| LevelKey::Set { value })
            .ok_or_else(|| CliError::InvalidValue {
                flag: name.to_owned(),
                value: other.to_owned(),
            }),
    }
}

/// `media <play-pause|next|previous>`.
fn parse_media_command(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let action = match tokens.first().map(String::as_str) {
        Some("play-pause") => MediaKey::PlayPause,
        Some("next") => MediaKey::Next,
        Some("previous") => MediaKey::Previous,
        Some(other) => {
            return Err(CliError::InvalidValue {
                flag: "media".to_owned(),
                value: other.to_owned(),
            });
        }
        None => {
            return Err(CliError::MissingValue(
                "media <play-pause|next|previous>".to_owned(),
            ));
        }
    };
    ensure_no_extra(&tokens[1..])?;
    Ok(IpcCommand::Media { action })
}

/// `dnd [on|off|toggle]`; bare means toggle.
fn parse_dnd_command(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let action = match tokens.first().map(String::as_str) {
        Some("on") => DndCommand::On,
        Some("off") => DndCommand::Off,
        Some("toggle") | None => DndCommand::Toggle,
        Some(other) => {
            return Err(CliError::InvalidValue {
                flag: "dnd".to_owned(),
                value: other.to_owned(),
            });
        }
    };
    ensure_no_extra(tokens.get(1..).unwrap_or_default())?;
    Ok(IpcCommand::Dnd { action })
}

/// `<panel> [show|hide|toggle] [--output <NAME>]`; bare means toggle.
fn parse_panel_command(panel: PanelKind, tokens: &[String]) -> Result<IpcCommand, CliError> {
    let (action, rest) = match tokens.first().map(String::as_str) {
        Some("show") => (PanelCommand::Show, &tokens[1..]),
        Some("hide") => (PanelCommand::Hide, &tokens[1..]),
        Some("toggle") => (PanelCommand::Toggle, &tokens[1..]),
        _ => (PanelCommand::Toggle, tokens),
    };
    let output = parse_optional_output(rest)?;
    Ok(IpcCommand::Panel {
        panel,
        action,
        output,
    })
}

fn parse_osd_command(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let kind = tokens
        .first()
        .ok_or_else(|| CliError::MissingValue("osd <kind>".to_owned()))?;
    match kind.as_str() {
        "hide" => {
            ensure_no_extra(&tokens[1..])?;
            Ok(IpcCommand::Osd {
                action: OsdCommand::Hide,
            })
        }
        "volume" => parse_osd_volume(&tokens[1..]),
        "brightness" => {
            let raw = tokens
                .get(1)
                .ok_or_else(|| CliError::MissingValue("osd brightness <level>".to_owned()))?;
            let level = parse_normalized_level("osd brightness", raw)?;
            let output = parse_optional_output(&tokens[2..])?;
            Ok(IpcCommand::Osd {
                action: OsdCommand::Show {
                    payload: OsdPayload::Brightness { level },
                    output,
                },
            })
        }
        "mic" => {
            let raw = tokens
                .get(1)
                .ok_or_else(|| CliError::MissingValue("osd mic <muted|unmuted>".to_owned()))?;
            let muted = match raw.as_str() {
                "muted" | "on" | "true" => true,
                "unmuted" | "off" | "false" => false,
                other => {
                    return Err(CliError::InvalidValue {
                        flag: "osd mic".to_owned(),
                        value: other.to_owned(),
                    });
                }
            };
            let output = parse_optional_output(&tokens[2..])?;
            Ok(IpcCommand::Osd {
                action: OsdCommand::Show {
                    payload: OsdPayload::Mic { muted },
                    output,
                },
            })
        }
        "layout" => {
            let name = tokens
                .get(1)
                .ok_or_else(|| CliError::MissingValue("osd layout <name>".to_owned()))?
                .clone();
            let output = parse_optional_output(&tokens[2..])?;
            Ok(IpcCommand::Osd {
                action: OsdCommand::Show {
                    payload: OsdPayload::KeyboardLayout { name },
                    output,
                },
            })
        }
        "workspace" => {
            let label = tokens
                .get(1)
                .ok_or_else(|| CliError::MissingValue("osd workspace <label>".to_owned()))?
                .clone();
            let output = parse_optional_output(&tokens[2..])?;
            Ok(IpcCommand::Osd {
                action: OsdCommand::Show {
                    payload: OsdPayload::Workspace { label },
                    output,
                },
            })
        }
        "battery" => {
            let raw = tokens
                .get(1)
                .ok_or_else(|| CliError::MissingValue("osd battery <percent>".to_owned()))?;
            let percent = raw.parse::<u8>().map_err(|_| CliError::InvalidValue {
                flag: "osd battery".to_owned(),
                value: raw.clone(),
            })?;
            let output = parse_optional_output(&tokens[2..])?;
            Ok(IpcCommand::Osd {
                action: OsdCommand::Show {
                    payload: OsdPayload::LowBattery {
                        percent,
                        minutes: None,
                    },
                    output,
                },
            })
        }
        other => Err(CliError::UnknownArgument(other.to_owned())),
    }
}

fn parse_osd_volume(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let raw = tokens
        .first()
        .ok_or_else(|| CliError::MissingValue("osd volume <level>".to_owned()))?;
    let level = parse_normalized_level("osd volume", raw)?;
    let mut muted = false;
    let mut output = None;
    let mut i = 1;
    while i < tokens.len() {
        match tokens[i].as_str() {
            "--muted" => {
                muted = true;
                i += 1;
            }
            "--output" => {
                let out = tokens
                    .get(i + 1)
                    .ok_or_else(|| CliError::MissingValue("--output".to_owned()))?;
                output = Some(out.clone());
                i += 2;
            }
            other => return Err(CliError::UnknownArgument(other.to_owned())),
        }
    }
    Ok(IpcCommand::Osd {
        action: OsdCommand::Show {
            payload: OsdPayload::Volume { level, muted },
            output,
        },
    })
}

fn parse_wallpaper_command(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let path = tokens
        .first()
        .ok_or_else(|| CliError::MissingValue("wallpaper <path>".to_owned()))?;
    let output = parse_optional_output(&tokens[1..])?;
    Ok(IpcCommand::Wallpaper {
        path: PathBuf::from(path),
        output,
    })
}

fn parse_theme_command(tokens: &[String]) -> Result<IpcCommand, CliError> {
    let action_str = tokens.first().ok_or_else(|| {
        CliError::MissingValue("theme <dark|light|toggle|reduce-motion>".to_owned())
    })?;
    let action = match action_str.as_str() {
        "dark" => {
            ensure_no_extra(&tokens[1..])?;
            ThemeCommand::Dark
        }
        "light" => {
            ensure_no_extra(&tokens[1..])?;
            ThemeCommand::Light
        }
        "toggle" => {
            ensure_no_extra(&tokens[1..])?;
            ThemeCommand::ToggleVariant
        }
        "reduce-motion" => {
            let raw = tokens
                .get(1)
                .ok_or_else(|| CliError::MissingValue("theme reduce-motion <on|off>".to_owned()))?;
            ensure_no_extra(&tokens[2..])?;
            let enabled = match raw.as_str() {
                "on" | "true" | "1" => true,
                "off" | "false" | "0" => false,
                other => {
                    return Err(CliError::InvalidValue {
                        flag: "theme reduce-motion".to_owned(),
                        value: other.to_owned(),
                    });
                }
            };
            ThemeCommand::ReduceMotion { enabled }
        }
        other => {
            return Err(CliError::InvalidValue {
                flag: "theme".to_owned(),
                value: other.to_owned(),
            });
        }
    };
    Ok(IpcCommand::Theme { action })
}

fn parse_normalized_level(flag: &str, raw: &str) -> Result<f32, CliError> {
    let value = raw.parse::<f32>().map_err(|_| CliError::InvalidValue {
        flag: flag.to_owned(),
        value: raw.to_owned(),
    })?;
    if !value.is_finite() || value < 0.0 || value > 100.0 {
        return Err(CliError::InvalidValue {
            flag: flag.to_owned(),
            value: raw.to_owned(),
        });
    }
    if value > 1.0 {
        Ok((value / 100.0).clamp(0.0, 1.0))
    } else {
        Ok(value)
    }
}

fn parse_optional_output(tokens: &[String]) -> Result<Option<String>, CliError> {
    match tokens {
        [] => Ok(None),
        [flag, value] if flag == "--output" => Ok(Some(value.clone())),
        [flag] if flag == "--output" => Err(CliError::MissingValue("--output".to_owned())),
        [first, ..] => Err(CliError::UnknownArgument(first.clone())),
    }
}

fn ensure_no_extra(tokens: &[String]) -> Result<(), CliError> {
    if let Some(first) = tokens.first() {
        return Err(CliError::UnknownArgument(first.clone()));
    }
    Ok(())
}
