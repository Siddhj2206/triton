//! The command line.

use std::path::PathBuf;

use triton::testing::{LevelKey, PanelCommand, PanelKind};
use triton::{BackendMode, CliCommand, DaemonArgs, IpcCommand, parse_args};

fn msg(line: &str) -> IpcCommand {
    let args = std::iter::once("msg").chain(line.split(' '));
    let Ok(CliCommand::Msg(msg)) = parse_args(args) else {
        panic!("{line} did not parse");
    };
    msg.command
}

#[test]
fn the_shell_uses_the_fake_backend_unless_told_otherwise() {
    let daemon = |backend, socket| CliCommand::Daemon(DaemonArgs { backend, socket });
    assert_eq!(
        parse_args(Vec::<&str>::new()).unwrap(),
        daemon(BackendMode::Fake, None)
    );
    assert_eq!(
        parse_args(["--real-services", "--socket", "/tmp/t.sock"]).unwrap(),
        daemon(
            BackendMode::RealServices,
            Some(PathBuf::from("/tmp/t.sock"))
        )
    );
}

#[test]
fn msg_reads_panels_and_keys() {
    assert_eq!(
        msg("panel centre"),
        IpcCommand::Panel {
            panel: PanelKind::Centre,
            action: PanelCommand::Toggle,
            output: None,
        }
    );
    assert_eq!(
        msg("volume 40"),
        IpcCommand::Volume {
            action: LevelKey::Set { value: 40 }
        }
    );
    for bad in ["msg volume 101", "msg panel nothing", "msg", "--nope"] {
        assert!(parse_args(bad.split(' ')).is_err(), "{bad}");
    }
}

#[test]
fn with_no_shell_to_answer_only_lock_goes_ahead_without_it() {
    use std::io::ErrorKind;
    use triton::IpcError;
    let no_socket = IpcError::Io(ErrorKind::NotFound.into());
    assert!(no_socket.no_shell());
    assert!(IpcError::Io(ErrorKind::ConnectionRefused.into()).no_shell());
    assert!(IpcError::Io(ErrorKind::WouldBlock.into()).no_shell());
    assert!(IpcError::ChannelClosed.no_shell());
    assert!(!IpcError::NoRuntimeDir.no_shell());
    assert!(!IpcError::Io(ErrorKind::PermissionDenied.into()).no_shell());
}

/// `triton msg lock` with no shell listening becomes the lock screen. Here it
/// has no compositor to lock either, and every bus points nowhere.
#[test]
#[expect(clippy::disallowed_methods, reason = "a test waits for the binary")]
fn the_lock_key_locks_while_the_shell_is_down() {
    let dir = tempfile::tempdir().expect("tempdir");
    let nowhere = dir.path().join("nowhere");
    let bus = format!("unix:path={}", nowhere.display());
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_triton"))
        .args(["msg", "--socket"])
        .arg(&nowhere)
        .arg("lock")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir.path())
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .env("XDG_STATE_HOME", dir.path())
        .env("WAYLAND_DISPLAY", &nowhere)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus)
        .env("TRITON_FAKE_SERVICES", "1")
        .output()
        .expect("run triton");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(said.contains("locking without it"), "{said}");
    assert!(said.contains("lock screen"), "{said}");
    assert!(!triton::session::locker::pid_file(dir.path()).exists());
}
