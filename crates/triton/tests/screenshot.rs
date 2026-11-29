//! The screenshot card, driven at the `TritonShell` seam.

use std::path::PathBuf;
use std::time::Instant;

use triton::{
    BackendMode, NiriAction, SCREENSHOT_HOLD, ShellEvent, ShellMessage, ShotMsg, SurfaceId,
    SurfaceRole, TimerTag, TritonShell,
};
use triton_engine::{AppCommand, ShellApp};
use triton_services::{Event, Notification};

fn taken() -> (TritonShell, Instant) {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let now = Instant::now();
    let path = PathBuf::from("/shots/one.png");
    let _ = shell.handle_event(ShellEvent::ScreenshotTaken(Some(path)), now);
    (shell, now)
}

fn card(shell: &TritonShell) -> Option<SurfaceId> {
    shell
        .surfaces()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| id.role == SurfaceRole::Screenshot)
}

#[test]
fn the_pointer_pauses_the_card_and_leaving_resumes_it() {
    let (mut shell, now) = taken();
    let id = card(&shell).expect("mounted");
    let tag = TimerTag::ScreenshotHide.to_u32();
    let held = shell.on_pointer_enter(id, (10.0, 10.0), now);
    assert!(held.contains(&AppCommand::PauseTimer(tag)));
    let released = shell.on_pointer_leave(id, now + SCREENSHOT_HOLD);
    assert!(released.contains(&AppCommand::ResumeTimer(tag)));

    let _ = shell.on_timer(tag, now);
    let later = now + SCREENSHOT_HOLD;
    let _ = shell.on_timer(TimerTag::ScreenshotReap.to_u32(), later);
    assert_eq!(card(&shell), None);
}

#[test]
fn show_folder_opens_the_directory_and_dismisses() {
    let (mut shell, now) = taken();
    let id = card(&shell).expect("mounted");
    let msg = ShellMessage::Screenshot(ShotMsg::ShowFolder);
    let cmds = shell.update(id, msg, now);
    assert_eq!(
        shell.sent_actions(),
        [NiriAction::Spawn(vec![
            "xdg-open".to_owned(),
            "/shots".to_owned()
        ])]
    );
    assert!(cmds.iter().any(|c| matches!(
        c,
        AppCommand::ScheduleTimer { tag, .. } if *tag == TimerTag::ScreenshotReap.to_u32()
    )));
}

#[test]
fn niri_s_own_notification_does_not_become_a_second_card() {
    let (mut shell, now) = taken();
    let mut note = triton_services::fake::notifications().remove(0);
    note = Notification {
        app_name: "niri".to_owned(),
        summary: "Screenshot captured".to_owned(),
        ..note
    };
    let event = ShellEvent::Service(Event::Notified(Box::new(note)));
    let _ = shell.handle_event(event, now);
    assert!(
        shell
            .surfaces()
            .iter()
            .all(|(id, _)| id.role != SurfaceRole::Toasts)
    );
}
