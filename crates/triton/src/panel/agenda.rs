//! The right of the calendar view: what is on today and tomorrow, or on the day
//! picked, from the calendar links.

use std::collections::HashMap;

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::agenda as m;
use triton_design::metric::centre;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, FontSpec, NodeKey, Rgba, ViewContext, box_, col, icon, row, text,
};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, ListFill, ScrollAreaOptions, button, empty_state, list_group,
    scroll_area,
};
use triton_services::{Calendar, CalendarEvent, CalendarState, EventTime};

use super::centre::{CentreMsg, State};
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// An event as it falls on one day.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// Which calendar, for its color.
    calendar: usize,
    title: String,
    place: String,
    /// The time column's two lines.
    when: String,
    until: Option<String>,
    /// All day first, then by the clock.
    order: (u8, i64),
}

/// The first and last day an event touches.
fn span(when: EventTime, zone: &TimeZone) -> (Date, Date) {
    match when {
        EventTime::Days { first, last } => (first, last),
        EventTime::At { start, end } => {
            let first = start.to_zoned(zone.clone()).date();
            let last = end.to_zoned(zone.clone()).datetime();
            // Ending at midnight is not being on that day.
            let midnight = last == DateTime::from_parts(last.date(), jiff::civil::Time::midnight());
            let last = match last.date().yesterday() {
                Ok(before) if midnight && before >= first => before,
                _ => last.date(),
            };
            (first, last)
        }
    }
}

/// The days between `from` and `to` that have something on, each with the
/// calendar of every event on it.
pub(super) fn marked(
    calendars: &[Calendar],
    zone: &TimeZone,
    from: Date,
    to: Date,
) -> HashMap<Date, Vec<usize>> {
    let mut days: HashMap<Date, Vec<usize>> = HashMap::new();
    let events = calendars
        .iter()
        .enumerate()
        .flat_map(|(at, c)| c.events.iter().map(move |e| (at, e)));
    for (calendar, event) in events {
        let (first, last) = span(event.when, zone);
        let mut day = first.max(from);
        while day <= last.min(to) {
            days.entry(day).or_default().push(calendar);
            let Ok(next) = day.tomorrow() else {
                break;
            };
            day = next;
        }
    }
    days
}

fn entry(
    calendar: usize,
    event: &CalendarEvent,
    day: Date,
    zone: &TimeZone,
    twelve_hour: bool,
) -> Option<Entry> {
    let (first, last) = span(event.when, zone);
    if day < first || day > last {
        return None;
    }
    let form = if twelve_hour { "%-I:%M %p" } else { "%H:%M" };
    let (when, until, order) = match event.when {
        EventTime::Days { .. } => ("All day".to_owned(), None, (0, 0)),
        EventTime::At { start, end } => {
            let clock = |at: jiff::Timestamp| at.to_zoned(zone.clone()).strftime(form).to_string();
            match (day == first, day == last) {
                (true, true) => (
                    clock(start),
                    (end > start).then(|| clock(end)),
                    (1, start.as_second()),
                ),
                (true, false) => (clock(start), None, (1, start.as_second())),
                (false, true) => ("Until".to_owned(), Some(clock(end)), (0, 1)),
                (false, false) => ("All day".to_owned(), None, (0, 0)),
            }
        }
    };
    Some(Entry {
        calendar,
        title: event.title.clone(),
        place: event.place.clone(),
        when,
        until,
        order,
    })
}

fn on(calendars: &[Calendar], day: Date, zone: &TimeZone, twelve_hour: bool) -> Vec<Entry> {
    let mut entries: Vec<Entry> = calendars
        .iter()
        .enumerate()
        .flat_map(|(at, c)| c.events.iter().map(move |event| (at, event)))
        .filter_map(|(at, event)| entry(at, event, day, zone, twelve_hour))
        .collect();
    entries.sort_by(|a, b| (a.order, &a.title).cmp(&(b.order, &b.title)));
    entries
}

/// Each calendar keeps one color.
pub(super) fn color(calendar: usize, theme: &Theme) -> Rgba {
    let s = &theme.scheme;
    let colors = [s.primary, s.tertiary, s.signal_info, s.signal_warn];
    Rgba::from_color(colors[calendar % colors.len()])
}

fn event_row(entry: &Entry, theme: &Theme) -> Element<ShellMessage> {
    let on = Rgba::from_color(theme.scheme.on_surface);
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let mut time = col().w(m::TIME).flex_shrink(0.0).child(text(
        entry.when.clone(),
        FontSpec::from(TypeStyle::LABEL_L).tabular(),
        on,
    ));
    if let Some(until) = &entry.until {
        time = time.child(text(
            until.clone(),
            FontSpec::from(TypeStyle::BODY_S).tabular(),
            quiet,
        ));
    }
    let mut names = col()
        .flex_1()
        .min_w(0.0)
        .child(text(entry.title.clone(), TypeStyle::LABEL_L, on).truncate());
    if !entry.place.is_empty() {
        names = names.child(text(entry.place.clone(), TypeStyle::BODY_S, quiet).truncate());
    }
    row()
        .w_full()
        .min_h(m::ROW)
        .px(m::PAD_X)
        .py(m::PAD_Y)
        .gap(m::GAP)
        .items_center()
        .child(time)
        .child(
            box_()
                .size(m::MARK_W, m::MARK_H)
                .flex_shrink(0.0)
                .rounded(m::MARK_W * 0.5)
                .bg(color(entry.calendar, theme)),
        )
        .child(names)
}

/// A day's heading over its events, or over the news that there are none.
fn day(title: String, entries: &[Entry], theme: &Theme) -> Element<ShellMessage> {
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let rows: Vec<Element<ShellMessage>> = if entries.is_empty() {
        vec![
            row()
                .w_full()
                .min_h(m::ROW)
                .gap(m::GAP)
                .items_center()
                .justify_center()
                .child(icon(
                    Icon::EventAvailable,
                    IconStyle::Outlined,
                    SIZE.icon_s,
                    quiet,
                ))
                .child(text("Nothing scheduled", TypeStyle::BODY_M, quiet)),
        ]
    } else {
        entries.iter().map(|e| event_row(e, theme)).collect()
    };
    col()
        .w_full()
        .gap(m::HEADING_GAP)
        .child(
            box_()
                .px(m::HEADING_PAD)
                .child(text(title, TypeStyle::LABEL_L, quiet)),
        )
        .child(list_group(ListFill::Veil, theme, rows))
}

/// Says which calendar could not be brought up to date.
fn failure(failed: &Calendar, theme: &Theme) -> Element<ShellMessage> {
    let ink = theme.scheme.error;
    row()
        .w_full()
        .flex_shrink(0.0)
        .px(m::HEADING_PAD)
        .gap(m::HEADING_GAP)
        .items_center()
        .child(icon(Icon::Warning, IconStyle::Outlined, SIZE.icon_s, ink))
        .child(
            text(
                format!("Could not update {}", failed.name),
                TypeStyle::BODY_S,
                ink,
            )
            .truncate(),
        )
}

pub(super) fn view(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let calendars = &state.system.calendars;
    if calendars.is_empty() {
        let add = button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("calendar-add"),
                label: "Add a calendar".to_owned(),
                tone: ButtonTone::Tonal,
                size: ButtonSize::S,
                on_click: Some(Box::new(|| ShellMessage::Centre(CentreMsg::AddCalendar))),
                ..Button::default()
            },
        );
        return col()
            .h_full()
            .items_center()
            .child(empty_state(Some(Icon::Event), "No calendars", None, theme))
            .child(box_().p(Edges::new(0.0, 0.0, centre::PAD, 0.0)).child(add));
    }

    let zone = TimeZone::system();
    let listed = |date: Date| on(calendars, date, &zone, state.twelve_hour);
    let mut days = col().w_full().flex_shrink(0.0).gap(m::DAY_GAP);
    if view.picked == view.today {
        days = days.child(day("Today".to_owned(), &listed(view.today), theme));
        if let Ok(next) = view.today.tomorrow() {
            days = days.child(day("Tomorrow".to_owned(), &listed(next), theme));
        }
    } else {
        let title = view.picked.strftime("%A %-d %B").to_string();
        days = days.child(day(title, &listed(view.picked), theme));
    }
    let failed = calendars
        .iter()
        .find(|c| matches!(c.state, CalendarState::Failed | CalendarState::NotPublic));
    let room = centre::HEIGHT - 2.0 * centre::PAD - failed.map_or(0.0, |_| m::FAILED);
    let list = scroll_area(
        NodeKey::named("calendar-events"),
        room,
        ScrollAreaOptions {
            shrink: true,
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        [days],
    );
    col()
        .h_full()
        .child(list)
        .child(box_().flex_1())
        .child_opt(failed.map(|failed| failure(failed, theme)))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn at(day: i8, hour: i8) -> jiff::Timestamp {
        date(2026, 3, day)
            .at(hour, 0, 0, 0)
            .to_zoned(TimeZone::UTC)
            .expect("a time")
            .timestamp()
    }

    #[test]
    fn a_day_lists_what_touches_it_all_day_first() {
        let event = |title: &str, start, end| CalendarEvent {
            title: title.to_owned(),
            place: String::new(),
            when: EventTime::At { start, end },
        };
        let calendars = [Calendar {
            name: "Work".to_owned(),
            state: CalendarState::Read,
            events: vec![
                event("Call", at(11, 9), at(11, 10)),
                event("Offsite", at(10, 12), at(12, 12)),
                // Ends at midnight, so it is not on the 11th.
                event("Late", at(10, 22), at(11, 0)),
            ],
        }];
        let listed: Vec<(String, String)> =
            on(&calendars, date(2026, 3, 11), &TimeZone::UTC, false)
                .into_iter()
                .map(|e| (e.when, e.title))
                .collect();
        assert_eq!(
            listed,
            [
                ("All day".to_owned(), "Offsite".to_owned()),
                ("09:00".to_owned(), "Call".to_owned()),
            ]
        );
        let days = marked(
            &calendars,
            &TimeZone::UTC,
            date(2026, 3, 1),
            date(2026, 3, 31),
        );
        assert_eq!(days.len(), 3);
    }
}
