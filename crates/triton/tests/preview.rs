//! The workspace preview: resting on a number in the Bar shows its windows.

use std::time::Duration;

use triton::{
    BackendMode, NiriAction, PREVIEW_DWELL, PREVIEW_LINGER, PanelKind, PreviewMsg, ShellEvent,
    ShellMessage, SurfaceId, SurfaceRole, TimerTag, TritonShell,
};
use triton_engine::{AppCommand, HeadlessSession, ShellApp};

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
    bar: SurfaceId,
}

impl Rig {
    fn new() -> Self {
        let shell = TritonShell::new(BackendMode::Fake);
        let bar = shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == SurfaceRole::Bar)
            .expect("bar mounted")
            .0;
        let session = HeadlessSession::new((1920.0, 1080.0), 1.0);
        Self {
            shell,
            session,
            bar,
        }
    }

    fn send(&mut self, msg: PreviewMsg) -> Vec<AppCommand<SurfaceId>> {
        let now = self.session.now();
        self.shell.update(self.bar, ShellMessage::Preview(msg), now)
    }

    fn fire(&mut self, tag: TimerTag, after: Duration) {
        self.session.advance(after);
        let _ = self.shell.on_timer(tag.to_u32(), self.session.now());
    }

    /// Rest on the number of workspace `id` until its preview opens.
    fn rest_on(&mut self, id: u64) {
        let cmds = self.send(PreviewMsg::Pill(id, true));
        assert!(cmds.contains(&AppCommand::ScheduleTimer {
            tag: TimerTag::PreviewShow.to_u32(),
            delay: PREVIEW_DWELL,
        }));
        self.fire(TimerTag::PreviewShow, PREVIEW_DWELL);
    }

    fn preview(&self) -> Option<(SurfaceId, triton_engine::SurfaceSpec)> {
        self.shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == SurfaceRole::Preview)
    }

    /// Whether an element keyed `key` is in the preview.
    fn shows(&mut self, key: &str) -> bool {
        let (id, spec) = self.preview().expect("preview open");
        self.session
            .render_surface(&mut self.shell, id, spec.sizing);
        self.session.advance(Duration::from_secs(1));
        self.session
            .render_surface(&mut self.shell, id, spec.sizing);
        self.session.hit_rect(key).is_some()
    }
}

#[test]
fn resting_on_a_number_shows_its_windows_until_the_pointer_goes() {
    let mut rig = Rig::new();
    rig.rest_on(2);
    assert!(rig.shows("preview-window-20"));
    assert!(!rig.shows("preview-window-10"), "that one is elsewhere");

    // Crossing over to the preview keeps it.
    let cmds = rig.send(PreviewMsg::Pill(2, false));
    assert!(cmds.contains(&AppCommand::ScheduleTimer {
        tag: TimerTag::PreviewHide.to_u32(),
        delay: PREVIEW_LINGER,
    }));
    let cmds = rig.send(PreviewMsg::Card(true));
    assert!(cmds.contains(&AppCommand::CancelTimer(TimerTag::PreviewHide.to_u32())));
    assert!(rig.preview().is_some());

    let _ = rig.send(PreviewMsg::Card(false));
    rig.fire(TimerTag::PreviewHide, PREVIEW_LINGER);
    assert!(rig.preview().is_none());
}

#[test]
fn passing_over_a_number_or_an_empty_workspace_shows_nothing() {
    let mut rig = Rig::new();
    let _ = rig.send(PreviewMsg::Pill(2, true));
    let cmds = rig.send(PreviewMsg::Pill(2, false));
    assert!(cmds.contains(&AppCommand::CancelTimer(TimerTag::PreviewShow.to_u32())));
    rig.fire(TimerTag::PreviewShow, PREVIEW_DWELL);
    assert!(rig.preview().is_none());

    rig.rest_on(3);
    assert!(rig.preview().is_none());
}

#[test]
fn clicking_a_window_goes_to_it() {
    let mut rig = Rig::new();
    rig.rest_on(2);
    let _ = rig.send(PreviewMsg::Focus(20));
    assert_eq!(rig.shell.sent_actions(), [NiriAction::FocusWindow(20)]);
    assert!(rig.preview().is_none());
}

#[test]
fn a_panel_or_an_emptied_workspace_closes_it() {
    let mut rig = Rig::new();
    rig.rest_on(2);
    let now = rig.session.now();
    let _ = rig
        .shell
        .update(rig.bar, ShellMessage::StatusPillClicked, now);
    assert!(rig.preview().is_none());
    assert!(
        rig.shell
            .surfaces()
            .iter()
            .any(|(id, _)| id.role == SurfaceRole::Panel(PanelKind::QuickSettings))
    );

    let mut rig = Rig::new();
    rig.rest_on(2);
    let now = rig.session.now();
    let _ = rig
        .shell
        .handle_event(ShellEvent::WindowsUpdated(Vec::new()), now);
    assert!(rig.preview().is_none());
}

#[test]
fn the_autohide_bar_stays_up_under_it() {
    let mut rig = Rig::new();
    rig.rest_on(2);
    assert!(rig.shell.bar().is_revealed(rig.bar.output));
}
