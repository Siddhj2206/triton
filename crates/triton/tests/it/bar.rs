//! Behavior tests for Triton's Bar (`Autohide`, `Pinned`, `Hidden`,
//! workspaces, edge-faded focused title, minute-aligned clock, status pill,
//! notification bell, and `reduce_motion`) driven through `HeadlessSession`.

use std::time::Duration;

use triton::TimerTag;
use triton::clock::Clock;
use triton::testing::{BarMode, FocusedWindow, NiriAction, ScreenCast, SurfaceRole, WorkspaceInfo};
use triton::{BackendMode, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton::{
    surfaces::bar::BAR_HIDE_DELAY, surfaces::bar::BAR_REVEAL_DELAY_DEFAULT,
    surfaces::bar::BAR_REVEAL_DELAY_FULLSCREEN, surfaces::bar::BarTimer,
};
use triton_design::color::{Scheme, Variant};
use triton_design::material::Material;
use triton_engine::draw::DrawBatch;
use triton_engine::ui::{NodeInfo, NodeKind};
use triton_engine::{
    AppCommand, HeadlessSession, OutputInfo, Rect, ShellApp, SurfaceSize, event_channel,
};
use triton_services::{Battery, Event, Update};

#[test]
fn autohide_enforces_reveal_fullscreen_and_hide_delays_with_a_top_zone() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);

    let (bar_id, bar_spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("bar mounted in Autohide");

    // At rest (retracted): zero blur rects, and input_rects contains only the 2px top reveal edge.
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    assert!(
        session.frame().blur_rects.is_empty(),
        "retracted autohide bar must not emit blur rects"
    );
    assert_eq!(
        session.frame().input_rects.len(),
        1,
        "retracted autohide bar should expose only the reveal zone"
    );
    let edge = session.frame().input_rects[0].rect;
    assert!((edge.y - 0.0).abs() < 0.5);
    assert!((edge.h - 8.0).abs() < 0.5);
    assert!((edge.w - 1920.0).abs() < 1.0);
    assert!(!shell.is_animating(bar_id, session.now()));

    let reveal_tag = TimerTag::Bar(BarTimer::Reveal, bar_id.output);
    let hide_tag = TimerTag::Bar(BarTimer::Hide, bar_id.output);

    // Entering the reveal edge schedules the 120ms normal reveal timer.
    let cmds = session.pointer_enter(&mut shell, bar_id, (960.0, 1.0));
    assert!(cmds.contains(&AppCommand::ScheduleTimer {
        tag: reveal_tag,
        delay: BAR_REVEAL_DELAY_DEFAULT,
    }));
    assert_eq!(BAR_REVEAL_DELAY_DEFAULT, Duration::from_millis(120));

    // Leaving before 120ms cancels the reveal timer and keeps the bar retracted.
    session.advance(Duration::from_millis(60));
    let cmds = session.pointer_leave(&mut shell, bar_id);
    assert!(cmds.contains(&AppCommand::CancelTimer(reveal_tag)));
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    assert_eq!(session.frame().blur_rects.len(), 0);

    // Re-entering and letting 120ms elapse reveals the floating 36px Glass islands at y = 6px.
    let cmds = session.pointer_enter(&mut shell, bar_id, (960.0, 1.0));
    assert!(cmds.contains(&AppCommand::ScheduleTimer {
        tag: reveal_tag,
        delay: Duration::from_millis(120),
    }));
    session.advance(Duration::from_millis(120));
    let cmds = shell.on_timer(reveal_tag, session.now());
    assert!(cmds.contains(&AppCommand::Redraw(bar_id)));
    assert!(shell.is_animating(bar_id, session.now()));

    // Let the spatial_default spring settle.
    session.advance(Duration::from_millis(900));
    assert!(!shell.is_animating(bar_id, session.now()));
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    assert_eq!(
        session.frame().blur_rects.len(),
        5,
        "left, clock, weather, right, and the player while there is one"
    );
    // The clock is at the exact centre, with the player 6px to its left.
    let clock = session.hit_rect("bar-island-clock-eDP-1").unwrap();
    assert!(
        (clock.x + clock.w * 0.5 - 960.0).abs() <= 0.5,
        "clock centred, got {clock:?}"
    );
    let media = session.hit_rect("bar-island-media-eDP-1").unwrap();
    assert!(
        (clock.x - media.x - media.w - 6.0).abs() < 1.0,
        "player beside the clock: {media:?} {clock:?}"
    );
    assert!(session.hit_rect("bar-island-left-eDP-1").is_some());
    assert!(session.hit_rect("bar-island-right-eDP-1").is_some());
    // The shadow gutter must not push the islands in from the screen edges.
    let left = session.hit_rect("bar-island-left-eDP-1").unwrap();
    let right = session.hit_rect("bar-island-right-eDP-1").unwrap();
    assert!((left.x - 8.0).abs() < 1.0, "left island x={}", left.x);
    assert!(
        (right.x + right.w - 1912.0).abs() < 1.0,
        "right island ends at {}",
        right.x + right.w
    );
    assert!(
        session.hit_rect("bar-title-eDP-1").is_some(),
        "focused window title should live inside the left Glass island"
    );
    for br in &session.frame().blur_rects {
        assert!(
            (br.rect.y - 6.0).abs() < 1.0,
            "floating island should be offset 6px from top edge, got y={}",
            br.rect.y
        );
        assert!(
            (br.rect.h - 36.0).abs() < 1.0,
            "floating island should be 36px tall, got h={}",
            br.rect.h
        );
    }

    // Leaving schedules the 600ms hide timer; re-entering before 600ms cancels it.
    let cmds = session.pointer_leave(&mut shell, bar_id);
    assert!(cmds.contains(&AppCommand::ScheduleTimer {
        tag: hide_tag,
        delay: BAR_HIDE_DELAY,
    }));
    assert_eq!(BAR_HIDE_DELAY, Duration::from_millis(250));

    session.advance(Duration::from_millis(300));
    let cmds = session.pointer_enter(&mut shell, bar_id, (200.0, 30.0));
    assert!(cmds.contains(&AppCommand::CancelTimer(hide_tag)));

    // Leaving and firing the 600ms hide timer retracts the islands cleanly.
    let _ = session.pointer_leave(&mut shell, bar_id);
    session.advance(Duration::from_millis(250));
    let cmds = shell.on_timer(hide_tag, session.now());
    assert!(cmds.contains(&AppCommand::Redraw(bar_id)));
    assert!(shell.is_animating(bar_id, session.now()));

    session.advance(Duration::from_millis(900));
    assert!(!shell.is_animating(bar_id, session.now()));
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    assert_eq!(session.frame().blur_rects.len(), 0);
    assert_eq!(session.frame().input_rects.len(), 1);
}

#[test]
fn autohide_uses_300ms_delay_for_fullscreen_and_honors_configurable_normal_delay() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let (tx, rx) = event_channel::<ShellEvent>();

    let (bar_id, _) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("bar mounted in Autohide");
    let reveal_tag = TimerTag::Bar(BarTimer::Reveal, bar_id.output);

    // Fullscreen window on this output extends reveal delay to 300ms.
    tx.send(ShellEvent::FocusedWindowChanged(Some(FocusedWindow {
        id: 42,
        title: "Full Screen Game".to_owned(),
        app_id: Some("game".to_owned()),
        tile: (1920, 1080),
        output: Some("eDP-1".to_owned()),
    })))
    .unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);

    let cmds = session.pointer_enter(&mut shell, bar_id, (960.0, 1.0));
    assert!(cmds.contains(&AppCommand::ScheduleTimer {
        tag: reveal_tag,
        delay: BAR_REVEAL_DELAY_FULLSCREEN,
    }));
    assert_eq!(BAR_REVEAL_DELAY_FULLSCREEN, Duration::from_millis(300));

    // Configurable normal reveal delay applies when not fullscreen.
    shell.set_bar_reveal_delay(Duration::from_millis(200));
    tx.send(ShellEvent::FocusedWindowChanged(None)).unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    let _ = session.pointer_leave(&mut shell, bar_id);
    let cmds = session.pointer_enter(&mut shell, bar_id, (960.0, 1.0));
    assert!(cmds.contains(&AppCommand::ScheduleTimer {
        tag: reveal_tag,
        delay: Duration::from_millis(200),
    }));
}

#[test]
fn pinned_mode_renders_36px_mica_strip_with_adaptive_bright_backdrop_and_hidden_unmounts() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let (tx, rx) = event_channel::<ShellEvent>();

    tx.send(ShellEvent::SetBarMode(BarMode::Pinned)).unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);

    let (bar_id, bar_spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("bar mounted in Pinned");
    assert_eq!(bar_spec.exclusive_zone, 36);
    assert_eq!(bar_spec.sizing, SurfaceSize::Fixed(1920, 36));
    assert!(!bar_spec.shaped_input);

    // Base Dark Mica fill (luminance <= 0.6).
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    assert_eq!(session.frame().blur_rects.len(), 1);
    let blur = session.frame().blur_rects[0].rect;
    assert!((blur.w - 1920.0).abs() < 1.0);
    assert!((blur.h - 36.0).abs() < 1.0);

    let base_mica = Material::Mica.fill_adaptive(&Scheme::DARK, Variant::Dark, false);
    let first_quad_alpha = first_bar_strip_fill_alpha(&session);
    assert!(
        (first_quad_alpha - base_mica.a).abs() < 0.01,
        "expected base dark mica alpha {}, got {first_quad_alpha}",
        base_mica.a
    );

    // Bright wallpaper (mean_luminance > 0.6) applies adaptive +0.08 alpha in Dark.
    tx.send(ShellEvent::ApplyTheme {
        scheme: None,
        variant: None,
        mean_luminance: Some(0.75),
    })
    .unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let bright_dark_mica = Material::Mica.fill_adaptive(&Scheme::DARK, Variant::Dark, true);
    let bright_dark_alpha = first_bar_strip_fill_alpha(&session);
    assert!(
        (bright_dark_alpha - bright_dark_mica.a).abs() < 0.01,
        "expected bright dark mica alpha {}, got {bright_dark_alpha}",
        bright_dark_mica.a
    );
    assert!(bright_dark_alpha > first_quad_alpha + 0.05);

    // Light variant with bright wallpaper applies adaptive +0.06 alpha.
    tx.send(ShellEvent::ApplyTheme {
        scheme: Some(Box::new(Scheme::LIGHT)),
        variant: Some(Variant::Light),
        mean_luminance: Some(0.8),
    })
    .unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let bright_light_mica = Material::Mica.fill_adaptive(&Scheme::LIGHT, Variant::Light, true);
    let bright_light_alpha = first_bar_strip_fill_alpha(&session);
    assert!(
        (bright_light_alpha - bright_light_mica.a).abs() < 0.01,
        "expected bright light mica alpha {}, got {bright_light_alpha}",
        bright_light_mica.a
    );

    // Hidden mode cleanly unmounts the Bar surface; ToggleBarHidden restores Pinned.
    tx.send(ShellEvent::SetBarMode(BarMode::Hidden)).unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    assert!(
        !shell
            .surfaces()
            .iter()
            .any(|(id, _)| id.role == SurfaceRole::Bar)
    );

    tx.send(ShellEvent::ToggleBarHidden).unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    assert_eq!(shell.state().prefs.bar_mode, BarMode::Pinned);
    assert!(
        shell
            .surfaces()
            .iter()
            .any(|(id, _)| id.role == SurfaceRole::Bar)
    );
}

fn sample_workspaces() -> Vec<WorkspaceInfo> {
    vec![
        WorkspaceInfo {
            id: 1,
            idx: 1,
            name: None,
            output: "eDP-1".to_owned(),
            is_active: true,
            is_focused: true,
            is_urgent: false,
            active_window_id: Some(10),
        },
        WorkspaceInfo {
            id: 2,
            idx: 2,
            name: None,
            output: "eDP-1".to_owned(),
            is_active: false,
            is_focused: false,
            is_urgent: false,
            active_window_id: Some(20),
        },
        WorkspaceInfo {
            id: 3,
            idx: 3,
            name: None,
            output: "eDP-1".to_owned(),
            is_active: false,
            is_focused: false,
            is_urgent: true,
            active_window_id: Some(30),
        },
        WorkspaceInfo {
            id: 4,
            idx: 4,
            name: None,
            output: "eDP-1".to_owned(),
            is_active: false,
            is_focused: false,
            is_urgent: false,
            active_window_id: None,
        },
        WorkspaceInfo {
            id: 99,
            idx: 1,
            name: Some("other".to_owned()),
            output: "DP-1".to_owned(),
            is_active: true,
            is_focused: false,
            is_urgent: false,
            active_window_id: None,
        },
    ]
}

const PINNED_SIZE: SurfaceSize = SurfaceSize::Fixed(1920, 36);

fn pinned_title_bar(
    reduce_motion: bool,
) -> (TritonShell, HeadlessSession<ShellMessage>, SurfaceId) {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
    let now = session.now();
    shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), now);
    shell.handle_event(ShellEvent::SetReduceMotion(reduce_motion), now);
    session.set_reduce_motion(reduce_motion);
    let mut workspaces = sample_workspaces();
    for ws in &mut workspaces {
        ws.active_window_id = None;
    }
    shell.handle_event(ShellEvent::WorkspacesUpdated(workspaces), now);
    shell.handle_event(focus_title(10, "Test Editor", "Short"), now);
    let (id, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("pinned bar");
    assert_eq!(spec.sizing, PINNED_SIZE);
    session.render_surface(&mut shell, id, PINNED_SIZE);
    (shell, session, id)
}

fn focus_title(id: u64, app: &str, title: &str) -> ShellEvent {
    ShellEvent::FocusedWindowChanged(Some(FocusedWindow {
        id,
        title: title.to_owned(),
        app_id: Some(app.to_owned()),
        tile: (956, 1029),
        output: Some("eDP-1".to_owned()),
    }))
}

fn bar_rect(session: &HeadlessSession<ShellMessage>, key: &str) -> Rect {
    session
        .hit_rect(key)
        .unwrap_or_else(|| panic!("missing visible bar node {key}"))
}

fn bar_text<'a>(session: &'a HeadlessSession<ShellMessage>, text: &str) -> Option<&'a NodeInfo> {
    session
        .frame()
        .nodes
        .iter()
        .find(|node| matches!(&node.kind, NodeKind::Text(label) if label == text))
}

fn assert_bar_position(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.5,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn pinned_launcher_and_workspaces_keep_their_position_as_title_width_changes() {
    let (mut shell, mut session, id) = pinned_title_bar(false);
    let launcher = "bar-launcher-eDP-1";
    let workspace = "bar-ws-eDP-1-1";
    let island = "bar-island-left-eDP-1";
    let launcher_x = bar_rect(&session, launcher).x;
    let workspace_x = bar_rect(&session, workspace).x;
    let mut settled = bar_rect(&session, island).w;

    for title in [
        "A much longer document title that grows the left island",
        "Short",
    ] {
        session.advance(Duration::from_millis(50));
        shell.handle_event(focus_title(10, "Test Editor", title), session.now());
        session.render_surface(&mut shell, id, PINNED_SIZE);
        session.advance(Duration::from_millis(32));
        session.render_surface(&mut shell, id, PINNED_SIZE);
        let mid = bar_rect(&session, island).w;
        assert_bar_position(bar_rect(&session, launcher).x, launcher_x);
        assert_bar_position(bar_rect(&session, workspace).x, workspace_x);

        session.advance(Duration::from_millis(500));
        session.render_surface(&mut shell, id, PINNED_SIZE);
        let end = bar_rect(&session, island).w;
        assert!(
            settled.min(end) < mid && mid < settled.max(end),
            "{settled} -> {mid} -> {end}"
        );
        assert_bar_position(bar_rect(&session, launcher).x, launcher_x);
        assert_bar_position(bar_rect(&session, workspace).x, workspace_x);
        settled = end;
    }
}

#[test]
fn workspace_indicator_slides_to_the_clicked_workspace_without_moving_the_title() {
    let (mut shell, mut session, id) = pinned_title_bar(false);
    let indicator = "bar-ws-indicator-eDP-1";
    let title = "bar-title-eDP-1";
    let title_x = bar_rect(&session, title).x;
    let ws1 = bar_rect(&session, "bar-ws-eDP-1-1");
    assert_bar_position(bar_rect(&session, indicator).x, ws1.x);

    session.advance(Duration::from_millis(50));
    let msgs = session
        .tap_key("bar-ws-eDP-1-3")
        .expect("click workspace 3");
    assert_eq!(msgs.last(), Some(&ShellMessage::FocusWorkspace(3)));
    for msg in msgs {
        shell.update(id, msg, session.now());
    }
    session.render_surface(&mut shell, id, PINNED_SIZE);
    session.advance(Duration::from_millis(32));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    let mid = bar_rect(&session, indicator);
    assert_bar_position(bar_rect(&session, title).x, title_x);

    session.advance(Duration::from_millis(500));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    let ws3 = bar_rect(&session, "bar-ws-eDP-1-3");
    let end = bar_rect(&session, indicator);
    assert!(
        ws1.x < mid.x && mid.x < ws3.x,
        "{ws1:?} -> {mid:?} -> {ws3:?}"
    );
    assert_bar_position(end.x, ws3.x);
    assert_bar_position(end.w, ws3.w);
    assert_bar_position(bar_rect(&session, title).x, title_x);
}

#[test]
fn document_change_only_animates_the_document_and_window_change_crossfades_titles() {
    let (mut shell, mut session, id) = pinned_title_bar(false);
    let app_rect = bar_text(&session, "Test Editor").expect("initial app").rect;
    let doc_slot = "bar-title-doc-eDP-1";
    for (event, old, new) in [
        (
            focus_title(10, "Test Editor", "Revised"),
            "Short",
            "Revised",
        ),
        (
            focus_title(20, "Test Browser", "Homepage"),
            "Test Editor",
            "Test Browser",
        ),
    ] {
        session.advance(Duration::from_millis(50));
        shell.handle_event(event, session.now());
        session.render_surface(&mut shell, id, PINNED_SIZE);
        session.advance(Duration::from_millis(32));
        session.render_surface(&mut shell, id, PINNED_SIZE);
        assert!(shell.is_animating(id, session.now()));
        let before = bar_text(&session, old).expect("outgoing text");
        let after = bar_text(&session, new).expect("incoming text");
        assert!((0.0..1.0).contains(&before.opacity) && before.opacity > 0.0);
        assert!((0.0..1.0).contains(&after.opacity) && after.opacity > 0.0);
        assert!((before.opacity + after.opacity - 1.0).abs() < 0.01);
        if new == "Revised" {
            let app = bar_text(&session, "Test Editor").expect("unchanged app");
            assert_eq!(app.opacity, 1.0);
            assert_eq!(app.rect, app_rect);
            assert!(session.hit_rect(doc_slot).is_some());
        }

        session.advance(Duration::from_millis(500));
        session.render_surface(&mut shell, id, PINNED_SIZE);
        assert!(!shell.is_animating(id, session.now()));
        assert!(bar_text(&session, old).is_none());
        assert_eq!(bar_text(&session, new).expect("settled title").opacity, 1.0);
        assert_eq!(session.hit_rect(doc_slot).is_some(), new == "Revised");
    }
}

#[test]
fn title_slot_fades_out_while_the_left_island_closes_and_fades_in_on_return() {
    let (mut shell, mut session, id) = pinned_title_bar(false);
    let island = "bar-island-left-eDP-1";
    let title = "bar-title-eDP-1";
    let initial_width = bar_rect(&session, island).w;
    session.advance(Duration::from_millis(50));
    shell.handle_event(ShellEvent::FocusedWindowChanged(None), session.now());
    session.render_surface(&mut shell, id, PINNED_SIZE);
    session.advance(Duration::from_millis(32));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    let mid_width = bar_rect(&session, island).w;
    assert!(mid_width < initial_width);
    assert!(shell.is_animating(id, session.now()));
    assert!(session.hit_rect(title).is_some());
    let old = bar_text(&session, "Test Editor").expect("outgoing app");
    assert!(old.opacity > 0.0 && old.opacity < 1.0);

    session.advance(Duration::from_millis(500));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    assert!(bar_rect(&session, island).w < mid_width);
    assert!(session.hit_rect(title).is_none());
    assert!(bar_text(&session, "Test Editor").is_none());
    assert!(!shell.is_animating(id, session.now()));

    shell.handle_event(focus_title(10, "Test Editor", "Short"), session.now());
    session.render_surface(&mut shell, id, PINNED_SIZE);
    session.advance(Duration::from_millis(32));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    let new = bar_text(&session, "Test Editor").expect("incoming app");
    assert!(new.opacity > 0.0 && new.opacity < 1.0);
    assert!(shell.is_animating(id, session.now()));
}

#[test]
fn reduced_motion_title_crossfade_keeps_text_in_place_and_settles_at_120ms() {
    let (mut shell, mut session, id) = pinned_title_bar(true);
    let before_y = bar_text(&session, "Short")
        .expect("initial document")
        .rect
        .y;
    session.advance(Duration::from_millis(50));
    shell.handle_event(focus_title(10, "Test Editor", "Revised"), session.now());
    session.render_surface(&mut shell, id, PINNED_SIZE);
    session.advance(Duration::from_millis(60));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    assert!(shell.is_animating(id, session.now()));
    for text in ["Short", "Revised"] {
        let node = bar_text(&session, text).expect("crossfading document");
        assert_bar_position(node.rect.y, before_y);
        assert!((node.opacity - 0.5).abs() < 0.01);
    }

    session.advance(Duration::from_millis(60));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    assert!(!shell.is_animating(id, session.now()));
    assert!(bar_text(&session, "Short").is_none());
    assert_eq!(
        bar_text(&session, "Revised")
            .expect("settled document")
            .opacity,
        1.0
    );

    shell.handle_event(focus_title(10, "Test Editor", "Test Editor"), session.now());
    session.render_surface(&mut shell, id, PINNED_SIZE);
    session.advance(Duration::from_millis(60));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    let outgoing = bar_text(&session, "Revised").expect("disappearing document");
    assert_bar_position(outgoing.rect.y, before_y);
    assert!((outgoing.opacity - 0.5).abs() < 0.01);
    assert_eq!(bar_text(&session, "Test Editor").expect("app").opacity, 1.0);
    session.advance(Duration::from_millis(60));
    session.render_surface(&mut shell, id, PINNED_SIZE);
    assert!(!shell.is_animating(id, session.now()));
    assert!(bar_text(&session, "Revised").is_none());
    assert!(session.hit_rect("bar-title-doc-eDP-1").is_none());
}

#[test]
fn workspaces_and_edge_faded_title_compose_kit_and_update_live() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let (tx, rx) = event_channel::<ShellEvent>();

    tx.send(ShellEvent::SetBarMode(BarMode::Pinned)).unwrap();
    tx.send(ShellEvent::WorkspacesUpdated(sample_workspaces()))
        .unwrap();
    tx.send(ShellEvent::FocusedWindowChanged(Some(FocusedWindow {
        id: 10,
        title: "A Very Long Focused Window Title That Exceeds The Bar Width Budget And Edge Fades"
            .to_owned(),
        app_id: Some("editor".to_owned()),
        tile: (956, 1029),
        output: Some("eDP-1".to_owned()),
    })))
    .unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);

    let (bar_id, bar_spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("pinned bar mounted");

    session.render_surface(&mut shell, bar_id, bar_spec.sizing);

    // Per-output workspaces: eDP-1 pills present, DP-1 workspace excluded.
    assert!(session.hit_rect("bar-ws-eDP-1-1").is_some());
    assert!(session.hit_rect("bar-ws-eDP-1-2").is_some());
    assert!(session.hit_rect("bar-ws-eDP-1-3").is_some());
    assert!(session.hit_rect("bar-ws-eDP-1-4").is_some());
    assert!(session.hit_rect("bar-ws-eDP-1-99").is_none());

    // Active workspace pill is 36px wide; inactive is 24px wide.
    let ws1 = session.hit_rect("bar-ws-eDP-1-1").unwrap();
    let ws2 = session.hit_rect("bar-ws-eDP-1-2").unwrap();
    assert!(
        (ws1.w - 36.0).abs() < 1.0,
        "active pill should be 36px, got {}",
        ws1.w
    );
    assert!(
        (ws2.w - 24.0).abs() < 1.0,
        "inactive pill should be 24px, got {}",
        ws2.w
    );

    // Focused title is present and emits an edge-faded glyph batch (`[left, right, top, bottom]`).
    assert!(session.hit_rect("bar-title-eDP-1").is_some());
    let has_faded_glyphs = session.draw_list().batches.iter().any(|b| {
        matches!(
            b,
            DrawBatch::Glyphs {
                edge_fade: Some(ef),
                ..
            } if ef.widths[0] == 0.0 && ef.widths[1] > 0.0
        )
    });
    assert!(
        has_faded_glyphs,
        "focused window title should emit edge-faded glyphs"
    );

    // Clicking inactive workspace 2 emits FocusWorkspace(2) and updates active state.
    let msgs = session.tap_key("bar-ws-eDP-1-2").expect("click ws 2");
    // The pointer resting there is also what opens the preview.
    assert_eq!(msgs.last(), Some(&ShellMessage::FocusWorkspace(2)));
    for msg in msgs {
        let _ = shell.update(bar_id, msg, session.now());
    }
    assert!(
        shell
            .state()
            .workspaces
            .iter()
            .any(|w| w.id == 2 && w.is_active)
    );
    assert!(
        shell
            .state()
            .workspaces
            .iter()
            .any(|w| w.id == 1 && !w.is_active)
    );
}

#[test]
fn clock_status_pill_and_notification_bell_align_to_minutes_and_update_live() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let (tx, rx) = event_channel::<ShellEvent>();

    // Anchor clock to 2026-01-15 14:32:17.250 UTC so delay to next minute is exact 42.750s.
    let anchor_unix = 1_768_487_537_i64;
    shell.set_bar_clock(Clock::fixed(anchor_unix, 250_000_000, 0, session.now()));

    let start_cmds = shell.on_start(session.now());
    assert!(start_cmds.contains(&AppCommand::ScheduleTimer {
        tag: TimerTag::BarClock,
        delay: Duration::from_millis(42_750),
    }));

    tx.send(ShellEvent::SetBarMode(BarMode::Pinned)).unwrap();
    for update in status_updates(72, 88) {
        tx.send(ShellEvent::Service(Event::Update(update))).unwrap();
    }
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);

    let (bar_id, bar_spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("pinned bar mounted");

    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let tree = session.tree_json();

    // Clock renders "14:32" and is idle (0% CPU) between minute ticks.
    assert!(tree.contains("14:32"), "expected clock 14:32 in tree_json");
    assert!(!shell.is_animating(bar_id, session.now()));

    assert!(!tree.contains("72%"), "the pill shows no volume number");
    assert!(session.hit_rect("bar-bell-eDP-1").is_some());
    assert!(session.hit_rect("bar-status-eDP-1").is_some());

    // Clicking status pill and notification bell emits their typed messages.
    // Each first says where it is, for its popout to hang under it.
    let clicked = |messages: Vec<ShellMessage>| messages.last().cloned();
    assert_eq!(
        clicked(session.tap_key("bar-status-eDP-1").expect("click status")),
        Some(ShellMessage::StatusPillClicked)
    );
    assert_eq!(
        clicked(session.tap_key("bar-bell-eDP-1").expect("click bell")),
        Some(ShellMessage::NotificationBellClicked)
    );

    // Advance virtual clock to the minute boundary and fire TimerTag::BarClock.
    session.advance(Duration::from_millis(42_750));
    let timer_cmds = shell.on_timer(TimerTag::BarClock, session.now());
    assert!(timer_cmds.contains(&AppCommand::ScheduleTimer {
        tag: TimerTag::BarClock,
        delay: Duration::from_secs(60),
    }));
    assert!(timer_cmds.contains(&AppCommand::Redraw(bar_id)));
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    assert!(
        session.tree_json().contains("14:33"),
        "expected clock to advance to 14:33"
    );

    // Hardware changes show up live.
    for update in status_updates(50, 10) {
        tx.send(ShellEvent::Service(Event::Update(update))).unwrap();
    }
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let updated = session.tree_json();
    assert!(updated.contains("10%"), "expected the new battery level");

    // The camera streaming is shown, and named while it is the only one.
    assert!(session.hit_rect("bar-privacy-eDP-1").is_none());
    tx.send(ShellEvent::Service(Event::Update(Update::Camera(true))))
        .unwrap();
    let _ = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    // The right island reveals the privacy chip as its left edge expands.
    session.advance(Duration::from_millis(500));
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    assert!(session.hit_rect("bar-privacy-eDP-1").is_some());
    assert!(session.tree_json().contains("Camera"));
}

fn status_updates(volume: u8, battery: u8) -> [Update; 2] {
    let state = triton_services::fake::state();
    let mut audio = state.audio;
    audio.volume = volume;
    let mut power = state.power;
    power.battery = Some(Battery {
        percent: battery,
        charging: false,
        seconds_left: None,
    });
    [Update::Audio(audio), Update::Power(power)]
}

#[test]
fn reduce_motion_swaps_bar_reveal_and_workspace_pill_springs_for_120ms_fades() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let (tx, rx) = event_channel::<ShellEvent>();

    // Enable reduce_motion on both shell and headless session animator.
    tx.send(ShellEvent::SetReduceMotion(true)).unwrap();
    let cmds = session.drain_events(&mut shell, &rx, TritonShell::handle_event);
    assert!(cmds.contains(&AppCommand::SetReduceMotion(true)));
    session.set_reduce_motion(true);

    let (bar_id, bar_spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("autohide bar mounted");

    // Trigger reveal in Autohide mode.
    let reveal_tag = TimerTag::Bar(BarTimer::Reveal, bar_id.output);
    let _ = session.pointer_enter(&mut shell, bar_id, (960.0, 1.0));
    session.advance(BAR_REVEAL_DELAY_DEFAULT);
    let _ = shell.on_timer(reveal_tag, session.now());
    assert!(shell.is_animating(bar_id, session.now()));

    // Mid-fade at 60ms: islands are already at their final y=6px (no spatial slide)
    // and opacity is ~0.5 (linear 120ms fade).
    session.advance(Duration::from_millis(60));
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let mid_left = session
        .hit_rect("bar-island-left-eDP-1")
        .expect("left island visible mid-fade");
    assert!(
        (mid_left.y - 6.0).abs() < 1.0,
        "reduce_motion must not slide islands vertically; got y={}",
        mid_left.y
    );

    // At 120ms (total fade duration): bar reveal is completely settled.
    session.advance(Duration::from_millis(60));
    assert!(
        !shell.is_animating(bar_id, session.now()),
        "reduce_motion bar reveal must settle by 120ms"
    );

    // Workspace pill switch under reduce_motion settles cleanly within 120ms.
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let msgs = session.tap_key("bar-ws-eDP-1-2").expect("click ws 2");
    for msg in msgs {
        let _ = shell.update(bar_id, msg, session.now());
    }
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    session.advance(Duration::from_millis(120));
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let ws2 = session.hit_rect("bar-ws-eDP-1-2").unwrap();
    assert!(
        (ws2.w - 36.0).abs() < 0.5,
        "workspace pill under reduce_motion should reach 36px by 120ms, got {}",
        ws2.w
    );
}

#[test]
fn multi_output_autohide_isolates_reveal_timers_per_output() {
    let mut shell = TritonShell::new(BackendMode::RealServices);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);

    let _ = session.set_outputs(
        &mut shell,
        vec![
            OutputInfo::new("eDP-1", (1920, 1080)),
            OutputInfo::new("DP-1", (2560, 1440)),
        ],
    );

    let bars: Vec<_> = shell
        .surfaces()
        .into_iter()
        .filter(|(id, _)| id.role == SurfaceRole::Bar)
        .collect();
    assert_eq!(bars.len(), 2);
    let (bar_a, spec_a) = &bars[0];
    let (bar_b, spec_b) = &bars[1];
    assert_ne!(
        TimerTag::Bar(BarTimer::Reveal, bar_a.output),
        TimerTag::Bar(BarTimer::Reveal, bar_b.output)
    );

    // Reveal only bar_a; bar_b must remain retracted.
    let _ = session.pointer_enter(&mut shell, *bar_a, (100.0, 1.0));
    session.advance(BAR_REVEAL_DELAY_DEFAULT);
    let _ = shell.on_timer(TimerTag::Bar(BarTimer::Reveal, bar_a.output), session.now());
    session.advance(Duration::from_millis(900));

    session.render_surface(&mut shell, *bar_a, spec_a.sizing);
    assert_eq!(session.frame().blur_rects.len(), 4);

    session.render_surface(&mut shell, *bar_b, spec_b.sizing);
    assert_eq!(session.frame().blur_rects.len(), 0);
}

fn first_bar_strip_fill_alpha(session: &HeadlessSession<ShellMessage>) -> f32 {
    for batch in &session.draw_list().batches {
        if let DrawBatch::Quads { instances, .. } = batch {
            for q in instances {
                if q.dst[2] >= 1900.0 && (q.dst[3] - 36.0).abs() < 1.0 {
                    return q.fill[3];
                }
            }
        }
    }
    panic!("expected 1920x36 pinned bar strip quad in DrawList");
}

#[test]
fn the_sharing_chip_stops_each_pipewire_session_once() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let cast = |stream_id, session_id, stoppable| ScreenCast {
        stream_id,
        session_id,
        stoppable,
    };
    let casts = vec![cast(1, 7, true), cast(2, 7, true), cast(3, 9, false)];
    let _ = shell.handle_event(ShellEvent::CastsChanged(casts), session.now());
    let (bar, _) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("bar");
    let _ = shell.update(bar, ShellMessage::StopSharing, session.now());
    assert_eq!(shell.sent_actions(), [NiriAction::StopCast(7)]);
}

#[test]
fn the_wheel_walks_workspaces_and_steps_the_volume() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let _ = shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), session.now());
    let (bar, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("pinned bar mounted");
    session.render_surface(&mut shell, bar, spec.sizing);
    let active = |shell: &TritonShell| {
        let mut all = shell.state().workspaces.iter();
        all.find(|w| w.output == "eDP-1" && w.is_active)
            .map(|w| w.idx)
    };

    let scroll = |shell: &mut TritonShell, session: &mut HeadlessSession<_>, key, by| {
        for message in session.scroll_key(key, by).expect("scrolls") {
            let _ = shell.update(bar, message, session.now());
        }
    };
    // Half a notch does nothing; the other half moves one down.
    scroll(&mut shell, &mut session, "bar-workspaces-eDP-1", 18.0);
    assert_eq!(active(&shell), Some(1));
    scroll(&mut shell, &mut session, "bar-workspaces-eDP-1", 18.0);
    assert_eq!(active(&shell), Some(2));
    scroll(&mut shell, &mut session, "bar-workspaces-eDP-1", -144.0);
    assert_eq!(active(&shell), Some(1), "stops at the first");

    // Over the link and sound glyphs: the battery's end turns the backlight.
    let before = shell.state().system.audio.volume;
    let pill = session
        .frame()
        .node_by_key(triton_engine::NodeKey::named("bar-status-eDP-1"))
        .expect("status pill")
        .rect;
    let (x, y) = (pill.x + pill.w * 0.25, pill.y + pill.h * 0.5);
    for message in session.dispatch(&triton_engine::InputEvent::Scroll {
        x,
        y,
        delta_y: -36.0,
    }) {
        let _ = shell.update(bar, message, session.now());
    }
    assert_eq!(shell.state().system.audio.volume, before + 5);
}

#[test]
fn the_autohide_bar_stays_while_no_window_wants_its_place() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let now = std::time::Instant::now();
    let windows = shell.state().windows.clone();
    let key = shell.surfaces()[0].0.output;
    let _ = shell.handle_event(ShellEvent::WindowsUpdated(Vec::new()), now);
    assert!(shell.bar().is_revealed(key));
    let _ = shell.handle_event(ShellEvent::WindowsUpdated(windows), now);
    assert!(!shell.bar().is_revealed(key));
}

/// Short of the edge the pointer has to rest; on it, the reveal delay is enough.
#[test]
fn resting_short_of_the_edge_waits_longer_than_touching_it() {
    let delay = |y: f32| {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let now = std::time::Instant::now();
        shell.set_bar_reveal_delay(Duration::ZERO);
        let (id, _) = shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == SurfaceRole::Bar)
            .expect("a bar");
        shell
            .on_pointer_enter(id, (100.0, y), now)
            .into_iter()
            .find_map(|command| match command {
                AppCommand::ScheduleTimer { delay, .. } => Some(delay),
                _ => None,
            })
    };
    assert_eq!(delay(0.0), Some(Duration::ZERO));
    assert_eq!(delay(6.0), Some(Duration::from_millis(120)));
}

/// Items moved between sections are drawn where they were put: the clock
/// in the left corner's island, the status pill floating in the centre, and
/// an item taken off the bar nowhere.
#[test]
fn items_sit_in_the_sections_they_are_given() {
    use triton::surfaces::bar_layout::{BarItem, BarLayout, Section};
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let mut layout = BarLayout::default();
    layout.place(BarItem::Clock, Some(Section::Left));
    layout.place(BarItem::Status, Some(Section::Centre));
    layout.place(BarItem::Workspaces, None);
    shell.state_mut().prefs.bar_layout = layout;
    let _ = shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), session.now());
    let (bar_id, bar_spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("bar");
    session.render_surface(&mut shell, bar_id, bar_spec.sizing);
    let clock = session.hit_rect("bar-clock-eDP-1").expect("clock");
    let status = session.hit_rect("bar-status-eDP-1").expect("status");
    assert!(clock.x < 960.0, "{clock:?}");
    let middle = status.x + status.w * 0.5;
    assert!((middle - 960.0).abs() < 200.0, "{status:?}");
    assert!(session.hit_rect("bar-workspaces-eDP-1").is_none());
}

#[test]
fn an_island_grows_to_a_chip_that_arrives_instead_of_jumping() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let _ = shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), session.now());
    let (bar, spec) = shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("pinned bar mounted");
    let width = |shell: &mut TritonShell, session: &mut HeadlessSession<ShellMessage>| {
        session.render_surface(shell, bar, spec.sizing);
        session
            .hit_rect("bar-island-right-eDP-1")
            .expect("right island")
            .w
    };
    let before = width(&mut shell, &mut session);
    let cast = ScreenCast {
        stream_id: 1,
        session_id: 7,
        stoppable: true,
    };
    let _ = shell.handle_event(ShellEvent::CastsChanged(vec![cast]), session.now());
    let arriving = width(&mut shell, &mut session);
    session.advance(Duration::from_secs(1));
    let after = width(&mut shell, &mut session);
    assert!(
        after > before + 40.0,
        "the sharing chip is there: {before} to {after}"
    );
    assert!(
        arriving < after - 20.0,
        "it starts at the old width: {before}, {arriving}, {after}"
    );
}

#[test]
fn the_battery_figure_keeps_its_room_as_the_charge_changes() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);
    let _ = shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), session.now());
    // Where the status pill starts, at a charge of `percent`.
    let mut left_edge = |percent: u8| {
        if let Some(battery) = &mut shell.state_mut().system.power.battery {
            battery.percent = percent;
            battery.charging = false;
        }
        let (id, spec) = shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == SurfaceRole::Bar)
            .expect("bar");
        session.render_surface(&mut shell, id, spec.sizing);
        session.advance(Duration::from_secs(1));
        session.render_surface(&mut shell, id, spec.sizing);
        let key = triton_engine::NodeKey::named("bar-status-eDP-1");
        session.frame().node_by_key(key).expect("status pill").rect
    };
    let nine = left_edge(9);
    for percent in [10, 84, 100] {
        let rect = left_edge(percent);
        assert!(
            (rect.x - nine.x).abs() < 0.5,
            "{percent}%: {rect:?} vs {nine:?}"
        );
    }
}
