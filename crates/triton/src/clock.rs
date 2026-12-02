//! The wall clock, as the Bar, lock and login screens show it.

use std::time::{Duration, Instant};

use jiff::tz::{Offset, TimeZone};
use jiff::{Timestamp, Zoned};

/// The system's clock, or for tests one that starts at a given moment and
/// advances with the [`Instant`] passed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// `None` reads the system clock and timezone each time, which keeps up with
    /// suspend (an `Instant` does not count time asleep) and clock changes.
    fixed: Option<(Timestamp, Instant, Offset)>,
    /// `9:41 AM` rather than `09:41`.
    pub twelve_hour: bool,
}

impl Clock {
    pub fn system() -> Self {
        Self {
            fixed: None,
            twelve_hour: false,
        }
    }

    /// `unix_secs` plus `subsec_nanos` at `now`, shown `utc_offset_secs` from UTC.
    pub fn fixed(unix_secs: i64, subsec_nanos: i32, utc_offset_secs: i32, now: Instant) -> Self {
        let start = Timestamp::new(unix_secs, subsec_nanos).unwrap_or(Timestamp::UNIX_EPOCH);
        let offset = Offset::from_seconds(utc_offset_secs).unwrap_or(Offset::UTC);
        Self {
            fixed: Some((start, now, offset)),
            twelve_hour: false,
        }
    }

    fn read(&self, now: Instant) -> Zoned {
        match self.fixed {
            None => Zoned::now(),
            Some((start, started, offset)) => start
                .saturating_add(now.saturating_duration_since(started))
                .unwrap_or(start)
                .to_zoned(TimeZone::fixed(offset)),
        }
    }

    pub fn delay_until_next_minute(&self, now: Instant) -> Duration {
        let time = self.read(now);
        let into_minute = Duration::new(
            u64::from(time.second().unsigned_abs()),
            time.subsec_nanosecond().unsigned_abs(),
        );
        Duration::from_secs(60).saturating_sub(into_minute)
    }

    pub fn timestamp(&self, now: Instant) -> Timestamp {
        self.read(now).timestamp()
    }

    /// The local date.
    pub fn today(&self, now: Instant) -> jiff::civil::Date {
        self.read(now).date()
    }

    /// Hour of the local day, 0 to 23.
    pub fn local_hour(&self, now: Instant) -> u8 {
        self.read(now).hour().unsigned_abs()
    }

    /// `09:41`, or `9:41 AM`.
    pub fn format_time(&self, now: Instant) -> String {
        let form = if self.twelve_hour {
            "%-I:%M %p"
        } else {
            "%H:%M"
        };
        self.read(now).strftime(form).to_string()
    }

    /// The hour and the minute, two digits each, for a face that stacks them.
    pub fn digits(&self, now: Instant) -> [u8; 4] {
        let time = self.read(now).time();
        let hour = time.hour().unsigned_abs();
        let hour = if self.twelve_hour {
            (hour + 11) % 12 + 1
        } else {
            hour
        };
        let minute = time.minute().unsigned_abs();
        [hour / 10, hour % 10, minute / 10, minute % 10]
    }

    /// The next time the local clock reads `hour`:00, as Unix seconds.
    pub fn next_at_hour(&self, hour: i8, now: Instant) -> i64 {
        let here = self.read(now);
        let at = here
            .with()
            .hour(hour)
            .minute(0)
            .second(0)
            .subsec_nanosecond(0)
            .build()
            .unwrap_or_else(|_| here.clone());
        let at = if at <= here {
            at.checked_add(jiff::Span::new().days(1)).unwrap_or(at)
        } else {
            at
        };
        at.timestamp().as_second()
    }

    /// `Thu 1 Jan`.
    pub fn format_date(&self, now: Instant) -> String {
        self.read(now).strftime("%a %-d %b").to_string()
    }

    /// `Thu, 1 Jan`.
    pub fn format_short_date(&self, now: Instant) -> String {
        self.read(now).strftime("%a, %-d %b").to_string()
    }

    /// `Thursday, 1 January`.
    pub fn format_long_date(&self, now: Instant) -> String {
        self.read(now).strftime("%A, %-d %B").to_string()
    }
}
