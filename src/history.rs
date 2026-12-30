//! Persistent capture-history values stored by the `SQLite` backend.

mod days;

use serde::{Deserialize, Serialize};

use crate::upload::{Retention, UploadReceipt};

#[doc(inline)]
pub use self::days::{PERIODS, days};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HistorySortColumn {
    Filename,
    #[default]
    CreatedAt,
    Size,
    ExpiresAt,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SortDirection {
    Ascending,
    #[default]
    Descending,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HistorySort {
    pub column: HistorySortColumn,
    pub direction: SortDirection,
}

/// Which stored capture receipts are visible in the history workspace.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HistoryFilter {
    #[default]
    All,
    LocalOnly,
    Uploaded,
}

impl HistoryFilter {
    /// The number that stands for this filter in a query.
    #[must_use]
    pub const fn index(self) -> i32 {
        match self {
            Self::All => 0,
            Self::LocalOnly => 1,
            Self::Uploaded => 2,
        }
    }
}

/// How many records match a search, for every [`HistoryFilter`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HistoryCounts {
    pub local_only: u64,
    pub uploaded: u64,
}

impl HistoryCounts {
    /// The number of records behind `filter`.
    #[must_use]
    pub const fn of(self, filter: HistoryFilter) -> u64 {
        match filter {
            HistoryFilter::All => self.local_only.saturating_add(self.uploaded),
            HistoryFilter::LocalOnly => self.local_only,
            HistoryFilter::Uploaded => self.uploaded,
        }
    }
}

/// One successful local capture or upload and its available actions.
#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct HistoryEntry {
    pub id: i64,
    /// When the capture was made, or when another file was uploaded.
    /// A second link to the same capture does not change that.
    #[serde(default)]
    pub created_at: i64,
    /// When the link was issued. Zero in records that were never uploaded or are very old.
    ///
    /// Without a link the host got the whole file then, but has not answered with one.
    #[serde(default)]
    pub uploaded_at: i64,
    pub link: String,
    pub delete_url: String,
    pub local_path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub expires_at: String,
}

impl HistoryEntry {
    /// Move a server receipt into a persistent entry without cloning its strings.
    #[must_use]
    pub fn from_receipt(receipt: UploadReceipt, local_path: Option<&std::path::Path>) -> Self {
        let now = chrono::Utc::now().timestamp();

        Self {
            id: 0,
            created_at: now,
            uploaded_at: now,
            link: receipt.link,
            delete_url: receipt.delete_url,
            local_path: local_path.map_or_default(|path| path.to_string_lossy().into_owned()),
            filename: receipt.original_name,
            size_bytes: receipt.size_bytes,
            expires_at: receipt.expires_at,
        }
    }

    /// Create a history entry for a capture that remains only on this computer.
    #[must_use]
    pub fn local(filename: String, size_bytes: u64, path: &std::path::Path) -> Self {
        Self {
            id: 0,
            created_at: chrono::Utc::now().timestamp(),
            uploaded_at: 0,
            link: String::new(),
            delete_url: String::new(),
            local_path: path.to_string_lossy().into_owned(),
            filename,
            size_bytes,
            expires_at: String::new(),
        }
    }

    /// Remember that the host may have published the file without telling the link.
    pub fn mark_unanswered(&mut self) {
        self.uploaded_at = chrono::Utc::now().timestamp();
    }

    /// Whether the file may be public under a link that nobody knows.
    #[must_use]
    pub const fn is_unanswered(&self) -> bool {
        self.link.is_empty() && self.uploaded_at > 0
    }

    /// Whether it tells anything that does not end with the local file.
    #[must_use]
    pub const fn knows_an_upload(&self) -> bool {
        !self.link.is_empty() || !self.delete_url.is_empty() || self.is_unanswered()
    }

    /// The moment the link stops working, in Unix seconds, if the host has named one.
    ///
    /// Hosts that count from the last visit, or that promise nothing, have no such moment.
    #[must_use]
    pub fn link_ends_at(&self) -> Option<i64> {
        if self.link.is_empty() {
            return None;
        }

        if let Ok(moment) = chrono::DateTime::parse_from_rfc3339(&self.expires_at) {
            return Some(moment.timestamp());
        }

        // Older records do not know when the host started to count.
        let started = Some(self.uploaded_at).filter(|uploaded_at| *uploaded_at > 0)?;

        match Retention::recorded(&self.expires_at) {
            Retention::After(seconds) => started.checked_add(i64::from(seconds)),
            Retention::Unviewed(_) | Retention::Unknown => None,
        }
    }
}

/// Leaves out the deletion link: anybody who reads it can delete the upload.
impl std::fmt::Debug for HistoryEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HistoryEntry")
            .field("id", &self.id)
            .field("created_at", &self.created_at)
            .field("uploaded_at", &self.uploaded_at)
            .field("filename", &self.filename)
            .field("link", &self.link)
            .field("local_path", &self.local_path)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uploaded(expires_at: &str) -> HistoryEntry {
        HistoryEntry {
            uploaded_at: 1_000,
            link: "https://files.example/capture.png".to_owned(),
            expires_at: expires_at.to_owned(),
            ..HistoryEntry::default()
        }
    }

    #[test]
    fn links_end_when_the_host_said_so() {
        for (description, seconds) in [
            ("3 hours (host policy)", 3 * 3_600),
            ("1 hour (requested)", 3_600),
            ("72 hours (requested)", 72 * 3_600),
        ] {
            assert_eq!(
                uploaded(description).link_ends_at(),
                Some(1_000 + seconds),
                "{description}"
            );
        }

        assert_eq!(
            uploaded("1970-01-01T01:00:00+01:00").link_ends_at(),
            Some(0)
        );
    }

    #[test]
    fn links_without_a_promised_end_never_look_expired() {
        for description in [
            "",
            "2 years without access",
            "managed by Custom",
            "soon",
            "x hours (requested)",
            "9223372036854775807 hours (requested)",
        ] {
            assert_eq!(uploaded(description).link_ends_at(), None, "{description}");
        }

        let from_older_version = HistoryEntry {
            uploaded_at: 0,
            ..uploaded("3 hours (host policy)")
        };
        let local = HistoryEntry {
            link: String::new(),
            ..uploaded("3 hours (host policy)")
        };

        assert_eq!(from_older_version.link_ends_at(), None);
        assert_eq!(local.link_ends_at(), None);
    }
}
