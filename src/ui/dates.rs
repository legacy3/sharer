//! Days and times of day, written the same way on every page.
//!
//! Dates read as in American English, and the clock has 24 hours.
//! The current year is left out, because nobody needs to be told.

use chrono::{DateTime, Datelike as _, Local, NaiveDate, NaiveDateTime};

/// Where a day lies, seen from today.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Day {
    Yesterday,
    Today,
    Tomorrow,
    Other,
}

impl Day {
    pub(crate) fn of(day: NaiveDate, today: NaiveDate) -> Self {
        match day.signed_duration_since(today).num_days() {
            -1 => Self::Yesterday,
            0 => Self::Today,
            1 => Self::Tomorrow,
            _ => Self::Other,
        }
    }
}

pub(crate) fn now() -> NaiveDateTime {
    Local::now().naive_local()
}

pub(crate) fn today() -> NaiveDate {
    now().date()
}

/// The local time of a record. Zero stands for a record without a date.
pub(crate) fn local(timestamp: i64) -> Option<NaiveDateTime> {
    (timestamp > 0)
        .then(|| DateTime::from_timestamp(timestamp, 0))
        .flatten()
        .map(|moment| moment.with_timezone(&Local).naive_local())
}

/// The time of a clock, for example "14:05".
pub(crate) fn time(moment: NaiveDateTime) -> String {
    moment.format("%H:%M").to_string()
}

/// "Oct 21", or "Oct 21, 2024" in another year.
pub(crate) fn date(day: NaiveDate, today: NaiveDate) -> String {
    let format = if day.year() == today.year() {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    };

    day.format(format).to_string()
}

/// "Oct 21", or only the year of an older day, for narrow places.
pub(crate) fn short_date(day: NaiveDate, today: NaiveDate) -> String {
    if day.year() == today.year() {
        date(day, today)
    } else {
        day.year().to_string()
    }
}

/// The heading of a day.
///
/// It is "Today", "Yesterday", "Wednesday, Oct 21", or "October 21, 2024".
pub(crate) fn heading(day: NaiveDate, today: NaiveDate) -> String {
    match Day::of(day, today) {
        Day::Today => "Today".to_owned(),

        Day::Yesterday => "Yesterday".to_owned(),

        Day::Tomorrow | Day::Other if day.year() == today.year() => {
            day.format("%A, %b %-d").to_string()
        }

        Day::Tomorrow | Day::Other => day.format("%B %-d, %Y").to_string(),
    }
}

/// A past moment on one line: "Today, 14:05", "Yesterday, 14:05", or "Oct 21, 14:05".
pub(crate) fn day_and_time(moment: NaiveDateTime, today: NaiveDate) -> String {
    let day = match Day::of(moment.date(), today) {
        Day::Today => "Today".to_owned(),
        Day::Yesterday => "Yesterday".to_owned(),
        Day::Tomorrow | Day::Other => date(moment.date(), today),
    };

    format!("{day}, {}", time(moment))
}

/// Everything that is known about a moment: "Wednesday, October 21, 2026, 14:05".
pub(crate) fn in_full(moment: NaiveDateTime) -> String {
    moment.format("%A, %B %-d, %Y, %H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: NaiveDate = day(2026, 10, 21);

    const fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn days_are_named_the_shorter_the_nearer_they_are() {
        for (day, words) in [
            (TODAY, "Today"),
            (day(2026, 10, 20), "Yesterday"),
            (day(2026, 10, 19), "Monday, Oct 19"),
            (day(2025, 12, 31), "December 31, 2025"),
        ] {
            assert_eq!(heading(day, TODAY), words);
        }

        assert_eq!(short_date(day(2026, 1, 3), TODAY), "Jan 3");
        assert_eq!(short_date(day(2025, 1, 3), TODAY), "2025");
    }

    #[test]
    fn a_moment_is_told_with_its_time() {
        for (day, words) in [
            (TODAY, "Today, 14:05"),
            (day(2026, 10, 20), "Yesterday, 14:05"),
            (day(2026, 1, 3), "Jan 3, 14:05"),
            (day(2024, 1, 3), "Jan 3, 2024, 14:05"),
        ] {
            assert_eq!(
                day_and_time(day.and_hms_opt(14, 5, 0).unwrap(), TODAY),
                words
            );
        }

        assert_eq!(
            in_full(TODAY.and_hms_opt(14, 5, 0).unwrap()),
            "Wednesday, October 21, 2026, 14:05"
        );
    }

    #[test]
    fn a_missing_or_impossible_date_is_none() {
        assert_eq!(local(0), None);
        assert_eq!(local(-1), None);
        assert_eq!(local(i64::MAX), None);
        assert!(local(1).is_some());
    }
}
