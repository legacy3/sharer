//! How long the hosts keep a file.
//!
//! Uploads, records, and the interface take it from here, so they cannot disagree.

use serde::{Deserialize, Serialize};

use super::{UploadTarget, UploaderKind};

const HOUR: u32 = 60 * 60;
const DAY: u32 = 24 * HOUR;
const YEAR: u32 = 365 * DAY;

/// The end of the description of a time that the host has fixed.
///
/// Only Uguu did that, so no new record gets it.
const FIXED: &str = " (host policy)";
/// The end of the description of a time that the upload has asked for.
const REQUESTED: &str = " (requested)";
/// The end of the description of a time that begins again with every view.
const UNVIEWED: &str = " without access";

/// Retention periods supported by the Litterbox upload API.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum LitterboxRetention {
    #[serde(rename = "1h")]
    OneHour,
    #[serde(rename = "12h")]
    TwelveHours,
    #[serde(rename = "24h")]
    TwentyFourHours,
    #[default]
    #[serde(rename = "72h")]
    SeventyTwoHours,
}

impl LitterboxRetention {
    /// Return the multipart value accepted by Litterbox.
    #[must_use]
    pub const fn api_value(self) -> &'static str {
        match self {
            Self::OneHour => "1h",
            Self::TwelveHours => "12h",
            Self::TwentyFourHours => "24h",
            Self::SeventyTwoHours => "72h",
        }
    }

    /// Return the same length of time in seconds.
    #[must_use]
    pub const fn seconds(self) -> u32 {
        match self {
            Self::OneHour => HOUR,
            Self::TwelveHours => 12 * HOUR,
            Self::TwentyFourHours => 24 * HOUR,
            Self::SeventyTwoHours => 72 * HOUR,
        }
    }
}

/// How long a host keeps a file, in seconds.
///
/// The numbers are those that the hosts publish, see `docs/upload-providers.md`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retention {
    /// The link stops working this long after the upload.
    After(u32),
    /// The file is deleted when nobody has looked at it for this long.
    Unviewed(u32),
    /// The host does not say, or its owner decides.
    Unknown,
}

impl Retention {
    /// What is known before the upload.
    ///
    /// Only hosts with a choice look at the lifetime, and zero asks for nothing.
    #[must_use]
    pub const fn of(
        kind: UploaderKind,
        lifetime_seconds: u32,
        litterbox: LitterboxRetention,
    ) -> Self {
        match kind {
            UploaderKind::Litterbox => Self::After(litterbox.seconds()),
            UploaderKind::Catbox => Self::Unviewed(2 * YEAR),
            // The plan of a paid account is not known, and it only keeps files for longer.
            UploaderKind::Pixeldrain => Self::Unviewed(60 * DAY),
            _ if kind.supports_lifetime() && lifetime_seconds > 0 => Self::After(lifetime_seconds),
            _ => Self::Unknown,
        }
    }

    /// Understand the description in a record.
    ///
    /// The descriptions of other hosts and unreadable ones promise nothing.
    #[must_use]
    pub fn recorded(description: &str) -> Self {
        let fixed = description
            .strip_suffix(FIXED)
            .or_else(|| description.strip_suffix(REQUESTED));

        fixed
            .and_then(seconds)
            .map(Self::After)
            .or_else(|| {
                description
                    .strip_suffix(UNVIEWED)
                    .and_then(seconds)
                    .map(Self::Unviewed)
            })
            .unwrap_or(Self::Unknown)
    }
}

/// Describe the end of an upload whose host has not answered with one.
///
/// [`Retention::recorded`] reads it again, so older records depend on these words.
pub(super) fn description(target: &UploadTarget) -> String {
    // Only the own server knows whether it follows a wish, and it has not said so.
    match Retention::of(target.kind, 0, target.litterbox_retention) {
        Retention::After(seconds) => format!("{}{REQUESTED}", counted(seconds, HOUR, "hour")),

        Retention::Unviewed(seconds) if seconds.is_multiple_of(YEAR) => {
            format!("{}{UNVIEWED}", counted(seconds, YEAR, "year"))
        }

        Retention::Unviewed(seconds) => format!("{}{UNVIEWED}", counted(seconds, DAY, "day")),

        Retention::Unknown => format!("managed by {}", target.kind.name()),
    }
}

fn counted(seconds: u32, length: u32, unit: &str) -> String {
    let count = seconds / length;
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} {unit}{plural}")
}

/// The opposite of [`counted`].
fn seconds(words: &str) -> Option<u32> {
    let (count, unit) = words.split_once(' ')?;
    let length = match unit {
        "hour" | "hours" => HOUR,
        "day" | "days" => DAY,
        "year" | "years" => YEAR,
        _ => return None,
    };

    count.parse::<u32>().ok()?.checked_mul(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(kind: UploaderKind, litterbox_retention: LitterboxRetention) -> UploadTarget {
        UploadTarget {
            kind,
            litterbox_retention,
            ..UploadTarget::default()
        }
    }

    #[test]
    fn records_say_what_the_host_has_promised() {
        for (kind, litterbox, words) in [
            (
                UploaderKind::Litterbox,
                LitterboxRetention::OneHour,
                "1 hour (requested)",
            ),
            (
                UploaderKind::Litterbox,
                LitterboxRetention::SeventyTwoHours,
                "72 hours (requested)",
            ),
            (
                UploaderKind::Catbox,
                LitterboxRetention::OneHour,
                "2 years without access",
            ),
            (
                UploaderKind::Pixeldrain,
                LitterboxRetention::OneHour,
                "60 days without access",
            ),
            (
                UploaderKind::Custom,
                LitterboxRetention::OneHour,
                "managed by Custom",
            ),
            (
                UploaderKind::ImgFish,
                LitterboxRetention::OneHour,
                "managed by img.fish",
            ),
        ] {
            assert_eq!(description(&target(kind, litterbox)), words);
        }
    }

    /// Otherwise the history would not know the end of a link.
    #[test]
    fn every_record_is_understood_again() {
        for kind in UploaderKind::AVAILABLE {
            for litterbox in [
                LitterboxRetention::OneHour,
                LitterboxRetention::TwelveHours,
                LitterboxRetention::TwentyFourHours,
                LitterboxRetention::SeventyTwoHours,
            ] {
                assert_eq!(
                    Retention::recorded(&description(&target(kind, litterbox))),
                    Retention::of(kind, 0, litterbox),
                    "{kind:?}"
                );
            }
        }
    }

    /// The links of Uguu have ended by now, and the history goes on to say so.
    #[test]
    fn records_of_uguu_still_have_their_end() {
        assert_eq!(
            Retention::recorded("3 hours (host policy)"),
            Retention::After(3 * HOUR)
        );
    }

    #[test]
    fn other_words_promise_nothing() {
        for words in [
            "",
            "managed by Custom",
            "3 hours",
            "x hours (requested)",
            "9223372036854775807 hours (requested)",
            "4294967295 hours (host policy)",
            "3 moons without access",
        ] {
            assert_eq!(Retention::recorded(words), Retention::Unknown, "{words}");
        }
    }

    #[test]
    fn only_the_own_server_is_asked_for_a_time() {
        let of = |kind, seconds| Retention::of(kind, seconds, LitterboxRetention::OneHour);

        assert_eq!(of(UploaderKind::Custom, 90), Retention::After(90));
        assert_eq!(of(UploaderKind::Custom, 0), Retention::Unknown);
        assert_eq!(of(UploaderKind::Sul, 90), Retention::Unknown);
        assert_eq!(of(UploaderKind::Litterbox, 90), Retention::After(HOUR));
    }
}
