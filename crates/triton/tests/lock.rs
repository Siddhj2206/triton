//! The lock screen: it opens for a password that was accepted, and for nothing
//! else.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use triton::KeyPress;
use triton::bar::BarClock;
use triton::lock::{LockApp, LockEvent, LockMsg, UNLOCK_GRACE, User, Verdict};
use triton_engine::{
    AppCommand, HeadlessSession, Key, OutputInfo, SessionLockEvent, ShellApp, SurfaceKind,
    SurfaceSize,
};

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
    let mut app = LockApp::new(user, BarClock::fixed(0, 0, 0, now), now, check);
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
    // Keys while it checks go nowhere.
    type_in(&mut app, "more");
    enter(&mut app);
    answer(&mut app, Verdict::Refused);
    assert_eq!(app.error(), Some("Wrong password"));
    assert_eq!(app.surfaces().len(), 2);

    type_in(&mut app, "other");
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
fn it_waits_before_quitting_so_the_unlock_is_sent() {
    let (mut app, _) = lock();
    let cmds = app.on_session_lock(SessionLockEvent::Unlocked, Instant::now());
    assert!(!cmds.contains(&AppCommand::Quit));
    assert!(matches!(
        cmds.as_slice(),
        [AppCommand::ScheduleTimer { delay, .. }] if *delay == UNLOCK_GRACE
    ));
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
