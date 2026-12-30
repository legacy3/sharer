//! How long links work: what a host promises, and what is left of a link.
//!
//! Without a promise nothing is claimed.
//! Every page takes its words from here, so a link is described the same way everywhere.

use chrono::{NaiveDateTime, Utc};
use gpui_kit::SharedString;
use sharer::{
    config::AppConfig,
    upload::{LitterboxRetention, Retention, UploaderKind},
};

use super::{
    dates::{self, Day, date, time},
    words::together,
};
use crate::app::{history::HistoryRow, state::Receipt};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const NO_END: &str = "No known expiration";

/// What a host says about the end of a link before anything is uploaded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Promise {
    /// The link stops working after this time, for example "3 hours".
    After(String),
    /// The file is deleted when nobody has looked at it for this long.
    Unviewed(String),
    Nothing,
}

impl Promise {
    /// The promise of the uploader that a configuration selects.
    pub(crate) fn of(config: &AppConfig) -> Self {
        Self::of_uploader(
            config.uploader_kind,
            config.lifetime_seconds,
            config.litterbox_retention,
        )
    }

    /// The same for an uploader that is not configured yet, for example in the setup.
    pub(crate) fn of_uploader(
        kind: UploaderKind,
        lifetime_seconds: u32,
        litterbox: LitterboxRetention,
    ) -> Self {
        Self::in_words(Retention::of(kind, lifetime_seconds, litterbox))
    }

    fn in_words(retention: Retention) -> Self {
        match retention {
            Retention::After(seconds) => Self::After(time_in_words(seconds)),
            Retention::Unviewed(seconds) => Self::Unviewed(time_in_words(seconds)),
            Retention::Unknown => Self::Nothing,
        }
    }

    /// The consequence on one short line: "Public on Litterbox, 3 days".
    pub(crate) fn consequence(&self, host: &str) -> SharedString {
        format!("Public on {}", self.host_and_time(host)).into()
    }

    /// The same as part of a sentence: "Litterbox, 3 days".
    pub(crate) fn host_and_time(&self, host: &str) -> String {
        match self {
            Self::After(time) => format!("{host}, {time}"),
            Self::Unviewed(_) | Self::Nothing => host.to_owned(),
        }
    }

    /// The consequence as a sentence where the host is named already.
    pub(crate) fn sentence(&self) -> SharedString {
        let sentence = match self {
            Self::After(time) => format!("Creates a public link that works for {time}."),

            Self::Unviewed(time) => {
                format!("Creates a public link that expires after {time} without a view.")
            }

            Self::Nothing => format!("Creates a public link. {NO_END}."),
        };

        together(&sentence).into()
    }

    /// What the button beside it does, for whom, and for how long.
    ///
    /// There is no link yet, so the words are about one that would be made.
    /// They need two lines in the narrowest readout at most. The button names the host.
    pub(crate) fn audience(&self) -> SharedString {
        let sentence = match self {
            Self::After(time) => format!("Creates a link that anyone can open for {time}."),
            // Both facts in the words above would need three lines.
            Self::Unviewed(_) => return self.sentence(),
            Self::Nothing => format!("Creates a link that anyone can open. {NO_END}."),
        };

        together(&sentence).into()
    }

    /// What another upload changes for a link that has ended. It fits on one line of any readout.
    pub(crate) fn renewal(&self) -> SharedString {
        match self {
            Self::After(time) => together(&format!("A new one lasts {time}.")).into(),
            Self::Unviewed(_) | Self::Nothing => "You can upload it again.".into(),
        }
    }

    /// What is known about the end of a link that exists and works.
    fn outlook(&self) -> SharedString {
        match self {
            Self::After(_) | Self::Nothing => NO_END.into(),
            Self::Unviewed(time) => format!("Expires after {time} without a view").into(),
        }
    }
}

/// A length of time in words, never a large number of a small unit.
///
/// What a unit measures exactly is written in full: "1 hour", "3 days".
/// Anything else gets the two largest units, and what is left of it is dropped: "1 h 23 min".
pub(crate) fn time_in_words(seconds: u32) -> String {
    /// Lengths without a smaller unit beside them, from the largest.
    const WHOLE: [(u32, &str); 2] = [(365 * 24 * 3_600, "year"), (7 * 24 * 3_600, "week")];
    /// Seconds, the name, and the name beside another unit.
    const UNITS: [(u32, &str, &str); 4] = [
        (24 * 3_600, "day", "d"),
        (3_600, "hour", "h"),
        (60, "minute", "min"),
        (1, "second", "s"),
    ];

    let in_full = |count: u32, name: &str| {
        let plural = if count == 1 { "" } else { "s" };

        format!("{count} {name}{plural}")
    };

    if seconds > 0 {
        let whole = WHOLE
            .iter()
            .find(|(length, _)| seconds.is_multiple_of(*length));

        if let Some((length, name)) = whole {
            return in_full(seconds / length, name);
        }
    }

    let largest = UNITS
        .iter()
        .position(|(length, ..)| seconds >= *length)
        .unwrap_or(UNITS.len() - 1);
    let (length, name, short) = UNITS[largest];
    let (count, left) = (seconds / length, seconds % length);
    let next = UNITS
        .get(largest + 1)
        .map(|(length, _, short)| (left / length, *short))
        .filter(|(count, _)| *count > 0);

    match next {
        // "6 d" is no usual way to write a number of days.
        Some((rest, unit)) if short == "d" => format!("{} {rest} {unit}", in_full(count, name)),
        Some((rest, unit)) => format!("{count} {short} {rest} {unit}"),
        None => in_full(count, name),
    }
}

/// What is left of a link. Ask again on every render: it changes without any event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LinkState {
    /// There is no link.
    Private,
    /// The host may have the file, but has sent no link.
    Unanswered,
    /// It works. The host may have named no end.
    Open {
        ends_at: Option<i64>,
        promise: Promise,
    },
    /// It works for less than an hour.
    Soon { minutes: i64 },
    /// The host has promised that it does not work any more.
    Ended { at: i64 },
}

impl LinkState {
    /// The link of the latest result right now.
    pub(crate) fn of_receipt(receipt: &Receipt) -> Self {
        if receipt.is_unanswered {
            Self::Unanswered
        } else {
            Self::new(&receipt.link, receipt.link_ends_at, &receipt.expires_at)
        }
    }

    /// The link of a record in the history right now.
    pub(crate) fn of_row(row: &HistoryRow) -> Self {
        if row.is_unanswered {
            Self::Unanswered
        } else {
            Self::new(&row.link, row.link_ends_at, &row.expires)
        }
    }

    /// A link that is about to be made and will work for so many seconds.
    pub(crate) fn lasting(seconds: i64) -> Self {
        // The upload takes a moment, so the words do not begin one minute too low.
        const A_MOMENT: i64 = 30;

        let now = Utc::now().timestamp();

        Self::at("link", Some(now + seconds + A_MOMENT), "", now)
    }

    /// `expires` is the description that came with the upload.
    fn new(link: &str, ends_at: Option<i64>, expires: &str) -> Self {
        Self::at(link, ends_at, expires, Utc::now().timestamp())
    }

    fn at(link: &str, ends_at: Option<i64>, expires: &str, now: i64) -> Self {
        if link.is_empty() {
            return Self::Private;
        }

        match ends_at {
            Some(at) if at <= now => Self::Ended { at },

            Some(at) if at - now < HOUR => Self::Soon {
                minutes: (at - now) / MINUTE,
            },

            _ => Self::Open {
                ends_at,
                promise: Promise::in_words(Retention::recorded(expires)),
            },
        }
    }

    /// Whether the link can be copied and opened.
    pub(crate) const fn works(&self) -> bool {
        matches!(self, Self::Open { .. } | Self::Soon { .. })
    }

    /// Whether the words change soon, so that the view has to be drawn again.
    pub(crate) const fn runs_out(&self) -> bool {
        matches!(
            self,
            Self::Soon { .. }
                | Self::Open {
                    ends_at: Some(_),
                    ..
                }
        )
    }

    /// One line about the link: when it ends or ended, or what else is known.
    pub(crate) fn words(&self) -> SharedString {
        self.words_at(dates::now())
    }

    /// The news that a link exists, where no place or button beside it says so.
    pub(crate) fn headline(&self) -> SharedString {
        match self {
            Self::Soon { .. } | Self::Open { ends_at: None, .. } => "Public link".into(),

            Self::Private | Self::Unanswered | Self::Open { .. } | Self::Ended { .. } => {
                self.words()
            }
        }
    }

    /// The same in a few letters for a list row.
    ///
    /// It stands beside a glyph that says where the file is.
    pub(crate) fn short(&self) -> SharedString {
        self.short_at(dates::now())
    }

    /// The moment that ends a link after more than an hour, for example "until 15:06".
    pub(crate) fn end(&self) -> Option<SharedString> {
        self.end_at(dates::now())
    }

    fn end_at(&self, now: NaiveDateTime) -> Option<SharedString> {
        match self {
            Self::Open {
                ends_at: Some(at), ..
            } => Some(format!("until {}", ahead(*at, now)).into()),
            _ => None,
        }
    }

    fn words_at(&self, now: NaiveDateTime) -> SharedString {
        if let Some(end) = self.end_at(now) {
            return format!("Public {end}").into();
        }

        match self {
            Self::Private => "Not public".into(),
            Self::Unanswered => "May be public".into(),
            Self::Open { promise, .. } => promise.outlook(),
            Self::Soon { minutes: 0 } => "Expires in less than a minute".into(),
            Self::Soon { minutes } => format!("Expires in {minutes} min").into(),
            Self::Ended { at } => format!("Link expired {}", past(*at, now)).into(),
        }
    }

    fn short_at(&self, now: NaiveDateTime) -> SharedString {
        match self {
            Self::Private => "Not public".into(),

            Self::Unanswered => "May be public".into(),

            Self::Open {
                ends_at: Some(at), ..
            } => dates::local(*at)
                .map_or_else(
                    || "Public".to_owned(),
                    |end| match Day::of(end.date(), now.date()) {
                        Day::Today => format!("Public until {}", time(end)),

                        // The time of tomorrow is told where there is room for it.
                        Day::Tomorrow => "Public until tomorrow".to_owned(),

                        Day::Yesterday | Day::Other => {
                            format!("Public until {}", date(end.date(), now.date()))
                        }
                    },
                )
                .into(),

            Self::Open { .. } => "Public".into(),

            Self::Soon { minutes: 0 } => "Expires now".into(),

            Self::Soon { minutes } => format!("Expires in {minutes} min").into(),

            Self::Ended { at } => dates::local(*at)
                .map_or_else(
                    || "Expired".to_owned(),
                    |end| match Day::of(end.date(), now.date()) {
                        Day::Today => format!("Expired {}", time(end)),

                        Day::Yesterday => "Expired yesterday".to_owned(),

                        Day::Tomorrow | Day::Other => {
                            format!("Expired {}", date(end.date(), now.date()))
                        }
                    },
                )
                .into(),
        }
    }
}

fn ahead(timestamp: i64, now: NaiveDateTime) -> String {
    let Some(moment) = dates::local(timestamp) else {
        return "an unknown date".to_owned();
    };

    match Day::of(moment.date(), now.date()) {
        Day::Today => time(moment),
        Day::Tomorrow => format!("tomorrow, {}", time(moment)),
        Day::Yesterday | Day::Other => date(moment.date(), now.date()),
    }
}

fn past(timestamp: i64, now: NaiveDateTime) -> String {
    let Some(moment) = dates::local(timestamp) else {
        return "at an unknown date".to_owned();
    };

    match Day::of(moment.date(), now.date()) {
        Day::Today => format!("at {}", time(moment)),
        Day::Yesterday => "yesterday".to_owned(),
        Day::Tomorrow | Day::Other => format!("on {}", date(moment.date(), now.date())),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, NaiveDate, TimeZone as _};

    use super::*;
    use crate::ui::words::lines;

    const LINK: &str = "https://files.example/a";

    /// Noon of one day in summer, and the same moment as a number.
    fn noon() -> (NaiveDateTime, i64) {
        let noon = NaiveDate::from_ymd_opt(2026, 8, 12)
            .and_then(|day| day.and_hms_opt(12, 0, 0))
            .unwrap();

        (noon, Local.from_local_datetime(&noon).unwrap().timestamp())
    }

    fn words(ends_in: i64) -> SharedString {
        let (noon, now) = noon();

        LinkState::at(LINK, Some(now + ends_in), "", now).words_at(noon)
    }

    #[test]
    fn the_end_of_a_link_is_told_as_exactly_as_it_matters() {
        assert_eq!(words(3 * HOUR), "Public until 15:00");
        assert_eq!(words(20 * HOUR), "Public until tomorrow, 08:00");
        assert_eq!(words(20 * 24 * HOUR), "Public until Sep 1");
        assert_eq!(words(200 * 24 * HOUR), "Public until Feb 28, 2027");
        assert_eq!(words(12 * MINUTE + 5), "Expires in 12 min");
        assert_eq!(words(5), "Expires in less than a minute");
        assert_eq!(words(-HOUR), "Link expired at 11:00");
        assert_eq!(words(-24 * HOUR), "Link expired yesterday");
        assert_eq!(words(-5 * 24 * HOUR), "Link expired on Aug 7");

        // Alone these words would not say that there is a link.
        let (_, now) = noon();
        let headline = |ends_in: Option<i64>| {
            LinkState::at(LINK, ends_in.map(|seconds| now + seconds), "", now).headline()
        };

        assert_eq!(headline(None), "Public link");
        assert_eq!(headline(Some(12 * MINUTE)), "Public link");
    }

    #[test]
    fn a_list_says_it_in_a_few_words() {
        let (noon, now) = noon();
        let short = |ends_in: Option<i64>| {
            let end = ends_in.map(|seconds| now + seconds);

            LinkState::at(LINK, end, "", now).short_at(noon)
        };

        assert_eq!(short(None), "Public");
        assert_eq!(short(Some(3 * HOUR)), "Public until 15:00");
        assert_eq!(short(Some(20 * HOUR)), "Public until tomorrow");
        assert_eq!(short(Some(20 * 24 * HOUR)), "Public until Sep 1");
        assert_eq!(short(Some(200 * 24 * HOUR)), "Public until Feb 28, 2027");
        assert_eq!(short(Some(12 * MINUTE)), "Expires in 12 min");
        assert_eq!(short(Some(5)), "Expires now");
        assert_eq!(short(Some(-HOUR)), "Expired 11:00");
        assert_eq!(short(Some(-24 * HOUR)), "Expired yesterday");
        assert_eq!(short(Some(-5 * 24 * HOUR)), "Expired Aug 7");
    }

    #[test]
    fn nothing_is_claimed_without_a_promise() {
        let (noon, now) = noon();
        let state = LinkState::at(LINK, None, "managed by Custom", now);

        assert!(state.works() && !state.runs_out());
        assert_eq!(state.words_at(noon), NO_END);
        assert_eq!(
            LinkState::at(LINK, None, "2 years without access", 0).words_at(noon),
            "Expires after 2 years without a view"
        );
        assert_eq!(LinkState::at("", None, "", 0), LinkState::Private);
    }

    #[test]
    fn a_length_of_time_has_two_units_at_most() {
        for (seconds, words) in [
            (0, "0 seconds"),
            (1, "1 second"),
            (45, "45 seconds"),
            (60, "1 minute"),
            (90, "1 min 30 s"),
            (300, "5 minutes"),
            (3_600, "1 hour"),
            (3_601, "1 hour"),
            (5_000, "1 h 23 min"),
            (43_200, "12 hours"),
            (86_400, "1 day"),
            (90_000, "1 day 1 h"),
            (259_200, "3 days"),
            (604_799, "6 days 23 h"),
            (604_800, "1 week"),
            (5_184_000, "60 days"),
            (63_072_000, "2 years"),
        ] {
            assert_eq!(time_in_words(seconds), words);
        }
    }

    /// A third line is cut off, and nobody would know that something is missing.
    #[test]
    fn what_a_link_would_mean_fits_into_the_narrowest_readout() {
        for kind in UploaderKind::AVAILABLE {
            for seconds in [0, 604_800] {
                let promise = Promise::of_uploader(kind, seconds, LitterboxRetention::TwelveHours);
                let words = promise.audience();

                assert!(lines(&words, 34) <= 2, "{words}");
            }
        }
    }

    #[test]
    fn the_consequence_of_an_upload_names_host_and_time() {
        let promise =
            |kind, seconds| Promise::of_uploader(kind, seconds, LitterboxRetention::TwelveHours);

        assert_eq!(
            promise(UploaderKind::Litterbox, 0).consequence("Litterbox"),
            "Public on Litterbox, 12 hours"
        );
        assert_eq!(
            promise(UploaderKind::Litterbox, 0).sentence(),
            "Creates a public link that works for 12\u{a0}hours."
        );
        assert_eq!(promise(UploaderKind::Custom, 0), Promise::Nothing);

        // Before the upload there is no link, so no sentence may speak as if somebody had it.
        for (promise, audience) in [
            (
                promise(UploaderKind::Litterbox, 0),
                "Creates a link that anyone can open for 12\u{a0}hours.",
            ),
            (
                promise(UploaderKind::Pixeldrain, 0),
                "Creates a public link that expires after 60\u{a0}days without a view.",
            ),
            (
                Promise::Nothing,
                "Creates a link that anyone can open. No known expiration.",
            ),
        ] {
            assert_eq!(promise.audience(), audience);
        }

        assert_eq!(
            promise(UploaderKind::Custom, 86_400),
            Promise::After("1 day".to_owned())
        );
    }
}
