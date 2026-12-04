//! The login screen: it quits only once greetd has taken the password.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use triton::clock::Clock;
use triton::testing::KeyPress;
use triton::{cli::CliCommand, cli::parse_args};
use triton::{
    session::greeter::GreeterApp, session::greeter::GreeterEvent, session::greeter::GreeterMsg,
    session::greeter::GreeterOptions, session::greeter::Person,
};
use triton_engine::{AppCommand, Key, ShellApp};
use triton_services::greetd::Session;

type Asked = Rc<RefCell<Vec<(String, String, String)>>>;

fn greeter() -> (GreeterApp, Asked) {
    let asked = Asked::default();
    let seen = Rc::clone(&asked);
    let people = ["ada", "mia"]
        .map(|login| Person {
            login: login.to_owned(),
            name: login.to_owned(),
        })
        .into();
    let sessions = ["niri", "other"]
        .map(|id| Session {
            id: id.to_owned(),
            name: id.to_owned(),
            command: vec![id.to_owned()],
        })
        .into();
    let app = GreeterApp::new(
        people,
        sessions,
        Clock::fixed(0, 0, 0, Instant::now()),
        Box::new(move |attempt| {
            seen.borrow_mut().push((
                attempt.login,
                attempt.password.expose().to_owned(),
                attempt.session.id,
            ));
        }),
        Box::new(|_| {}),
    );
    (app, asked)
}

fn press(app: &mut GreeterApp, key: Key, typed: Option<&str>) {
    let press = KeyPress {
        key,
        utf8: typed.map(str::to_owned),
        ctrl: false,
        shift: false,
    };
    let _ = app.update(0, GreeterMsg::Key(press), Instant::now());
}

fn sign_in(app: &mut GreeterApp, password: &str) {
    for c in password.chars() {
        press(app, Key::Char(c), Some(&c.to_string()));
    }
    press(app, Key::Enter, None);
}

fn answer(app: &mut GreeterApp, outcome: Result<(), &str>) -> bool {
    let outcome = outcome.map_err(str::to_owned);
    app.handle_event(GreeterEvent::Outcome(outcome), Instant::now())
        .iter()
        .any(|command| matches!(command, AppCommand::Quit))
}

#[test]
fn a_refused_password_says_why_and_an_accepted_one_ends_the_greeter() {
    let (mut app, asked) = greeter();
    sign_in(&mut app, "nope");
    assert!(app.is_busy());
    // Nothing more is taken while greetd is thinking.
    sign_in(&mut app, "again");
    assert_eq!(asked.borrow().len(), 1);

    assert!(!answer(&mut app, Err("Wrong password")));
    assert_eq!(app.error(), Some("Wrong password"));

    sign_in(&mut app, "right");
    assert!(answer(&mut app, Ok(())));
    assert_eq!(asked.borrow()[1].1, "right");
}

#[test]
fn arrows_and_the_picker_choose_who_and_what() {
    let (mut app, asked) = greeter();
    press(&mut app, Key::Right, None);
    let _ = app.update(0, GreeterMsg::Session(1), Instant::now());
    sign_in(&mut app, "pw");
    assert_eq!(
        asked.borrow()[0],
        ("mia".to_owned(), "pw".to_owned(), "other".to_owned())
    );
}

#[test]
fn the_last_person_and_session_come_back() {
    let dir = std::env::temp_dir().join(format!("triton-greeter-{}", std::process::id()));
    let file = dir.join("greeter");
    let (mut first, _) = greeter();
    first.remember_in(file.clone());
    press(&mut first, Key::Right, None);
    let _ = first.update(0, GreeterMsg::Session(1), Instant::now());
    sign_in(&mut first, "pw");
    assert!(answer(&mut first, Ok(())));

    let (mut next, _) = greeter();
    next.remember_in(file);
    assert_eq!(next.selected(), 1);
    assert_eq!(next.session().map(|s| s.id.as_str()), Some("other"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn someone_not_listed_types_their_name() {
    let (mut app, asked) = greeter();
    press(&mut app, Key::Left, None);
    assert!(app.is_other());
    // A password alone is not enough.
    sign_in(&mut app, "pw");
    assert!(asked.borrow().is_empty());
    for c in "eve".chars() {
        let typed = KeyPress {
            key: Key::Char(c),
            utf8: Some(c.to_string()),
            ctrl: false,
            shift: false,
        };
        let _ = app.update(0, GreeterMsg::NameKey(typed), Instant::now());
    }
    press(&mut app, Key::Enter, None);
    assert_eq!(asked.borrow()[0].0, "eve");
}

#[test]
fn the_command_line_takes_demo_and_wallpaper() {
    assert_eq!(
        parse_args(["greeter", "--demo", "--wallpaper=/tmp/a.png"]).unwrap(),
        CliCommand::Greeter(GreeterOptions {
            demo: true,
            wallpaper: Some("/tmp/a.png".into()),
        })
    );
    assert!(parse_args(["greeter", "--nonsense"]).is_err());
}
