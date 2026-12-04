//! Switching from one panel to another while the first is still open, with
//! every surface laid out each frame as the live runtime does.

use std::collections::HashMap;
use std::time::Duration;

use triton::SurfaceId;
use triton::testing::{CentreMsg, CentreView};
use triton::{BackendMode, ShellMessage, TritonShell};
use triton_engine::{HeadlessSession, ShellApp, SurfaceSize};

type Sessions = HashMap<String, (SurfaceId, SurfaceSize, HeadlessSession<ShellMessage>)>;

/// Render each surface, and keep rendering one the shell has dropped while
/// its exit plays, as the runtime does.
fn frames(shell: &mut TritonShell, sessions: &mut Sessions, count: usize) {
    for _ in 0..count {
        for (id, spec) in shell.surfaces() {
            sessions
                .entry(format!("{id:?}"))
                .or_insert_with(|| (id, spec.sizing, HeadlessSession::new((1920.0, 1080.0), 1.0)))
                .1 = spec.sizing;
        }
        for (id, sizing, session) in sessions.values_mut() {
            session.advance(Duration::from_millis(16));
            session.render_surface(shell, *id, *sizing);
        }
    }
}

fn send(shell: &mut TritonShell, namespace: &str, msg: ShellMessage) {
    let (id, _) = shell
        .surfaces()
        .into_iter()
        .find(|(_, spec)| spec.namespace == namespace)
        .expect("surface");
    let now = std::time::Instant::now();
    let _ = shell.update(id, msg, now);
}

#[test]
fn opening_quick_settings_over_the_centre_panel() {
    for view in [CentreView::Weather, CentreView::Calendar, CentreView::Music] {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut sessions = HashMap::new();
        frames(&mut shell, &mut sessions, 3);
        send(
            &mut shell,
            "triton-bar",
            ShellMessage::Centre(CentreMsg::Island(view)),
        );
        frames(&mut shell, &mut sessions, 20);
        send(&mut shell, "triton-bar", ShellMessage::StatusPillClicked);
        frames(&mut shell, &mut sessions, 60);
        send(
            &mut shell,
            "triton-bar",
            ShellMessage::NotificationBellClicked,
        );
        frames(&mut shell, &mut sessions, 60);
        send(
            &mut shell,
            "triton-bar",
            ShellMessage::Centre(CentreMsg::Island(view)),
        );
        frames(&mut shell, &mut sessions, 60);
    }
}

/// Quick Settings, then the notifications: one glass turns into the other,
/// on the one surface they share, with nothing torn down between.
#[test]
fn one_popout_turns_into_another_on_the_same_surface() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut sessions = HashMap::new();
    frames(&mut shell, &mut sessions, 3);
    send(&mut shell, "triton-bar", ShellMessage::StatusPillClicked);
    frames(&mut shell, &mut sessions, 10);
    send(
        &mut shell,
        "triton-bar",
        ShellMessage::NotificationBellClicked,
    );
    let popouts: Vec<_> = shell
        .surfaces()
        .into_iter()
        .filter(|(id, _)| id.role == triton::testing::SurfaceRole::Popout)
        .collect();
    assert_eq!(popouts.len(), 1);
    let panel = shell.state().panel.as_ref().expect("open");
    assert!(panel.is_open());
    assert_eq!(panel.kind(), triton::testing::PanelKind::Notifications);
    frames(&mut shell, &mut sessions, 30);
}
