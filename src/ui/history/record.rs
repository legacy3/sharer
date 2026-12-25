//! The rows of the page together with everything that is written about them.
//!
//! The words are made once when a page arrives, not again for every frame.

use std::{
    mem,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::NaiveDate;
use gpui_kit::SharedString;
use sharer::history::{HistorySort, HistorySortColumn, SortDirection};

use crate::{
    app::{
        history::HistoryRow,
        picture_file::{Head, Picture},
        state::HistoryState,
    },
    ui::{dates, lifetime::LinkState, number::clock, widgets::verbs::Subject, words},
};

/// One record as it is shown.
#[derive(Clone)]
pub(super) struct Record {
    pub id: i64,
    pub row: HistoryRow,
    /// The name of the file. The archive can have records without one.
    pub name: SharedString,
    /// Time of the day. Nothing for a record without a date.
    pub time: SharedString,
    /// Day in a few letters, for lists that are not ordered by date.
    pub date: SharedString,
    /// Day and time when it was made, the shorter the nearer that is.
    pub created: SharedString,
    /// The same as exactly as the archive knows it.
    pub created_in_full: SharedString,
    /// The address of its link, or else an unusual folder of its file.
    pub place: SharedString,
    /// Type, dimensions, length, and size on one line.
    pub facts: SharedString,
    /// What the head of the file tells about its picture.
    pub head: Option<Head>,
    /// The small picture, once it is decoded. It stays with a record that was removed.
    pub picture: Option<Picture>,
    /// Whether the picture is still to come.
    pub is_awaited: bool,
    /// How long a recording plays. Only its picture tells that.
    playtime: Option<Duration>,
    day: Option<NaiveDate>,
}

impl Record {
    /// `captures` is the folder where new captures go. A file in it needs no word about that.
    fn new(row: &HistoryRow, head: Option<Head>, today: NaiveDate, captures: &Path) -> Self {
        let moment = dates::local(row.created_at);
        let day = moment.map(|moment| moment.date());

        Self {
            id: row.token.entry_id,
            name: row.filename.clone(),
            time: moment.map_or_default(dates::time).into(),
            date: day
                .map_or_default(|day| dates::short_date(day, today))
                .into(),
            created: moment.map_or_else(
                || "Unknown".into(),
                |moment| dates::day_and_time(moment, today).into(),
            ),
            created_in_full: moment
                .map_or_else(|| "Unknown".into(), |moment| dates::in_full(moment).into()),
            place: if row.is_uploaded() {
                words::short_link(&row.link)
            } else if is_below(&row.local_path, captures) {
                SharedString::default()
            } else {
                words::short_folder(&row.local_path)
            },
            facts: facts(row, head, None),
            head,
            picture: None,
            is_awaited: false,
            playtime: None,
            day,
            row: row.clone(),
        }
    }

    /// Which capture it is about. The archive gives the number of a removed record again.
    pub(super) fn capture(&self) -> (i64, i64, String) {
        (self.id, self.row.created_at, self.row.local_path.clone())
    }

    /// Its number for the ids of elements. Records have positive ones.
    pub(super) const fn key(&self) -> u64 {
        self.id.unsigned_abs()
    }

    pub(super) fn is_same_day(&self, other: &Self) -> bool {
        self.day == other.day
    }

    /// What can be done with it. The state of its link changes with time.
    pub(super) fn subject(&self) -> Subject {
        Subject {
            is_hdr: self.head.is_some_and(Head::is_hdr),
            ..Subject::row(&self.row)
        }
    }

    /// Width and height of its picture.
    pub(super) fn extent(&self) -> Option<(u32, u32)> {
        self.head.map(|head| head.extent)
    }

    pub(super) fn link(&self) -> LinkState {
        LinkState::of_row(&self.row)
    }

    /// Whether nothing is left of it but this record.
    pub(super) const fn is_lost(&self) -> bool {
        !self.row.is_uploaded() && !self.row.has_local_file()
    }

    /// Whether its row has more to say than its name and its facts.
    pub(super) fn has_status(&self) -> bool {
        self.link() != LinkState::Private || self.is_lost() || self.row.is_out_of_reach()
    }

    /// The short status of a row. The normal case needs none: a file on this computer.
    pub(super) fn status(&self) -> Option<SharedString> {
        let link = self.link();

        match link {
            LinkState::Private if self.is_lost() => Some("File unavailable".into()),
            LinkState::Private if self.row.is_out_of_reach() => Some("Folder unavailable".into()),
            LinkState::Private => None,
            LinkState::Unanswered
            | LinkState::Open { .. }
            | LinkState::Soon { .. }
            | LinkState::Ended { .. } => Some(link.short()),
        }
    }

    /// What a screen reader says about it.
    pub(super) fn spoken(&self) -> SharedString {
        let status = self.status();

        [Some(self.facts.clone()), Some(self.moment()), status]
            .into_iter()
            .flatten()
            .filter(|words| !words.is_empty())
            .fold(self.name.to_string(), |spoken, words| {
                format!("{spoken}, {words}")
            })
            .into()
    }

    /// Take the picture that belongs to it. What it tells stays when the picture goes.
    fn show(&mut self, picture: Option<Picture>) {
        let playtime = picture.as_ref().and_then(|picture| picture.playtime);

        self.plays_for(playtime.or(self.playtime));
        self.picture = picture;
    }

    fn plays_for(&mut self, playtime: Option<Duration>) {
        if playtime != self.playtime {
            self.playtime = playtime;
            self.facts = facts(&self.row, self.head, playtime);
        }
    }

    /// Day and time within a sentence.
    fn moment(&self) -> SharedString {
        if self.day.is_some() {
            self.created.clone()
        } else {
            "unknown date".into()
        }
    }
}

impl std::fmt::Debug for Record {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A row holds the link that deletes the upload.
        formatter
            .debug_struct("Record")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Neighbors in the list under one heading.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Group {
    pub label: SharedString,
    pub records: Range<usize>,
}

/// The page that is shown. It stays until another one has arrived.
#[derive(Debug, Default)]
pub(super) struct Records {
    pub items: Vec<Record>,
    pub groups: Vec<Group>,
    today: Option<NaiveDate>,
    /// Where new captures go.
    captures: PathBuf,
}

impl Records {
    pub(super) fn position(&self, entry_id: i64) -> Option<usize> {
        self.items.iter().position(|record| record.id == entry_id)
    }

    /// Take the pictures that were decoded since the last time.
    pub(super) fn follow_pictures(&mut self, history: &HistoryState) {
        for record in &mut self.items {
            record.show(history.thumbnails.get(&record.id).cloned());
            record.is_awaited = history.awaited.contains(&record.id);
        }
    }

    /// Keep the records and take what is new about them, above all their tokens.
    ///
    /// The controller loads another page meanwhile, and everything can still be done with these.
    /// Returns the record that has got its link just now.
    pub(super) fn follow_rows(&mut self, history: &HistoryState) -> Option<i64> {
        let today = self.today.unwrap_or_else(dates::today);
        let mut published = None;

        for record in &mut self.items {
            let row = history
                .rows
                .iter()
                .find(|row| row.token.entry_id == record.id && record.row != **row);

            if let Some(row) = row {
                let was_public = record.link().works();
                let playtime = record.playtime;

                *record = Record {
                    picture: record.picture.take(),
                    is_awaited: record.is_awaited,
                    ..Record::new(row, record.head, today, &self.captures)
                };
                record.plays_for(playtime);

                if !was_public && record.link().works() {
                    published = Some(record.id);
                }
            }
        }

        published
    }

    /// Whether another day has begun since the words were made.
    pub(super) fn is_outdated(&self) -> bool {
        self.today.is_some_and(|today| today != dates::today())
    }

    /// A record that got its link since `before` was shown.
    pub(super) fn published_since(&self, before: &[Record]) -> Option<i64> {
        let was_private = |id: i64| {
            before
                .iter()
                .any(|record| record.id == id && !record.link().works())
        };

        self.items
            .iter()
            .find(|record| record.link().works() && was_private(record.id))
            .map(|record| record.id)
    }

    /// Whether these are the same records, whatever has changed about them.
    pub(super) fn are_those(&self, others: &[Record]) -> bool {
        self.items.len() == others.len()
            && self
                .items
                .iter()
                .zip(others)
                .all(|(one, other)| one.id == other.id)
    }

    /// Take the page that has arrived. Returns the records before, unless it is the same page.
    pub(super) fn follow(
        &mut self,
        history: &HistoryState,
        captures: &Path,
    ) -> Option<Vec<Record>> {
        let today = dates::today();
        let is_same = self.today == Some(today)
            && self.captures == captures
            && self.items.len() == history.rows.len()
            && self.items.iter().zip(&history.rows).all(|(record, row)| {
                record.row == *row && record.head == history.heads.get(&record.id).copied()
            });

        if is_same {
            return None;
        }

        let items = history
            .rows
            .iter()
            .map(|row| {
                let head = history.heads.get(&row.token.entry_id);

                Record::new(row, head.copied(), today, captures)
            })
            .collect::<Vec<_>>();

        self.today = Some(today);
        self.captures = captures.to_path_buf();
        self.groups = groups(&items, history.sort, today);

        Some(mem::replace(&mut self.items, items))
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// How a list is ordered, for its heading, the menu, and tooltips.
pub(super) const fn order_words(sort: HistorySort) -> &'static str {
    use HistorySortColumn::{CreatedAt, ExpiresAt, Filename, Size};
    use SortDirection::{Ascending, Descending};

    match (sort.column, sort.direction) {
        (CreatedAt, Descending) => "Newest first",
        (CreatedAt, Ascending) => "Oldest first",
        (Filename, Ascending) => "Name, A to Z",
        (Filename, Descending) => "Name, Z to A",
        (Size, Ascending) => "Smallest first",
        (Size, Descending) => "Largest first",
        (ExpiresAt, Ascending) => "Expires soonest first",
        (ExpiresAt, Descending) => "Expires latest first",
    }
}

/// Days while the date orders the records, and the order itself otherwise.
fn groups(records: &[Record], sort: HistorySort, today: NaiveDate) -> Vec<Group> {
    if records.is_empty() {
        return Vec::new();
    }

    if sort.column != HistorySortColumn::CreatedAt {
        return vec![Group {
            label: order_words(sort).into(),
            records: 0..records.len(),
        }];
    }

    let mut start = 0;

    records
        .chunk_by(|one, next| one.day == next.day)
        .map(|chunk| {
            let end = start + chunk.len();
            let records = mem::replace(&mut start, end)..end;
            let day = chunk.first().and_then(|record| record.day);
            let label = day.map_or_else(
                || "Unknown date".into(),
                |day| dates::heading(day, today).into(),
            );

            Group { label, records }
        })
        .collect()
}

/// Whether a file is in this folder. Captures lie in one folder for each month below it.
fn is_below(path: &str, folder: &Path) -> bool {
    !folder.as_os_str().is_empty() && Path::new(path).starts_with(folder)
}

fn facts(row: &HistoryRow, head: Option<Head>, playtime: Option<Duration>) -> SharedString {
    // The file itself knows its format better than its name.
    let kind = head
        .map(|head| head.format.to_owned())
        .or_else(|| words::extension(&row.filename));
    let extent = head.map(|head| words::pixels(head.extent.0, head.extent.1));
    let playtime = playtime.map(|playtime| clock(playtime.as_secs().max(1)));
    let size = (!row.size.is_empty()).then(|| row.size.to_string());

    [kind, extent, playtime, size]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
        .into()
}

#[cfg(test)]
mod tests {
    use gpui_kit::SharedString;
    use sharer::{
        history::{HistorySort, HistorySortColumn},
        storage::LocalFile,
    };

    use super::*;
    use crate::app::history::RowToken;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn record(day: Option<NaiveDate>) -> Record {
        Record {
            day,
            ..of(&HistoryRow::default(), date(2026, 10, 21))
        }
    }

    fn of(row: &HistoryRow, today: NaiveDate) -> Record {
        Record::new(row, None, today, Path::new("/pictures/ShareR"))
    }

    #[test]
    fn only_an_unusual_folder_is_named() {
        let place = |path: &str, link: &str| {
            let row = HistoryRow {
                local_path: path.to_owned(),
                link: link.to_owned(),
                ..HistoryRow::default()
            };

            of(&row, date(2026, 10, 21)).place
        };

        assert_eq!(place("/pictures/ShareR/2026-10/map.png", ""), "");
        assert_eq!(place("/pictures/ShareR/map.png", ""), "");
        assert_eq!(
            place("/pictures/ShareR-old/map.png", ""),
            "/pictures/ShareR-old"
        );
        assert_eq!(place("/plans/map.png", ""), "/plans");
        assert_eq!(
            place("/pictures/ShareR/map.png", "https://files.example/map.png"),
            "files.example/map.png"
        );
    }

    #[test]
    fn a_record_that_got_its_link_is_news_once() {
        let today = date(2026, 10, 21);
        let local = HistoryRow {
            token: RowToken {
                generation: 1,
                entry_id: 7,
            },
            ..HistoryRow::default()
        };
        let shared = HistoryRow {
            link: "https://files.example/map.png".to_owned(),
            ..local.clone()
        };
        let [before, after] = [local, shared].map(|row| Records {
            items: vec![of(&row, today)],
            ..Records::default()
        });

        assert_eq!(after.published_since(&before.items), Some(7));
        assert_eq!(after.published_since(&after.items), None);
        assert_eq!(
            after.published_since(&[]),
            None,
            "it was never seen without"
        );
    }

    #[test]
    fn a_file_that_is_gone_differs_from_one_whose_folder_is_away() {
        let status = |file| {
            let row = HistoryRow {
                local_path: "/captures/map.png".to_owned(),
                file,
                ..HistoryRow::default()
            };
            let record = of(&row, date(2026, 10, 21));

            (record.status(), record.is_lost())
        };

        assert_eq!(status(LocalFile::Present), (None, false));
        assert_eq!(
            status(LocalFile::Missing),
            (Some("File unavailable".into()), true)
        );
        assert_eq!(
            status(LocalFile::Unreachable),
            (Some("Folder unavailable".into()), false)
        );
    }

    #[test]
    fn records_of_one_day_stand_under_one_heading() {
        let today = date(2026, 10, 21);
        let records = [
            Some(today),
            Some(today),
            Some(date(2026, 10, 20)),
            None,
            None,
        ]
        .map(record)
        .to_vec();
        let ranges = groups(&records, HistorySort::default(), today)
            .into_iter()
            .map(|group| (group.label, group.records))
            .collect::<Vec<_>>();

        assert_eq!(
            ranges,
            [
                (SharedString::from("Today"), 0..2),
                ("Yesterday".into(), 2..3),
                ("Unknown date".into(), 3..5),
            ]
        );
    }

    #[test]
    fn another_order_has_one_heading() {
        let sort = HistorySort {
            column: HistorySortColumn::Size,
            ..HistorySort::default()
        };
        let records = [None, Some(date(2026, 1, 1))].map(record).to_vec();
        let headings = groups(&records, sort, date(2026, 10, 21));

        assert_eq!(
            headings,
            [Group {
                label: "Largest first".into(),
                records: 0..2,
            }]
        );
    }

    #[test]
    fn a_recording_tells_how_long_it_plays_as_soon_as_that_is_known() {
        let row = HistoryRow {
            filename: "region.webp".into(),
            size: "2 MB".into(),
            ..HistoryRow::default()
        };
        let mut record = of(&row, date(2026, 10, 21));

        assert_eq!(record.facts, "WebP, 2 MB");
        let mut first_frame = Picture::sample(30, 20);

        first_frame.playtime = Some(Duration::from_millis(7_600));
        record.show(Some(first_frame));
        assert_eq!(record.facts, "WebP, 0:07, 2 MB");
        // The pictures go while the window is hidden, and nothing jumps when they come back.
        record.show(None);
        assert_eq!(record.facts, "WebP, 0:07, 2 MB");
    }

    #[test]
    fn a_record_tells_what_is_known_and_never_its_deletion_link() {
        let row = HistoryRow {
            token: RowToken {
                generation: 1,
                entry_id: 7,
            },
            filename: "report.pdf".into(),
            size: "2 MB".into(),
            delete_link: "https://delete.example/secret".to_owned(),
            ..HistoryRow::default()
        };
        let record = of(&row, date(2026, 10, 21));

        assert_eq!(record.created, "Unknown");
        assert_eq!(
            record.spoken(),
            "report.pdf, PDF, 2 MB, unknown date, File unavailable"
        );
        assert!(!format!("{record:?}").contains("secret"));
    }
}
