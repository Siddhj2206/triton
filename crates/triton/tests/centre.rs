//! The centre panel, driven at the `TritonShell` seam: the bar's islands open
//! it, switch it and close it.

use std::time::{Duration, Instant};
use triton::testing::{CentreMsg, CentreView, KeyPress, PanelView};
use triton::{BackendMode, ShellEvent, ShellMessage, TritonShell};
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

/// A real click on another island has to reach the bar through the panel.
#[test]
fn an_open_panel_leaves_the_bar_its_clicks() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
    click(&mut shell, &session, CentreMsg::Island(CentreView::Weather));
    click(
        &mut shell,
        &session,
        CentreMsg::Island(CentreView::Calendar),
    );
    let (id, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(_, spec)| spec.namespace == "triton-popout")
        .expect("the panel");
    assert!(spec.shaped_input);
    session.render_surface(&mut shell, id, spec.sizing);
    let rects = &session.frame().input_rects;
    assert!(!rects.is_empty());
    assert!(rects.iter().all(|r| r.rect.y >= 40.0), "{rects:?}");
    assert!(rects.iter().any(|r| r.rect.w >= 1920.0));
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
    // Escape closes it from any view, as it closes the other panels.
    for view in [CentreView::Calendar, CentreView::Music, CentreView::Weather] {
        click(&mut shell, &session, CentreMsg::Island(view));
        let (id, _) = shell.surfaces().remove(0);
        let _ = shell.update(id, ShellMessage::PanelBack, session.now());
        assert_eq!(showing(&shell), None, "{view:?}");
    }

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

#[test]
fn the_glass_springs_from_one_views_shape_to_the_next() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
    click(
        &mut shell,
        &session,
        CentreMsg::Island(CentreView::Calendar),
    );
    let (id, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(_, spec)| spec.namespace == "triton-popout")
        .expect("the panel");
    let mut width = |shell: &mut TritonShell, ms| {
        session.advance(Duration::from_millis(ms));
        session.render_surface(shell, id, spec.sizing);
        // Nothing yet on the first frame of the entrance.
        let blur = &session.frame().blur_rects;
        blur.first().map_or(0.0, |glass| glass.rect.w)
    };
    // Let the panel finish arriving.
    width(&mut shell, 0);
    let before = width(&mut shell, 1000);
    let now = Instant::now();
    let msg = ShellMessage::Centre(CentreMsg::Island(CentreView::Weather));
    let _ = shell.update(id, msg, now);
    width(&mut shell, 0);
    let between = width(&mut shell, 40);
    let after = width(&mut shell, 1000);
    assert!((before - 720.0).abs() < 1.0, "{before}");
    assert!((after - 800.0).abs() < 1.0, "{after}");
    assert!(between > before && between < after, "{between}");
}
