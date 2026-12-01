//! The month grid's arithmetic: six weeks around a month, from the day the
//! locale starts its week on.

use jiff::ToSpan;
use jiff::civil::Date;

/// Weeks in the grid, always, so that the panel never changes height.
pub(crate) const WEEKS: usize = 6;

/// The grid's days for the month `of` is in, `week_start` being the first
/// column's day, 0 for Sunday.
pub(crate) fn grid(of: Date, week_start: u8) -> Vec<Date> {
    let first = of.first_of_month();
    let column = first.weekday().to_sunday_zero_offset().unsigned_abs();
    let back = (column + 7 - week_start % 7) % 7;
    let start = first.saturating_sub(i64::from(back).days());
    (0..WEEKS * 7)
        .map(|day| start.saturating_add((day as i64).days()))
        .collect()
}

/// One letter over each column.
pub(crate) fn letters(week_start: u8) -> impl Iterator<Item = &'static str> {
    const LETTERS: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];
    (0..7).map(move |column| LETTERS[(column + usize::from(week_start)) % 7])
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn six_weeks_start_on_the_asked_day() {
        let monday = grid(date(2026, 11, 21), 1);
        assert_eq!(monday.len(), 42);
        assert_eq!(monday[0], date(2026, 10, 26));
        assert_eq!(monday[41], date(2026, 12, 6));
        // November 2026 starts on a Sunday, which needs nothing before it.
        assert_eq!(grid(date(2026, 11, 21), 0)[0], date(2026, 11, 1));
        assert_eq!(letters(1).next(), Some("M"));
    }
}
