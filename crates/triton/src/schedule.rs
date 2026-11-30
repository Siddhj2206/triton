//! When it is day: set times, or the sun where the time zone is. Used by the
//! light and dark switch and by night light.
//!
//! The sun is worked out for the time zone's principal city, which needs no
//! location service and is out by minutes, not hours.

use jiff::Zoned;
use jiff::tz::TimeZone;

/// Where the time zones' cities are listed.
const ZONES: [&str; 2] = [
    "/usr/share/zoneinfo/zone1970.tab",
    "/usr/share/zoneinfo/zone.tab",
];
/// Day, when the sun cannot be worked out.
const FALLBACK: (u16, u16) = (7 * 60, 19 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Schedule {
    /// Changed by hand only.
    #[default]
    Off,
    /// Sunrise to sunset.
    Sun,
    /// Day runs from `from` to `to`, in minutes after midnight.
    Times { from: u16, to: u16 },
}

impl Schedule {
    /// Whether it is day at `now`; `None` without a schedule.
    pub fn is_day(self, now: &Zoned) -> Option<bool> {
        let (from, to) = match self {
            Self::Off => return None,
            Self::Times { from, to } => (from, to),
            Self::Sun => sun_here(now).unwrap_or(FALLBACK),
        };
        let at = now.hour().unsigned_abs() as u16 * 60 + now.minute().unsigned_abs() as u16;
        Some(if from <= to {
            (from..to).contains(&at)
        } else {
            at >= from || at < to
        })
    }
}

/// Latitude and longitude in degrees, from `+2232+08822`.
fn coordinates(text: &str) -> Option<(f64, f64)> {
    let split = text.get(1..)?.find(['+', '-'])? + 1;
    let angle = |part: &str, degree_digits: usize| {
        let sign = if part.starts_with('-') { -1.0 } else { 1.0 };
        let digits = part.get(1..)?;
        let part_of = |from: usize, len: usize| {
            digits
                .get(from..from + len)
                .and_then(|d| d.parse::<f64>().ok())
        };
        let degrees = part_of(0, degree_digits)?;
        let minutes = part_of(degree_digits, 2)?;
        let seconds = part_of(degree_digits + 2, 2).unwrap_or(0.0);
        Some(sign * (degrees + minutes / 60.0 + seconds / 3600.0))
    };
    Some((angle(&text[..split], 2)?, angle(&text[split..], 3)?))
}

fn zone_position(table: &str, zone: &str) -> Option<(f64, f64)> {
    table
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| {
            let mut columns = line.split('\t');
            let (_, place, name) = (columns.next()?, columns.next()?, columns.next()?);
            (name == zone).then(|| coordinates(place)).flatten()
        })
}

/// Sunrise and sunset in minutes after local midnight, by NOAA's formulae.
/// `None` where the sun does not rise or set that day.
fn sun(latitude: f64, longitude: f64, day_of_year: i16, offset_minutes: i32) -> Option<(u16, u16)> {
    let g = std::f64::consts::TAU / 365.0 * f64::from(day_of_year - 1);
    let equation = 229.18
        * (0.000_075 + 0.001_868 * g.cos()
            - 0.032_077 * g.sin()
            - 0.014_615 * (2.0 * g).cos()
            - 0.040_849 * (2.0 * g).sin());
    let declination = 0.006_918 - 0.399_912 * g.cos() + 0.070_257 * g.sin()
        - 0.006_758 * (2.0 * g).cos()
        + 0.000_907 * (2.0 * g).sin()
        - 0.002_697 * (3.0 * g).cos()
        + 0.001_48 * (3.0 * g).sin();
    let latitude = latitude.to_radians();
    let hour = (90.833_f64.to_radians().cos() / (latitude.cos() * declination.cos())
        - latitude.tan() * declination.tan())
    .acos()
    .to_degrees();
    if hour.is_nan() {
        return None;
    }
    let local = |angle: f64| {
        let utc = 720.0 - 4.0 * (longitude + angle) - equation;
        (utc + f64::from(offset_minutes)).round().rem_euclid(1440.0) as u16
    };
    Some((local(hour), local(-hour)))
}

/// The time zones there are, by name.
pub fn zones() -> Vec<String> {
    let mut names: Vec<String> = zone_table()
        .lines()
        .filter_map(|line| line.split('\t').nth(2).filter(|_| !line.starts_with('#')))
        .map(str::to_owned)
        .collect();
    names.push("UTC".to_owned());
    names.sort();
    names
}

fn zone_table() -> String {
    ZONES
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
}

/// The zone whose city is nearest.
pub fn nearest_zone(latitude: f64, longitude: f64) -> Option<String> {
    nearest(&zone_table(), latitude, longitude)
}

fn nearest(table: &str, latitude: f64, longitude: f64) -> Option<String> {
    let away = |(lat, lon): (f64, f64)| {
        let (a, b) = (latitude.to_radians(), lat.to_radians());
        let turn = (longitude - lon).to_radians().cos();
        (a.sin() * b.sin() + a.cos() * b.cos() * turn)
            .clamp(-1.0, 1.0)
            .acos()
    };
    table
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let (_, place, name) = (columns.next()?, columns.next()?, columns.next()?);
            Some((away(coordinates(place)?), name))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, name)| name.to_owned())
}

fn sun_here(now: &Zoned) -> Option<(u16, u16)> {
    let zone = TimeZone::system();
    let name = zone.iana_name()?;
    let (latitude, longitude) = ZONES.iter().find_map(|path| {
        let table = std::fs::read_to_string(path).ok()?;
        zone_position(&table, name)
    })?;
    sun(
        latitude,
        longitude,
        now.day_of_year(),
        now.offset().seconds() / 60,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_rises_and_sets_where_the_zone_says() {
        let table = "#c\nGB\t+513030-0000731\tEurope/London\n";
        let (latitude, longitude) = zone_position(table, "Europe/London").expect("listed");
        // London at the June solstice: 04:43 to 21:21 summer time.
        let (rise, set) = sun(latitude, longitude, 172, 60).expect("both");
        assert!(rise.abs_diff(4 * 60 + 43) <= 3, "{rise}");
        assert!(set.abs_diff(21 * 60 + 21) <= 3, "{set}");
    }

    #[test]
    fn the_nearest_city_names_the_zone() {
        let table = "GB\t+513030-0000731\tEurope/London\nIN\t+2232+08822\tAsia/Kolkata\n";
        assert_eq!(nearest(table, 19.0, 72.8).as_deref(), Some("Asia/Kolkata"));
        assert_eq!(nearest(table, 48.8, 2.3).as_deref(), Some("Europe/London"));
    }

    #[test]
    fn set_times_may_cross_midnight() {
        let at = |hour: i8| {
            jiff::civil::date(2026, 1, 1)
                .at(hour, 0, 0, 0)
                .to_zoned(TimeZone::UTC)
                .expect("time")
        };
        let night_owl = Schedule::Times {
            from: 20 * 60,
            to: 4 * 60,
        };
        assert_eq!(night_owl.is_day(&at(23)), Some(true));
        assert_eq!(night_owl.is_day(&at(12)), Some(false));
        assert_eq!(Schedule::Off.is_day(&at(12)), None);
    }
}
