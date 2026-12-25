//! Days that somebody can search for in the words of the history page.

use std::{ops::Range, str::FromStr as _};

use chrono::{Datelike as _, Days, Months, NaiveDate, Weekday};

/// Periods that [`days`] knows, from the shortest to the longest, for a menu.
pub const PERIODS: [&str; 6] = [
    "Today",
    "Yesterday",
    "This week",
    "Last week",
    "This month",
    "Last month",
];

/// The 29th of February comes back after eight years at most.
const YEARS_TO_LOOK_BACK: i32 = 8;

/// The days that `words` name, from the first one to the one after the last.
///
/// It reads what the history writes over its days, for example "Yesterday" or "Monday, Dec 14".
/// A name of a day or a month alone means the last one, and so does a date without a year.
/// Short names need a day beside them, because "mar" can also be the start of a filename.
/// A week starts on Monday.
#[must_use]
pub fn days(words: &str, today: NaiveDate) -> Option<Range<NaiveDate>> {
    let words = words.to_lowercase().replace(',', " ");
    let words = words.split_whitespace().collect::<Vec<_>>();
    let this_week = today - Days::new(u64::from(today.weekday().num_days_from_monday()));
    let this_month = today.with_day(1)?;

    match words.as_slice() {
        ["today"] => day(today),
        ["yesterday"] => day(today.pred_opt()?),
        ["this", "week"] => week(this_week),
        ["last", "week"] => week(this_week - Days::new(7)),
        ["this", "month"] => month(this_month),
        ["last", "month"] => month(this_month - Months::new(1)),
        [word] => one_word(word, today),
        // The day of the week says nothing new beside a date.
        [weekday, rest @ ..] if Weekday::from_str(weekday).is_ok() => date(rest, today),
        words => date(words, today),
    }
}

fn one_word(word: &str, today: NaiveDate) -> Option<Range<NaiveDate>> {
    if let Ok(day) = NaiveDate::parse_from_str(word, "%Y-%m-%d") {
        return self::day(day);
    }

    if word.len() <= 3 {
        return None;
    }

    if let Ok(weekday) = Weekday::from_str(word) {
        let back = today.weekday().days_since(weekday);

        return day(today - Days::new(u64::from(back)));
    }

    month(latest(today, |year| {
        NaiveDate::from_ymd_opt(year, month_number(word)?, 1)
    })?)
}

/// A month with a day, a year, or both.
///
/// For example "Dec 14", "14 December", "Dec 2025", or "Dec 14, 2025".
fn date(words: &[&str], today: NaiveDate) -> Option<Range<NaiveDate>> {
    let (month_name, numbers) = match words {
        [month, rest @ ..] if month_number(month).is_some() => (month, rest.to_vec()),
        [day, month, rest @ ..] => (month, [&[*day], rest].concat()),
        _ => return None,
    };
    let month_of_year = month_number(month_name)?;
    let number = |word: &str| word.parse::<u32>().ok();
    let year = |word: &str| {
        (word.len() == 4)
            .then(|| word.parse::<i32>().ok())
            .flatten()
    };

    match numbers.as_slice() {
        [word] => {
            if let Some(year) = year(word) {
                return month(NaiveDate::from_ymd_opt(year, month_of_year, 1)?);
            }

            let day_of_month = number(word)?;

            day(latest(today, |year| {
                NaiveDate::from_ymd_opt(year, month_of_year, day_of_month)
            })?)
        }

        [day_of_month, word] => day(NaiveDate::from_ymd_opt(
            year(word)?,
            month_of_year,
            number(day_of_month)?,
        )?),

        _ => None,
    }
}

fn month_number(word: &str) -> Option<u32> {
    chrono::Month::from_str(word)
        .ok()
        .map(|month| month.number_from_month())
}

/// The last day that `find` knows and that has begun. The history has nothing from the future.
fn latest(today: NaiveDate, find: impl Fn(i32) -> Option<NaiveDate>) -> Option<NaiveDate> {
    (0..=YEARS_TO_LOOK_BACK)
        .filter_map(|back| find(today.year() - back))
        .find(|day| *day <= today)
}

fn day(first: NaiveDate) -> Option<Range<NaiveDate>> {
    Some(first..first.succ_opt()?)
}

fn week(first: NaiveDate) -> Option<Range<NaiveDate>> {
    Some(first..first.checked_add_days(Days::new(7))?)
}

fn month(first: NaiveDate) -> Option<Range<NaiveDate>> {
    Some(first..first.checked_add_months(Months::new(1))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Tuesday.
    const TODAY: &str = "2026-12-22";

    fn read(day: &str) -> NaiveDate {
        day.parse().unwrap()
    }

    fn found(words: &str, today: &str) -> Option<(String, String)> {
        days(words, read(today)).map(|days| (days.start.to_string(), days.end.to_string()))
    }

    #[test]
    fn every_period_and_heading_is_understood() {
        for (words, first, end) in [
            ("Today", "2026-12-22", "2026-12-23"),
            ("yesterday", "2026-12-21", "2026-12-22"),
            ("This week", "2026-12-21", "2026-12-28"),
            ("last  WEEK", "2026-12-14", "2026-12-21"),
            ("This month", "2026-12-01", "2027-01-01"),
            ("Last month", "2026-11-01", "2026-12-01"),
            ("Monday, Dec 14", "2026-12-14", "2026-12-15"),
            ("December 31, 2025", "2025-12-31", "2026-01-01"),
        ] {
            let expected = (first.to_owned(), end.to_owned());

            assert_eq!(found(words, TODAY), Some(expected), "{words}");
        }

        for period in PERIODS {
            assert!(days(period, read(TODAY)).is_some(), "{period}");
        }
    }

    #[test]
    fn a_date_without_a_year_is_the_last_one() {
        for (words, first) in [
            ("dec 22", "2026-12-22"),
            ("Dec 23", "2025-12-23"),
            ("14 december", "2026-12-14"),
            ("Dec 14 2024", "2024-12-14"),
            ("feb 29", "2024-02-29"),
            ("tuesday", "2026-12-22"),
            ("Wednesday", "2026-12-16"),
            ("December", "2026-12-01"),
            ("May 2025", "2025-05-01"),
            ("2026-10-05", "2026-10-05"),
        ] {
            let (found, _) = found(words, TODAY).unwrap_or_default();

            assert_eq!(found, first, "{words}");
        }
    }

    #[test]
    fn words_of_filenames_are_no_days() {
        for words in [
            "",
            "mar",
            "sun",
            "may",
            "2025",
            "invoice",
            "Dec 32",
            "dec 1 2 3",
            "chart 14",
            "monday morning",
            "14",
            "last",
            "Dec 14 25",
        ] {
            assert_eq!(found(words, TODAY), None, "{words}");
        }
    }
}
