//! The command line.

use std::path::PathBuf;

use triton::{
    BackendMode, CliCommand, DaemonArgs, IpcCommand, LevelKey, PanelCommand, PanelKind, parse_args,
};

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
