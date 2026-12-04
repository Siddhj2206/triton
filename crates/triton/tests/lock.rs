//! The lock screen: it opens for a password that was accepted, and for nothing
//! else.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use triton::clock::Clock;
use triton::testing::KeyPress;
use triton::{
    session::lock::Finger, session::lock::LockApp, session::lock::LockEvent,
    session::lock::LockMsg, session::lock::User, session::lock::Verdict,
};
use triton_engine::{
    AppCommand, HeadlessSession, Key, OutputInfo, SessionLockEvent, ShellApp, SurfaceKind,
    SurfaceSize,
};
use triton_services::SessionAction;

type Asked = Rc<RefCell<Vec<String>>>;

fn lock() -> (LockApp, Asked) {
    let asked = Asked::default();
    let seen = Rc::clone(&asked);
    let now = Instant::now();
    let user = User {
        login: "ada".to_owned(),
        name: "Ada".to_owned(),
    };
    let check = Box::new(move |secret: triton_services::Secret| {
        seen.borrow_mut().push(secret.expose().to_owned());
    });
    let mut app = LockApp::new(user, Clock::fixed(0, 0, 0, now), check);
    let outputs = [
        OutputInfo::new("eDP-1".to_owned(), (1920, 1080)),
        OutputInfo::new("DP-1".to_owned(), (2560, 1440)),
    ];
    let _ = app.on_outputs_changed(&outputs, now);
    (app, asked)
}

fn press(app: &mut LockApp, key: Key, typed: Option<&str>, ctrl: bool) {
    let press = KeyPress {
        key,
        utf8: typed.map(str::to_owned),
        ctrl,
        shift: false,
    };
    let _ = app.update(0, LockMsg::Key(press), Instant::now());
}

fn type_in(app: &mut LockApp, text: &str) {
    for c in text.chars() {
        press(app, Key::Char(c), Some(&c.to_string()), false);
    }
}

fn enter(app: &mut LockApp) {
    press(app, Key::Enter, None, false);
}

fn answer(app: &mut LockApp, verdict: Verdict) {
    let _ = app.handle_event(LockEvent::Verdict(verdict), Instant::now());
}

#[test]
fn every_output_gets_a_lock_surface() {
    let (app, _) = lock();
    let surfaces = app.surfaces();
    assert_eq!(surfaces.len(), 2);
    assert!(surfaces.iter().all(|(_, s)| s.kind == SurfaceKind::Lock));
}

#[test]
fn only_an_accepted_password_opens_it() {
    let (mut app, asked) = lock();
    enter(&mut app);
    assert!(asked.borrow().is_empty(), "nothing typed, nothing asked");

    type_in(&mut app, "wrong");
    enter(&mut app);
    assert!(app.is_checking());
    // What is typed while it checks is kept, and nothing is asked twice.
    type_in(&mut app, "oth");
    enter(&mut app);
    answer(&mut app, Verdict::Refused);
    assert_eq!(app.error(), Some("Wrong password"));
    assert_eq!(app.surfaces().len(), 2);

    type_in(&mut app, "er");
    assert_eq!(app.error(), None, "typing again takes the message away");
    enter(&mut app);
    answer(&mut app, Verdict::Broken);
    assert_eq!(app.error(), Some("Could not check the password"));
    assert_eq!(app.surfaces().len(), 2);

    type_in(&mut app, "right");
    enter(&mut app);
    answer(&mut app, Verdict::Accepted);
    assert!(app.is_unlocked());
    assert_eq!(app.surfaces().len(), 0);
    assert_eq!(asked.borrow().as_slice(), ["wrong", "other", "right"]);
}

#[test]
fn a_verdict_nobody_asked_for_opens_nothing() {
    let (mut app, _) = lock();
    answer(&mut app, Verdict::Accepted);
    assert!(!app.is_unlocked());
}

#[test]
fn escape_and_ctrl_u_clear_what_was_typed() {
    let (mut app, asked) = lock();
    type_in(&mut app, "one");
    press(&mut app, Key::Escape, None, false);
    type_in(&mut app, "two");
    press(&mut app, Key::Char('u'), Some("\u{15}"), true);
    type_in(&mut app, "three");
    enter(&mut app);
    assert_eq!(asked.borrow().as_slice(), ["three"]);
}

#[test]
fn a_refused_lock_stops_asking() {
    let (mut app, _) = lock();
    let cmds = app.on_session_lock(SessionLockEvent::Denied, Instant::now());
    assert!(cmds.contains(&AppCommand::Quit));
    assert_eq!(app.surfaces().len(), 0);
}

#[test]
fn typing_reaches_it_without_clicking_the_field() {
    let (mut app, asked) = lock();
    let mut session = HeadlessSession::<LockMsg>::new((1646.0, 1029.0), 1.0);
    session.render_surface(&mut app, 0, SurfaceSize::Stretch);
    session.advance(Duration::from_secs(1));
    session.render_surface(&mut app, 0, SurfaceSize::Stretch);
    let mut messages = Vec::new();
    for key in [Key::Char('p'), Key::Enter] {
        let typed = (key == Key::Char('p')).then(|| "p".to_owned());
        messages.extend(session.send_key(key, typed.as_deref()));
    }
    for message in messages {
        let _ = app.update(0, message, session.now());
    }
    assert_eq!(asked.borrow().as_slice(), ["p"]);
}

#[test]
fn a_finger_unlocks_beside_the_password_only_while_one_is_waited_for() {
    let (mut app, _asked) = lock();
    let now = Instant::now();
    let _ = app.handle_event(LockEvent::Finger(Finger::Accepted), now);
    assert!(!app.is_unlocked(), "nobody was waiting for a finger");

    let waits = Rc::new(std::cell::Cell::new(0));
    let started = Rc::clone(&waits);
    app.watch_finger(Box::new(move || started.set(started.get() + 1)));
    assert_eq!(waits.get(), 0, "not before the screen is locked");
    let _ = app.on_session_lock(SessionLockEvent::Locked, now);
    let says = Finger::Says("Place your finger on the reader".to_owned());
    let _ = app.handle_event(LockEvent::Finger(says), now);
    let _ = app.handle_event(LockEvent::Finger(Finger::Accepted), now);
    assert!(app.is_unlocked());
    assert_eq!(waits.get(), 1);
}

#[test]
fn the_finger_wait_stops_for_a_sleep_and_starts_again_on_waking() {
    let (mut app, _asked) = lock();
    let now = Instant::now();
    let waits = Rc::new(std::cell::Cell::new(0));
    let stops = Rc::new(std::cell::Cell::new(0));
    let (started, stopped) = (Rc::clone(&waits), Rc::clone(&stops));
    app.watch_finger(Box::new(move || started.set(started.get() + 1)));
    app.stop_finger(Box::new(move || stopped.set(stopped.get() + 1)));
    let _ = app.on_session_lock(SessionLockEvent::Locked, now);
    let says = Finger::Says("Place your finger on the reader".to_owned());
    let _ = app.handle_event(LockEvent::Finger(says), now);
    assert_eq!((waits.get(), stops.get()), (1, 0));

    let _ = app.handle_event(LockEvent::Sleep(true), now);
    assert_eq!(stops.get(), 1, "stopped before the machine sleeps");
    let _ = app.handle_event(LockEvent::Finger(Finger::Paused), now);
    assert_eq!(waits.get(), 1, "not while asleep");
    let _ = app.handle_event(LockEvent::Sleep(false), now);
    assert_eq!(waits.get(), 2, "again on waking");

    // Woken before the stopped wait had ended: it starts once it has.
    let _ = app.handle_event(LockEvent::Sleep(true), now);
    let _ = app.handle_event(LockEvent::Sleep(false), now);
    assert_eq!(waits.get(), 2);
    let _ = app.handle_event(LockEvent::Finger(Finger::Paused), now);
    assert_eq!(waits.get(), 3);
}

#[test]
fn the_power_menu_acts_once_and_escape_only_closes_it() {
    let (mut app, asked) = lock();
    let done = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&done);
    app.on_power(Box::new(move |action| seen.borrow_mut().push(action)));
    let now = Instant::now();

    type_in(&mut app, "kept");
    let _ = app.update(0, LockMsg::PowerMenu, now);
    assert!(app.is_power_menu_open());
    press(&mut app, Key::Escape, None, false);
    assert!(!app.is_power_menu_open());

    let _ = app.update(0, LockMsg::PowerMenu, now);
    let _ = app.update(0, LockMsg::Power(SessionAction::Suspend), now);
    assert!(!app.is_power_menu_open());
    assert_eq!(done.borrow().as_slice(), [SessionAction::Suspend]);
    assert!(!app.is_unlocked());

    enter(&mut app);
    assert_eq!(asked.borrow().as_slice(), ["kept"], "Esc left the text");
}

#[test]
fn a_finger_it_does_not_know_unlocks_nothing() {
    let (mut app, _) = lock();
    app.watch_finger(Box::new(|| {}));
    let now = Instant::now();
    let _ = app.on_session_lock(SessionLockEvent::Locked, now);
    let missed = Finger::Missed("Failed to match fingerprint".to_owned());
    let _ = app.handle_event(LockEvent::Finger(missed), now);
    assert!(!app.is_unlocked());
    assert_eq!(app.surfaces().len(), 2);
}

#[test]
fn a_screen_plugged_in_while_locked_is_covered_and_one_unplugged_is_let_go() {
    let (mut app, _) = lock();
    let mut session = HeadlessSession::<LockMsg>::new((1920.0, 1080.0), 1.0);
    let _ = session.set_outputs(
        &mut app,
        vec![
            OutputInfo::new("eDP-1".to_owned(), (1920, 1080)),
            OutputInfo::new("DP-1".to_owned(), (2560, 1440)),
        ],
    );
    let on = |app: &LockApp| -> Vec<String> {
        let mut names: Vec<String> = app
            .surfaces()
            .into_iter()
            .filter_map(|(_, spec)| spec.output)
            .collect();
        names.sort();
        names
    };
    assert_eq!(on(&app), ["DP-1", "eDP-1"]);
    let dp = app
        .surfaces()
        .into_iter()
        .find(|(_, s)| s.output.as_deref() == Some("DP-1"))
        .map(|(id, _)| id);

    let _ = session.remove_output(&mut app, "DP-1");
    assert_eq!(on(&app), ["eDP-1"]);

    let _ = session.add_output(&mut app, OutputInfo::new("DP-1".to_owned(), (2560, 1440)));
    assert_eq!(on(&app), ["DP-1", "eDP-1"]);
    let replugged = app
        .surfaces()
        .into_iter()
        .find(|(_, s)| s.output.as_deref() == Some("DP-1"))
        .map(|(id, _)| id);
    assert_ne!(replugged, dp, "a new surface, not the old one's id");
}
