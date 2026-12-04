//! Calendar links against a stand-in web server, fetched with the real `curl`.

#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::{Bus, start};
use triton_services::{CalendarState, Command, Secret};

/// Serve one calendar with an event today to every request, except `/gone`.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let today = jiff::Timestamp::now().strftime("%Y%m%d").to_string();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().map(Result::unwrap) {
            let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
            let request = lines.next().unwrap_or_default();
            lines.take_while(|line| !line.is_empty()).count();
            let (status, body) = if request.contains("/gone") {
                ("404 Not Found", String::new())
            } else {
                let body = format!(
                    "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Team\r\nBEGIN:VEVENT\r\nUID:1\r\n\
                     SUMMARY:Lunch\r\nDTSTART:{today}T120000Z\r\nDURATION:PT1H\r\n\
                     END:VEVENT\r\nEND:VCALENDAR\r\n"
                );
                ("200 OK", body)
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

#[test]
fn a_link_is_fetched_and_kept_for_the_user_alone() {
    let Some(bus) = Bus::start() else {
        return;
    };
    let address = serve();
    let kept = tempfile::tempdir().unwrap();
    let mut config = bus.config();
    config.curl = PathBuf::from("curl");
    config.calendar_cache = Some(kept.path().join("calendar"));
    let (services, mut seen) = start(config);

    services.send(Command::SetCalendars(vec![
        Secret::new(format!("{address}/team.ics")),
        Secret::new(format!("{address}/gone")),
    ]));
    seen.until("both links answered", |state| {
        matches!(
            state.calendars.as_slice(),
            [team, gone] if team.state == CalendarState::Read
                && team.name == "Team"
                && team.events.len() == 1
                && gone.state == CalendarState::Failed
        )
    });

    let files: Vec<_> = std::fs::read_dir(kept.path().join("calendar"))
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().permissions().mode() & 0o777)
        .collect();
    assert_eq!(files, [0o600]);

    // A removed link's copy goes with it.
    services.send(Command::SetCalendars(Vec::new()));
    seen.until("no calendars", |state| state.calendars.is_empty());
    assert_eq!(
        std::fs::read_dir(kept.path().join("calendar"))
            .unwrap()
            .count(),
        0
    );
}
