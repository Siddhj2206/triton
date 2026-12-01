//! The centre panel, driven at the `TritonShell` seam: the bar's islands open
//! it, switch it and close it.

use triton::{
    BackendMode, CentreMsg, CentreView, KeyPress, PanelView, ShellEvent, ShellMessage, TritonShell,
};
use triton_engine::{HeadlessSession, Key, ShellApp};
use triton_services::{Event, Update};

fn click(shell: &mut TritonShell, session: &HeadlessSession<ShellMessage>, msg: CentreMsg) {
    let (id, _) = shell.surfaces().remove(0);
    let _ = shell.update(id, ShellMessage::Centre(msg), session.now());
}

fn showing(shell: &TritonShell) -> Option<CentreView> {
    match &shell.state().panel.as_ref().filter(|p| p.is_open())?.view {
        PanelView::Centre(view) => Some(view.view),
        _ => None,
    }
}

fn press(key: Key, ctrl: bool) -> CentreMsg {
    CentreMsg::Key(KeyPress {
        key,
        utf8: None,
        ctrl,
        shift: false,
    })
}

#[test]
fn islands_open_switch_and_close_one_panel() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let session = HeadlessSession::new((1920.0, 1080.0), 1.0);
    let clock = || CentreMsg::Island(CentreView::Calendar);
    let player = || CentreMsg::Island(CentreView::Music);

    click(&mut shell, &session, clock());
    assert_eq!(showing(&shell), Some(CentreView::Calendar));
    click(&mut shell, &session, player());
    assert_eq!(showing(&shell), Some(CentreView::Music));
    click(&mut shell, &session, press(Key::Tab, true));
    assert_eq!(showing(&shell), Some(CentreView::Calendar));
    click(&mut shell, &session, clock());
    assert_eq!(showing(&shell), None);

    // With nothing playing there is no music view to open or step to.
    let gone = ShellEvent::Service(Event::Update(Update::Media(Vec::new())));
    let _ = shell.handle_event(gone, session.now());
    click(&mut shell, &session, player());
    assert_eq!(showing(&shell), None);
    click(&mut shell, &session, clock());
    click(&mut shell, &session, press(Key::Tab, true));
    assert_eq!(showing(&shell), Some(CentreView::Weather));
    click(&mut shell, &session, press(Key::Tab, true));
    assert_eq!(showing(&shell), Some(CentreView::Calendar));
}
