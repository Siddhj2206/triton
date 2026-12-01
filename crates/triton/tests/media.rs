//! Media, driven at the `TritonShell` seam: the bar's pill follows the players
//! and the controls reach the right one.

use triton::{
    BackendMode, IpcCommand, MediaKey, MediaMsg, PanelKind, ShellEvent, ShellMessage, SurfaceRole,
    TimerTag, TritonShell,
};
use triton_engine::{AppCommand, HeadlessSession, ShellApp};
use triton_services::{Command, Event, MediaAction, Update, fake};

fn shell() -> (TritonShell, HeadlessSession<ShellMessage>) {
    let shell = TritonShell::new(BackendMode::Fake);
    (shell, HeadlessSession::new((1920.0, 1080.0), 1.0))
}

fn message(shell: &mut TritonShell, session: &HeadlessSession<ShellMessage>, msg: MediaMsg) {
    let (id, _) = shell.surfaces().remove(0);
    let _ = shell.update(id, ShellMessage::Media(msg), session.now());
}

#[test]
fn a_long_pause_leaves_the_bar_and_playing_brings_it_back() {
    let (mut shell, session) = shell();
    message(
        &mut shell,
        &session,
        MediaMsg::Act("fake.player".to_owned(), MediaAction::PlayPause),
    );
    assert!(
        shell
            .state()
            .media
            .on_bar(&shell.state().system.media)
            .is_some()
    );
    let _ = shell.on_timer(TimerTag::MediaFade.to_u32(), session.now());
    assert!(
        shell
            .state()
            .media
            .on_bar(&shell.state().system.media)
            .is_none()
    );

    message(
        &mut shell,
        &session,
        MediaMsg::Act("fake.player".to_owned(), MediaAction::PlayPause),
    );
    assert!(
        shell
            .state()
            .media
            .on_bar(&shell.state().system.media)
            .is_some()
    );
}

#[test]
fn a_media_key_goes_to_the_current_player_and_says_what_plays() {
    let (mut shell, session) = shell();
    message(
        &mut shell,
        &session,
        MediaMsg::Choose("fake.browser".to_owned()),
    );
    let (reply, _) = std::sync::mpsc::channel();
    let command = IpcCommand::Media {
        action: MediaKey::PlayPause,
    };
    let cmds = shell.handle_event(ShellEvent::Ipc { command, reply }, session.now());
    assert_eq!(
        shell.sent_commands(),
        [Command::Media(
            "fake.browser".to_owned(),
            MediaAction::PlayPause
        )]
    );
    let announce = TimerTag::MediaAnnounce.to_u32();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, AppCommand::ScheduleTimer { tag, .. } if *tag == announce))
    );
    let _ = shell.on_timer(announce, session.now());
    assert!(
        shell
            .surfaces()
            .iter()
            .any(|(id, _)| id.role == SurfaceRole::Osd)
    );
}

#[test]
fn seeking_and_modes_reach_the_player_and_the_popover_needs_one() {
    let (mut shell, session) = shell();
    let player = || "fake.player".to_owned();
    message(&mut shell, &session, MediaMsg::Seek(player(), 500));
    message(&mut shell, &session, MediaMsg::Shuffle(player()));
    let length = fake::state().media[0].length_us;
    assert_eq!(
        shell.sent_commands(),
        [
            Command::SeekMedia(player(), length / 2),
            Command::SetShuffle(player(), true),
        ]
    );

    message(&mut shell, &session, MediaMsg::Open);
    let open = |shell: &TritonShell| {
        shell
            .state()
            .panel
            .as_ref()
            .is_some_and(|p| p.is_open() && p.kind() == PanelKind::Centre)
    };
    assert!(open(&shell));
    let gone = ShellEvent::Service(Event::Update(Update::Media(Vec::new())));
    let _ = shell.handle_event(gone, session.now());
    assert!(!open(&shell), "closes with the last player");
}
