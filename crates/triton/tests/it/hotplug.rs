//! Screens coming and going, through the path a real hotplug takes: the
//! engine's output report (`HeadlessSession` add/remove output), never a
//! shortcut event.

use std::time::Instant;

use triton::testing::{NiriAction, PanelKind, SurfaceRole, SwitcherStep, TrialMsg, WindowInfo};
use triton::{BackendMode, IpcCommand, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton::{settings::DisplayMsg, settings::SettingsMsg};
use triton_engine::{HeadlessSession, OutputInfo, ShellApp};

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
}

fn window(id: u64, focused_at: u128) -> WindowInfo {
    WindowInfo {
        covers_bar: true,
        id,
        title: format!("window {id}"),
        app_id: Some(format!("app{id}")),
        workspace_id: Some(1),
        is_focused: focused_at == 2,
        is_urgent: false,
        is_floating: false,
        focused_at,
    }
}

impl Rig {
    /// Two screens, DP-1 focused, two windows.
    fn new() -> Self {
        let mut rig = Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: HeadlessSession::new((1920.0, 1080.0), 1.0),
        };
        let _ = rig.session.set_outputs(
            &mut rig.shell,
            vec![
                OutputInfo::new("eDP-1", (1920, 1080)),
                OutputInfo::new("DP-1", (2560, 1440)),
            ],
        );
        rig.event(ShellEvent::FocusedOutputChanged(Some("DP-1".to_owned())));
        rig.event(ShellEvent::WindowsUpdated(vec![window(1, 2), window(2, 1)]));
        rig
    }

    fn event(&mut self, event: ShellEvent) {
        let _ = self.shell.handle_event(event, self.session.now());
    }

    fn ipc(&mut self, command: IpcCommand) {
        let (reply, _rx) = std::sync::mpsc::channel();
        self.event(ShellEvent::Ipc { command, reply });
    }

    fn unplug(&mut self, name: &str) {
        let _ = self.session.remove_output(&mut self.shell, name);
    }

    /// Where the surface of `role` is, by output name.
    fn on(&self, role: SurfaceRole) -> Option<String> {
        self.shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == role)
            .and_then(|(_, spec)| spec.output)
    }

    fn surface(&self, role: SurfaceRole) -> Option<SurfaceId> {
        self.shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == role)
    }
}

#[test]
fn alt_tab_still_works_after_its_screen_is_unplugged() {
    let mut rig = Rig::new();
    rig.ipc(IpcCommand::Switcher {
        step: SwitcherStep::Next,
    });
    assert_eq!(rig.on(SurfaceRole::Switcher).as_deref(), Some("DP-1"));

    rig.unplug("DP-1");
    assert_eq!(
        rig.on(SurfaceRole::Switcher).as_deref(),
        Some("eDP-1"),
        "moved to the screen that is left"
    );
    let switcher = rig.surface(SurfaceRole::Switcher).expect("still up");
    let _ = rig
        .shell
        .on_modifiers(switcher, Default::default(), rig.session.now());
    assert_eq!(
        rig.shell.sent_actions().last(),
        Some(&NiriAction::FocusWindow(2))
    );
    let _ = rig.shell.on_surface_removed(switcher, Instant::now());
    assert!(
        rig.shell.state().switcher.is_none(),
        "forgotten once it left"
    );

    // The next Alt+Tab opens again.
    rig.ipc(IpcCommand::Switcher {
        step: SwitcherStep::Next,
    });
    assert_eq!(rig.on(SurfaceRole::Switcher).as_deref(), Some("eDP-1"));
}

#[test]
fn a_switcher_leaving_on_an_unplugged_screen_is_forgotten() {
    let mut rig = Rig::new();
    rig.ipc(IpcCommand::Switcher {
        step: SwitcherStep::Next,
    });
    let switcher = rig.surface(SurfaceRole::Switcher).expect("up");
    let _ = rig
        .shell
        .on_modifiers(switcher, Default::default(), rig.session.now());
    assert!(rig.shell.state().switcher.is_some(), "leaving");

    // The output goes before the surface reports it has left.
    rig.unplug("DP-1");
    let _ = rig.shell.on_surface_removed(switcher, Instant::now());
    assert!(rig.shell.state().switcher.is_none());
    rig.ipc(IpcCommand::Switcher {
        step: SwitcherStep::Next,
    });
    assert!(rig.surface(SurfaceRole::Switcher).is_some(), "opens again");
}

#[test]
fn the_screenshot_card_follows_to_the_screen_left() {
    let mut rig = Rig::new();
    let dir = tempfile::tempdir().expect("tempdir");
    rig.event(ShellEvent::ScreenshotTaken(Some(
        dir.path().join("shot.png"),
    )));
    assert_eq!(rig.on(SurfaceRole::Screenshot).as_deref(), Some("DP-1"));
    rig.unplug("DP-1");
    assert_eq!(rig.on(SurfaceRole::Screenshot).as_deref(), Some("eDP-1"));
}

#[test]
fn a_hotplug_reads_the_screens_again() {
    let mut rig = Rig::new();
    let reads = |rig: &Rig| {
        rig.shell
            .sent_actions()
            .iter()
            .filter(|a| **a == NiriAction::ReadDisplays)
            .count()
    };
    let before = reads(&rig);
    rig.unplug("DP-1");
    assert_eq!(reads(&rig), before + 1, "unplugged");
    let _ = rig
        .session
        .add_output(&mut rig.shell, OutputInfo::new("DP-1", (2560, 1440)));
    assert_eq!(reads(&rig), before + 2, "plugged back");
    // The bar and wallpaper come back on it.
    let on_dp: Vec<SurfaceRole> = rig
        .shell
        .surfaces()
        .into_iter()
        .filter(|(_, spec)| spec.output.as_deref() == Some("DP-1"))
        .map(|(id, _)| id.role)
        .collect();
    assert!(on_dp.contains(&SurfaceRole::Bar));
    assert!(on_dp.contains(&SurfaceRole::Background));
}

#[test]
fn the_keep_question_comes_back_on_the_screen_left() {
    let mut rig = Rig::new();
    rig.ipc(IpcCommand::Settings {
        page: Some("displays".to_owned()),
    });
    let settings = rig.surface(SurfaceRole::Settings).expect("window open");
    for msg in [DisplayMsg::Scale(240), DisplayMsg::Apply] {
        let msg = ShellMessage::Settings(SettingsMsg::Display(msg));
        let _ = rig.shell.update(settings, msg, rig.session.now());
    }
    let asking = SurfaceRole::Panel(PanelKind::KeepDisplay);
    assert_eq!(rig.on(asking).as_deref(), Some("DP-1"));

    rig.unplug("DP-1");
    assert_eq!(rig.on(asking).as_deref(), Some("eDP-1"), "asked again");
    let id = rig.surface(asking).expect("asked");
    let _ = rig
        .shell
        .update(id, ShellMessage::Trial(TrialMsg::Keep), rig.session.now());
    assert!(rig.shell.state().display_trial.is_none());
}
