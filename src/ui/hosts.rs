//! The upload hosts in plain words, and what each of them has to be told.
//!
//! Settings and setup describe and configure the same hosts, so both take it from here:
//!
//! - [`facts`] and [`LinkTime`] for the comparison of the hosts.
//! - [`HostDraft::connection`] for what is drafted and what is still missing.
//! - [`HostFields`] for the addresses and keys, and [`choices`] for the times.
//!
//! The limits are those that the hosts publish, see `docs/upload-providers.md`.
//! What a host does not publish is called that and never guessed.

pub(crate) mod choices;
mod connection;
mod fields;
pub(crate) mod guide;

use gpui_kit::SharedString;
use sharer::upload::{LitterboxRetention, Retention, UploaderKind};

use super::{lifetime::Promise, number::float};

pub(crate) use connection::{Connection, HostDraft, HostField, Problem};
pub(crate) use fields::HostFields;

/// Hosts that work without any preparation, in the order in which they are offered.
pub(crate) const WITHOUT_ACCOUNT: [UploaderKind; 3] = [
    UploaderKind::ImgFish,
    UploaderKind::Catbox,
    UploaderKind::Litterbox,
];
/// Hosts that have to be given a key or an address first.
pub(crate) const WITH_CONNECTION: [UploaderKind; 4] = [
    UploaderKind::Imgur,
    UploaderKind::Pixeldrain,
    UploaderKind::Sul,
    UploaderKind::Custom,
];

/// In a table, where a host keeps something to itself.
///
/// It does not say "published", because that is what happens to files.
pub(crate) const NOT_STATED: &str = "Unknown";

const HOUR: u32 = 60 * 60;
const HOURS_IN_DAY: f32 = 24.;
const HOURS_IN_YEAR: f32 = 365. * HOURS_IN_DAY;

/// Whoever runs the server decides.
const UP_TO_YOU: &str = "Up to you";

/// The largest file that a host accepts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SizeLimit {
    /// Written as the host does it.
    Known(&'static str),
    NotStated,
    UpToYou,
}

impl SizeLimit {
    pub(crate) const fn words(self) -> &'static str {
        match self {
            Self::Known(size) => size,
            Self::NotStated => NOT_STATED,
            Self::UpToYou => UP_TO_YOU,
        }
    }
}

/// What somebody wants to know about a host before choosing it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Facts {
    /// The name in a list. Elsewhere the own server is called by its address.
    pub name: &'static str,
    /// What it takes to use the host, short enough for the line below the name.
    pub note: &'static str,
    /// The same once the host was told what it needs.
    pub ready: &'static str,
    pub largest_file: SizeLimit,
    /// What it refuses or does to files, in whole sentences.
    pub remark: Option<&'static str>,
}

impl Facts {
    /// The size limit and the remark as whole sentences, for the setup.
    pub(crate) fn limits(&self) -> String {
        let remark = self.remark.unwrap_or_default();

        format!("Size limit: {}. {remark}", self.largest_file.words())
    }
}

/// Everything known about a host apart from the time that its links work.
pub(crate) const fn facts(kind: UploaderKind) -> Facts {
    match kind {
        UploaderKind::ImgFish => Facts {
            name: "img.fish",
            note: "No account, media files only",
            ready: "No account, media files only",
            largest_file: SizeLimit::Known("95 MB"),
            remark: Some("You can delete files yourself."),
        },

        UploaderKind::Litterbox => Facts {
            name: "Litterbox",
            note: "No account, up to 3 days",
            ready: "No account, up to 3 days",
            largest_file: SizeLimit::Known("1 GB"),
            remark: Some("Many uploads failed in December 2026. Files cannot be deleted early."),
        },

        UploaderKind::Catbox => Facts {
            name: "Catbox",
            note: "No account, GIF up to 20 MB",
            ready: "No account, GIF up to 20 MB",
            largest_file: SizeLimit::Known("200 MB"),
            remark: Some(
                "Does not accept programs or Word documents. You cannot delete files yourself.",
            ),
        },

        UploaderKind::Imgur => Facts {
            name: "Imgur",
            note: "Needs a client ID, images only",
            ready: "Client ID entered, images only",
            largest_file: SizeLimit::Known("50 MB"),
            remark: Some(
                "Imgur gives out no new client IDs. Accepts JPEG, PNG, GIF, APNG, and TIFF, but \
                 no recordings. Large images may be compressed. Not available in the United \
                 Kingdom.",
            ),
        },

        UploaderKind::Pixeldrain => Facts {
            name: "Pixeldrain",
            note: "Needs an API key",
            ready: "API key entered",
            largest_file: SizeLimit::Known("10 GB"),
            remark: Some(
                "These are the limits of a free account. You can only delete files on \
                 Pixeldrain's own page.",
            ),
        },

        UploaderKind::Sul => Facts {
            name: "s-ul",
            note: "Needs an account key",
            ready: "Account key entered",
            largest_file: SizeLimit::NotStated,
            remark: Some("s-ul does not say how large files can be or how long it keeps them."),
        },

        UploaderKind::Custom => Facts {
            name: "Your own server",
            note: "Needs an address",
            ready: "Address entered",
            largest_file: SizeLimit::UpToYou,
            remark: None,
        },

        UploaderKind::Vgy => Facts {
            name: "vgy.me",
            note: "No longer available",
            ready: "No longer available",
            largest_file: SizeLimit::NotStated,
            remark: Some("Its upload service could not be verified. Choose another host."),
        },

        UploaderKind::Uguu => Facts {
            name: "Uguu",
            note: "No longer available",
            ready: "No longer available",
            largest_file: SizeLimit::NotStated,
            remark: Some("Its operator shut down the service. Choose another host."),
        },

        UploaderKind::TransferSh => Facts {
            name: "transfer.sh",
            note: "No longer available",
            ready: "No longer available",
            largest_file: SizeLimit::NotStated,
            remark: Some(
                "The public service was shut down. Choose another host or your own \
                          server.",
            ),
        },
    }
}

/// How long the links of a host work.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkTime {
    /// For a table, for example "2 years after the last view".
    pub words: SharedString,
    /// The same as a length of time, if there is one.
    pub hours: Option<f32>,
}

impl LinkTime {
    /// `lifetime_seconds` is what the own server is asked for.
    pub(crate) fn new(
        kind: UploaderKind,
        lifetime_seconds: u32,
        litterbox: LitterboxRetention,
    ) -> Self {
        let words = match Promise::of_uploader(kind, lifetime_seconds, litterbox) {
            // The own server gets a wish. Whether it follows is not known here.
            Promise::After(time) if kind == UploaderKind::Custom => format!("{time}, on request"),
            Promise::After(time) => time,
            Promise::Unviewed(time) => format!("{time} after the last view"),
            Promise::Nothing if kind == UploaderKind::Custom => UP_TO_YOU.to_owned(),
            Promise::Nothing => NOT_STATED.to_owned(),
        };

        let hours = match Retention::of(kind, lifetime_seconds, litterbox) {
            Retention::After(seconds) | Retention::Unviewed(seconds) => {
                Some(float(seconds) / float(HOUR))
            }

            Retention::Unknown => None,
        };

        Self {
            words: words.into(),
            hours,
        }
    }

    /// Where a bar for this time ends, as a share of five equal columns.
    ///
    /// They stand for hours, days, weeks, months, and years.
    /// Within a column a bar grows with the logarithm, so 3 hours can be told from 12.
    pub(crate) fn share(&self) -> f32 {
        /// Length of the unit in hours, and how many units fill its column.
        const COLUMNS: [(f32, f32); 5] = [
            (1., HOURS_IN_DAY),
            (HOURS_IN_DAY, 7.),
            (7. * HOURS_IN_DAY, 30. / 7.),
            (30. * HOURS_IN_DAY, 12.),
            (HOURS_IN_YEAR, 5.),
        ];

        let Some(hours) = self.hours else {
            return 0.;
        };
        // 24 hours are the end of the first column and not the start of the second.
        let column = COLUMNS
            .iter()
            .rposition(|(unit, _)| hours > *unit)
            .unwrap_or(0);
        let (unit, units) = COLUMNS[column];
        let inside = ((hours / unit).ln() / units.ln()).clamp(0., 1.);

        (float(column) + inside.mul_add(0.8, 0.2)) / float(COLUMNS.len())
    }
}

/// What to say about a link that came without a way to delete the file.
///
/// A record does not know its host, but the address of its link tells the ones that need words.
pub(crate) fn without_deletion_link(link: &str) -> &'static str {
    let address = url::Url::parse(link).ok();
    let host = address
        .as_ref()
        .and_then(url::Url::host_str)
        .unwrap_or_default();
    let is_on = |domain: &str| {
        host.strip_suffix(domain)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };

    if is_on("uguu.se") {
        "Uguu cannot delete it before it expires."
    } else if is_on("litter.catbox.moe") {
        "Litterbox cannot delete it before it expires."
    } else if is_on("catbox.moe") {
        "Catbox does not let you delete it."
    } else if is_on("pixeldrain.com") {
        "You can only delete it on Pixeldrain's own page."
    } else {
        "The host sent no deletion link."
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::number::whole;

    fn time(kind: UploaderKind, seconds: u32) -> LinkTime {
        LinkTime::new(kind, seconds, LitterboxRetention::SeventyTwoHours)
    }

    #[test]
    fn every_host_that_can_be_chosen_is_offered_once() {
        let offered = || WITHOUT_ACCOUNT.iter().chain(&WITH_CONNECTION);

        for kind in UploaderKind::AVAILABLE {
            assert_eq!(offered().filter(|host| **host == kind).count(), 1);
        }

        assert_eq!(offered().count(), UploaderKind::AVAILABLE.len());
        assert!(offered().all(|kind| kind.retirement_message().is_none()));
    }

    /// The setup shows them below the host that is suggested, and everything fits into its window.
    /// A second line would bring the scroll bar, and the page would jump.
    #[test]
    fn the_limits_of_the_first_host_fit_on_one_line() {
        const LINE: usize = 56;

        let suggested = sharer::config::AppConfig::default().uploader_kind;
        let limits = facts(suggested).limits();

        assert!(limits.chars().count() <= LINE, "{limits}");
    }

    #[test]
    fn hosts_that_need_a_key_are_not_offered_as_ready() {
        for kind in WITHOUT_ACCOUNT {
            assert!(!kind.requires_credential());
            assert!(facts(kind).note.starts_with("No account"));
        }

        for kind in WITH_CONNECTION {
            assert!(facts(kind).note.starts_with("Needs"));
        }
    }

    #[test]
    fn a_refused_header_name_comes_with_its_reason() {
        let about = |name: &str| {
            let config = sharer::config::AppConfig {
                uploader_kind: UploaderKind::Custom,
                uploader_url: "https://files.example/upload".to_owned(),
                upload_header_name: name.to_owned(),
                ..Default::default()
            };

            Connection::of(&config)
                .problem()
                .map(|problem| problem.words)
        };

        assert_eq!(
            about("Host").as_deref(),
            Some("Choose another header name, ShareR sets Host itself")
        );
        assert_eq!(
            about("My token").as_deref(),
            Some("Use only letters, digits, and hyphens in the header name")
        );
        assert_ne!(
            about("X-Token").as_deref(),
            Some("Use only letters, digits, and hyphens in the header name")
        );
    }

    #[test]
    fn a_link_without_a_way_to_delete_it_says_so() {
        for (link, words) in [
            ("https://o.uguu.se/a.png", "Uguu cannot"),
            ("https://litter.catbox.moe/a.png", "Litterbox cannot"),
            ("https://files.catbox.moe/a.png", "Catbox does not"),
            ("https://pixeldrain.com/u/a", "You can only"),
            ("https://notuguu.se/a.png", "The host sent no"),
            ("uguu.se", "The host sent no"),
        ] {
            assert!(without_deletion_link(link).starts_with(words), "{link}");
        }
    }

    #[test]
    fn nothing_is_claimed_about_unpublished_limits() {
        assert_eq!(facts(UploaderKind::Sul).largest_file, SizeLimit::NotStated);
        assert_eq!(time(UploaderKind::Sul, 86_400).words, NOT_STATED);
        assert_eq!(time(UploaderKind::Sul, 86_400).hours, None);
        assert_eq!(time(UploaderKind::Custom, 0).words, UP_TO_YOU);
        assert_eq!(
            time(UploaderKind::Custom, 86_400).words,
            "1 day, on request"
        );
    }

    #[test]
    fn a_length_of_time_is_drawn_exactly_where_one_is_promised() {
        for kind in WITHOUT_ACCOUNT.into_iter().chain(WITH_CONNECTION) {
            for seconds in [0, HOUR] {
                let promise = Promise::of_uploader(kind, seconds, LitterboxRetention::TwelveHours);

                assert_eq!(
                    time(kind, seconds).hours.is_some(),
                    promise != Promise::Nothing
                );
            }
        }
    }

    #[test]
    fn a_bar_ends_in_the_column_that_names_it() {
        let column = |kind, seconds| whole((time(kind, seconds).share() * 5.).ceil());

        assert_eq!(column(UploaderKind::Custom, 3 * HOUR), 1);
        assert_eq!(column(UploaderKind::Custom, 24 * HOUR), 1);
        assert_eq!(column(UploaderKind::Litterbox, 0), 2);
        assert_eq!(column(UploaderKind::Custom, 7 * 24 * HOUR), 2);
        assert_eq!(column(UploaderKind::Pixeldrain, 0), 4);
        assert_eq!(column(UploaderKind::Catbox, 0), 5);
        assert_eq!(column(UploaderKind::Imgur, 0), 0);
        assert!(time(UploaderKind::Custom, 10).share() > 0.);
    }
}
