//! Calendar links: iCalendar feeds fetched over the web, kept on disk, and read
//! into the events around today.
//!
//! A link is usually a secret (anyone who has it can read the calendar), so it
//! is never logged, never put on a command line, and its copy on disk is
//! readable by the user only.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::str::FromStr;
use std::time::Duration;

use calcard::common::timezone::Tz;
use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarProperty, ICalendarValue,
    dates::TimeOrDelta,
};
use calcard::{Entry, Parser};
use futures_util::future::join_all;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::warn;

use crate::model::{Calendar, CalendarEvent, CalendarState, Command, EventTime, Secret, Update};
use crate::runtime::Sink;

/// How often every link is read again.
const EVERY: Duration = Duration::from_secs(15 * 60);
/// How soon a link that could not be read is tried again.
const RETRY: Duration = Duration::from_secs(60);
/// Events are read this far back and ahead of today.
const DAYS_BACK: i64 = 366;
const DAYS_AHEAD: i64 = 400;
/// The most times one repeating event is walked through.
const MOST_REPEATS: usize = 20_000;

/// A link as it will be fetched, or `None` if `input` is not a web address.
pub fn calendar_link(input: &str) -> Option<String> {
    let input = input.trim();
    if input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = input.split_once("://")?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "webcal" | "webcals" | "https" => "https",
        "http" => "http",
        _ => return None,
    };
    (!rest.is_empty() && !rest.starts_with('/')).then(|| format!("{scheme}://{rest}"))
}

/// The server a link points at, which is safe to show.
pub fn link_host(link: &str) -> &str {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority.rsplit('@').next().unwrap_or(authority)
}

#[derive(Debug, Default, PartialEq)]
struct Feed {
    name: Option<String>,
    events: Vec<CalendarEvent>,
}

/// Read a feed's events between the two days, as seen in `zone`. `None` if
/// this is not a calendar at all.
fn read(text: &str, zone: &TimeZone, from: Date, to: Date) -> Option<Feed> {
    let Entry::ICalendar(calendar) = Parser::new(text).entry() else {
        return None;
    };
    let name = calendar
        .components
        .first()
        .and_then(|root| {
            root.entries.iter().find(|entry| {
                matches!(&entry.name, ICalendarProperty::Other(name) if name.eq_ignore_ascii_case("X-WR-CALNAME"))
            })
        })
        .and_then(|entry| entry.values.first())
        .and_then(ICalendarValue::as_text)
        .map(unescape)
        .filter(|name| !name.is_empty());

    // One series at a time: the library matches a changed occurrence to its
    // series by time alone.
    let zones: Vec<&ICalendarComponent> = calendar.timezones().collect();
    let mut series: BTreeMap<String, Vec<&ICalendarComponent>> = BTreeMap::new();
    for (at, component) in calendar.components.iter().enumerate() {
        if component.component_type == ICalendarComponentType::VEvent {
            let uid = component
                .uid()
                .map_or_else(|| format!("#{at}"), str::to_owned);
            series.entry(uid).or_default().push(component);
        }
    }

    let utc = Tz::from_str("UTC").ok()?;
    let local = zone
        .iana_name()
        .and_then(|name| Tz::from_str(name).ok())
        .unwrap_or(utc);
    let horizon = to.checked_add(1.day()).unwrap_or(to);
    let mut events = Vec::new();
    for parts in series.into_values() {
        let mut one = ICalendar {
            components: zones
                .iter()
                .copied()
                .chain(parts.iter().copied())
                .cloned()
                .collect(),
        };
        for component in &mut one.components {
            if component.component_type == ICalendarComponentType::VEvent {
                prepare(component, horizon);
            }
        }
        // The library repeats a time given in UTC as though it were local, so
        // such a series is walked through in UTC.
        let default = if parts.iter().any(|part| in_utc(part)) {
            utc
        } else {
            local
        };
        for found in one.expand_dates(default, MOST_REPEATS).events {
            let Some(component) = one.components.get(found.comp_id as usize) else {
                continue;
            };
            if text_of(component, &ICalendarProperty::Status).eq_ignore_ascii_case("CANCELLED") {
                continue;
            }
            let start = found.start.timestamp();
            let end = match found.end {
                TimeOrDelta::Time(end) => end.timestamp(),
                TimeOrDelta::Delta(delta) => start.saturating_add(delta.num_seconds()),
            };
            let (Ok(start), Ok(end)) = (
                Timestamp::from_second(start),
                Timestamp::from_second(end.max(start)),
            ) else {
                continue;
            };
            let all_day = component.entries.iter().any(|entry| {
                entry.name == ICalendarProperty::Dtstart
                    && matches!(entry.values.first(), Some(ICalendarValue::PartialDateTime(at)) if !at.has_time())
            });
            let first = start.to_zoned(zone.clone()).date();
            let when = if all_day {
                // The end given is the day after the last.
                let after = end.to_zoned(zone.clone()).date();
                let last = after.yesterday().map_or(first, |day| day.max(first));
                EventTime::Days { first, last }
            } else {
                EventTime::At { start, end }
            };
            let last = match when {
                EventTime::Days { last, .. } => last,
                EventTime::At { end, .. } => end.to_zoned(zone.clone()).date(),
            };
            if last < from || first > to {
                continue;
            }
            let title = unescape(&text_of(component, &ICalendarProperty::Summary));
            events.push(CalendarEvent {
                title: if title.is_empty() {
                    "Untitled".to_owned()
                } else {
                    title
                },
                place: unescape(&text_of(component, &ICalendarProperty::Location)),
                when,
            });
        }
    }
    Some(Feed { name, events })
}

/// Whether the event's start is written as a UTC time.
fn in_utc(component: &ICalendarComponent) -> bool {
    component
        .property(&ICalendarProperty::Dtstart)
        .and_then(|entry| entry.values.first())
        .is_some_and(
            |value| matches!(value, ICalendarValue::PartialDateTime(at) if at.tz_hour.is_some()),
        )
}

/// Make one event fit for expanding: a series that never ends is stopped at
/// `horizon`, and revision numbers go, so a changed occurrence replaces the
/// one it was made from even when the two were revised unequally.
fn prepare(component: &mut ICalendarComponent, horizon: Date) {
    component
        .entries
        .retain(|entry| entry.name != ICalendarProperty::Sequence);
    for entry in &mut component.entries {
        for value in &mut entry.values {
            let ICalendarValue::RecurrenceRule(rule) = value else {
                continue;
            };
            let past = rule.until.as_ref().is_none_or(|until| {
                let day = (until.year, until.month, until.day);
                let end = (
                    u16::try_from(horizon.year()).ok(),
                    u8::try_from(horizon.month()).ok(),
                    u8::try_from(horizon.day()).ok(),
                );
                day > end
            });
            if rule.count.is_none() && past {
                let until = rule.until.get_or_insert_default();
                until.year = u16::try_from(horizon.year()).ok();
                until.month = u8::try_from(horizon.month()).ok();
                until.day = u8::try_from(horizon.day()).ok();
                until.hour = Some(0);
                until.minute = Some(0);
                until.second = Some(0);
            }
        }
    }
}

fn text_of(component: &ICalendarComponent, property: &ICalendarProperty) -> String {
    component
        .property(property)
        .and_then(|entry| entry.values.first())
        .and_then(ICalendarValue::as_text)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Line breaks in a title or place would break its row.
fn unescape(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where one link's last answer is kept.
fn cache_file(dir: &Path, link: &str) -> PathBuf {
    // FNV-1a: the name only has to be the same from one run to the next.
    let hash = link.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    dir.join(format!("{hash:016x}.ics"))
}

fn keep(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let part = file.with_extension("part");
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?
        .write_all(text.as_bytes())?;
    std::fs::rename(part, file)
}

/// Drop the copies of links that were removed.
fn forget_others(dir: &Path, links: &[Secret]) {
    let kept: BTreeSet<PathBuf> = links
        .iter()
        .map(|link| cache_file(dir, link.expose()))
        .collect();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "ics")
            && !kept.contains(&path)
            && let Err(err) = std::fs::remove_file(&path)
        {
            warn!(%err, "could not forget a calendar");
        }
    }
}

/// Ask `curl` for the link, which reaches it on standard input.
async fn fetch(curl: &Path, link: &str) -> Option<String> {
    let mut child = tokio::process::Command::new(curl)
        .args([
            "--silent",
            "--fail",
            "--location",
            "--compressed",
            "--max-time",
            "30",
            "--max-filesize",
            "20000000",
            "--proto",
            "=http,https",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| warn!(%err, "could not run curl"))
        .ok()?;
    let quoted = link.replace('\\', "\\\\").replace('"', "\\\"");
    let mut input = child.stdin.take()?;
    input
        .write_all(format!("url = \"{quoted}\"\n").as_bytes())
        .await
        .ok()?;
    drop(input);
    let output = child.wait_with_output().await.ok()?;
    if !output.status.success() {
        warn!(host = link_host(link), status = %output.status, "could not fetch a calendar");
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn window() -> (TimeZone, Date, Date) {
    let zone = TimeZone::system();
    let today = Timestamp::now().to_zoned(zone.clone()).date();
    let back = today.saturating_add((-DAYS_BACK).days());
    let ahead = today.saturating_add(DAYS_AHEAD.days());
    (zone, back, ahead)
}

/// Reading a large calendar takes a while, so it is done off the loop.
async fn parse(text: String) -> Option<Feed> {
    let (zone, from, to) = window();
    tokio::task::spawn_blocking(move || read(&text, &zone, from, to))
        .await
        .ok()
        .flatten()
}

fn calendar(link: &str, feed: Feed, state: CalendarState) -> Calendar {
    Calendar {
        name: feed.name.unwrap_or_else(|| link_host(link).to_owned()),
        state,
        events: feed.events,
    }
}

/// What is already known of a link, before asking for it.
async fn kept(dir: Option<&Path>, link: &str) -> Calendar {
    let text = dir.and_then(|dir| std::fs::read_to_string(cache_file(dir, link)).ok());
    let feed = match text {
        Some(text) => parse(text).await,
        None => None,
    };
    calendar(link, feed.unwrap_or_default(), CalendarState::Loading)
}

/// Fetch one link; `before` is what to go on showing if it cannot be.
async fn refreshed(curl: &Path, dir: Option<&Path>, link: &str, before: Calendar) -> Calendar {
    let text = fetch(curl, link).await;
    let feed = match &text {
        Some(text) => parse(text.clone()).await,
        None => None,
    };
    let Some(feed) = feed else {
        return Calendar {
            state: CalendarState::Failed,
            ..before
        };
    };
    if let (Some(dir), Some(text)) = (dir, text)
        && let Err(err) = keep(&cache_file(dir, link), &text)
    {
        warn!(%err, "could not keep a calendar");
    }
    calendar(link, feed, CalendarState::Read)
}

pub(crate) async fn run(
    curl: PathBuf,
    dir: Option<PathBuf>,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut links: Vec<Secret> = Vec::new();
    let mut shown: Vec<Calendar> = Vec::new();
    let mut again = Instant::now() + EVERY;
    loop {
        let changed = tokio::select! {
            command = commands.recv() => {
                match command {
                    Some(Command::SetCalendars(new)) => {
                        links = new;
                        true
                    }
                    // Only `RefreshCalendars` is routed here besides.
                    Some(_) => false,
                    None => return,
                }
            }
            () = tokio::time::sleep_until(again), if !links.is_empty() => false,
        };
        if changed {
            if let Some(dir) = &dir {
                forget_others(dir, &links);
            }
            shown = join_all(links.iter().map(|l| kept(dir.as_deref(), l.expose()))).await;
            sink.update(Update::Calendars(shown.clone()));
        }
        let before = std::mem::take(&mut shown);
        shown = join_all(
            links
                .iter()
                .zip(before)
                .map(|(link, was)| refreshed(&curl, dir.as_deref(), link.expose(), was)),
        )
        .await;
        sink.update(Update::Calendars(shown.clone()));
        let failed = shown.iter().any(|c| c.state == CalendarState::Failed);
        again = Instant::now() + if failed { RETRY } else { EVERY };
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    const FEED: &str = "BEGIN:VCALENDAR\r
VERSION:2.0\r
X-WR-CALNAME:Work\r
BEGIN:VEVENT\r
UID:standup\r
SUMMARY:Stand-up\r
DTSTART;TZID=Asia/Kolkata:20200106T093000\r
DTEND;TZID=Asia/Kolkata:20200106T100000\r
RRULE:FREQ=WEEKLY;BYDAY=MO\r
EXDATE;TZID=Asia/Kolkata:20261019T093000\r
SEQUENCE:0\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:standup\r
RECURRENCE-ID;TZID=Asia/Kolkata:20261026T093000\r
SUMMARY:Stand-up\\, late\r
DTSTART;TZID=Asia/Kolkata:20261026T110000\r
DTEND;TZID=Asia/Kolkata:20261026T113000\r
SEQUENCE:3\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:review\r
SUMMARY:Review\r
LOCATION:Room 2\r
DTSTART:20261012T040000Z\r
DURATION:PT1H\r
RRULE:FREQ=WEEKLY;COUNT=2\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:holiday\r
SUMMARY:Holiday\r
DTSTART;VALUE=DATE:20261020\r
DTEND;VALUE=DATE:20261022\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:off\r
SUMMARY:Called off\r
STATUS:CANCELLED\r
DTSTART:20261015T040000Z\r
END:VEVENT\r
END:VCALENDAR\r
";

    fn read_october() -> Feed {
        let zone = TimeZone::get("Asia/Kolkata").expect("zone");
        let mut feed =
            read(FEED, &zone, date(2026, 10, 12), date(2026, 10, 31)).expect("a calendar");
        feed.events.sort_by(|a, b| a.title.cmp(&b.title));
        feed.events.sort_by_key(|e| match e.when {
            EventTime::At { start, .. } => start,
            EventTime::Days { first, .. } => {
                first.to_zoned(zone.clone()).expect("midnight").timestamp()
            }
        });
        feed
    }

    #[test]
    fn repeats_changes_and_all_day_events_are_read() {
        let feed = read_october();
        assert_eq!(feed.name.as_deref(), Some("Work"));
        let zone = TimeZone::get("Asia/Kolkata").expect("zone");
        let listed: Vec<String> = feed
            .events
            .iter()
            .map(|e| match e.when {
                EventTime::At { start, .. } => {
                    let at = start.to_zoned(zone.clone());
                    format!("{} {}", at.strftime("%d %H:%M"), e.title)
                }
                EventTime::Days { first, last } => {
                    format!("{}-{} {}", first.day(), last.day(), e.title)
                }
            })
            .collect();
        // The 19th's stand-up is excluded, the 26th's moved, the review ends
        // after two, and the cancelled event is left out.
        assert_eq!(
            listed,
            [
                "12 09:30 Review",
                "12 09:30 Stand-up",
                "19 09:30 Review",
                "20-21 Holiday",
                "26 11:00 Stand-up, late",
            ]
        );
    }

    #[test]
    fn a_web_page_is_not_a_calendar() {
        let zone = TimeZone::UTC;
        let page = "<!doctype html><title>Sign in</title>";
        assert!(read(page, &zone, date(2026, 1, 1), date(2026, 2, 1)).is_none());
    }

    #[test]
    fn links_are_web_addresses() {
        assert_eq!(
            calendar_link(" webcal://example.test/a.ics ").as_deref(),
            Some("https://example.test/a.ics")
        );
        assert_eq!(calendar_link("file:///etc/passwd"), None);
        assert_eq!(calendar_link("https://a b"), None);
        assert_eq!(calendar_link("holiday"), None);
        assert_eq!(link_host("https://me:pw@host.test/x?key=1"), "host.test");
    }
}
