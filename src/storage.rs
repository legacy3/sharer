//! Capability-scoped `SQLite` persistence and capture-directory helpers.

use std::{
    cell::RefCell,
    ffi::OsString,
    io::{Error as IoError, ErrorKind, Result as IoResult},
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};
#[cfg(unix)]
use cap_std::fs::{OpenOptions, OpenOptionsExt as _, Permissions, PermissionsExt as _};
use cap_std::{ambient_authority, fs::Dir};
use chrono::{Local, NaiveDate};
use directories::{ProjectDirs, UserDirs};
use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};

use crate::{
    MAX_HISTORY_PAGE_SIZE,
    history::{
        self, HistoryCounts, HistoryEntry, HistoryFilter, HistorySort, HistorySortColumn,
        SortDirection,
    },
};

mod damage;
mod schema;

#[doc(inline)]
pub use self::damage::{is_damaged, set_aside};

const DATABASE_FILE: &str = "sharer.sqlite3";
const SQLITE_CACHE_KIB: i64 = -512;
const HISTORY_COLUMNS: &str = "id, created_at, original_name, size_bytes, link, delete_url,
    expires_at, local_path, uploaded_at";
// Search only ordinary display values. Deletion URLs are private capabilities.
const HISTORY_SELECTION: &str = "WHERE (?1 = ''
    OR instr(lower(original_name), lower(?1)) > 0
    OR instr(lower(link), lower(?1)) > 0
    OR instr(lower(local_path), lower(?1)) > 0
    OR (created_at >= ?3 AND created_at < ?4))
    AND (?2 = 0 OR (?2 = 1 AND link = '') OR (?2 = 2 AND link <> ''))";

/// Minimal persistence interface used by configuration code.
pub trait Storage {
    /// Read a named settings value.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot be read.
    fn read(&self, name: &str) -> IoResult<Option<Vec<u8>>>;

    /// Replace a named settings value.
    ///
    /// # Errors
    ///
    /// Returns an error when the value cannot be committed.
    fn write(&self, name: &str, contents: &[u8]) -> IoResult<()>;

    /// Replace a named settings value with what `change` makes of the stored one.
    ///
    /// No other process can write between the two.
    ///
    /// # Errors
    ///
    /// Returns an error when `change` fails, or when the value cannot be read or committed.
    fn update(
        &self,
        name: &str,
        change: impl FnOnce(Option<Vec<u8>>) -> Result<Vec<u8>>,
    ) -> Result<()>;
}

/// Storage rooted at this application's platform configuration directory.
pub struct PlatformStorage {
    connection: RefCell<Connection>,
    directory: PathBuf,
}

/// What is at the path of a saved capture right now.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LocalFile {
    #[default]
    Present,
    /// Its folder is there, and no file has this name.
    Missing,
    /// Nobody can tell, for example because its drive is not connected.
    Unreachable,
}

/// Why a locked database refuses, in words for a user.
const IN_USE: &str = "another program is using the ShareR database";

/// Says what `SQLite` could not do.
trait OrLocked<T> {
    /// Name the failed action, or the lock if that was in the way.
    ///
    /// The lock is all that a user can do something about.
    fn or_locked(self, action: &'static str) -> Result<T>;
}

impl<T> OrLocked<T> for rusqlite::Result<T> {
    fn or_locked(self, action: &'static str) -> Result<T> {
        self.map_err(|error| {
            if is_lock(&error) {
                IoError::new(ErrorKind::ResourceBusy, IN_USE).into()
            } else {
                anyhow::Error::new(error).context(action)
            }
        })
    }
}

fn is_lock(error: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};

    matches!(
        error.sqlite_error_code(),
        Some(DatabaseBusy | DatabaseLocked)
    )
}

/// Resolve the directory that holds settings, history, and the instance lock.
///
/// # Errors
///
/// Returns an error when no configuration directory is available.
pub fn config_directory() -> Result<PathBuf> {
    chosen_directory(
        std::env::var_os("SHARER_CONFIG_DIR"),
        ProjectDirs::config_dir,
    )
    .context("configuration directory unavailable")
}

/// Resolve the directory for large files that belong to this computer alone.
///
/// Every profile has one of its own, so the lock of a profile covers what is there.
///
/// # Errors
///
/// Returns an error when no such directory is available.
pub fn local_data_directory() -> Result<PathBuf> {
    chosen_directory(std::env::var_os("SHARER_CONFIG_DIR"), place_of_large_files)
        .context("data directory unavailable")
}

/// Where a profile that nobody has chosen keeps its large files.
fn place_of_large_files(directories: &ProjectDirs) -> &Path {
    if cfg!(windows) {
        // Windows can copy the settings to a server at every sign-out, or keep them there.
        directories.data_local_dir()
    } else {
        // Linux has a directory for data as well. Two profiles that differ only in
        // `XDG_CONFIG_HOME` would share it, and take each other's files away.
        directories.config_dir()
    }
}

/// The directory of a profile that somebody has chosen holds everything.
fn chosen_directory(
    chosen: Option<OsString>,
    usual: impl FnOnce(&ProjectDirs) -> &Path,
) -> Option<PathBuf> {
    chosen
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            ProjectDirs::from("re", "", "sharer").map(|directories| usual(&directories).to_owned())
        })
}

impl PlatformStorage {
    /// Open the application's platform configuration database.
    ///
    /// Set `SHARER_CONFIG_DIR` to use a portable profile in a specific directory.
    ///
    /// # Errors
    ///
    /// Returns an error when no configuration directory is available or `SQLite` cannot open it.
    pub fn open() -> Result<Self> {
        Self::open_in(&config_directory()?)
    }

    /// Open a `ShareR` database in a specific directory.
    ///
    /// This is primarily useful for isolated tests and portable installations.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory or `SQLite` database cannot be initialized.
    pub fn open_in(path: &Path) -> Result<Self> {
        let profile_directory =
            std::path::absolute(path).context("failed to resolve the ShareR profile directory")?;

        create_profile_directory(path)
            .with_context(|| format!("failed to create {}", path.display()))?;
        #[cfg(unix)]
        protect_database(path).context("failed to make the ShareR database private")?;
        let mut connection = Connection::open(path.join(DATABASE_FILE))
            .or_locked("failed to open the ShareR database")?;

        connection
            .pragma_update(None, "cache_size", SQLITE_CACHE_KIB)
            .or_locked("failed to limit the SQLite page cache")?;
        // Without this a removed record stays readable in the file, with its deletion link.
        connection
            .execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")
            .or_locked("failed to configure the ShareR database")?;
        schema::prepare(&mut connection)?;

        Ok(Self {
            connection: RefCell::new(connection),
            directory: profile_directory,
        })
    }

    /// Return the resolved profile directory for an independent background connection.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Limit this connection's wait for a conflicting database lock.
    ///
    /// # Errors
    ///
    /// Returns an error when `SQLite` cannot install the timeout.
    pub fn set_lock_wait_timeout(&self, timeout: Duration) -> Result<()> {
        self.connection
            .borrow()
            .busy_timeout(timeout)
            .or_locked("failed to configure the database lock timeout")
    }

    /// Insert one upload without retaining previous entries in memory.
    ///
    /// # Errors
    ///
    /// Returns an error when the entry cannot be represented or committed.
    pub fn insert_history(&self, entry: &HistoryEntry) -> Result<i64> {
        insert_record(&self.connection.borrow(), entry)
    }

    /// Insert the first record of a file that `ShareR` has just created.
    ///
    /// Its name was free, so the file of every record with this path is gone.
    /// These records lose the path, or they would offer and delete the new file as their own.
    /// So nothing slow may come in between: later, the path can belong to a newer capture.
    /// Everything else about them stays, above all the deletion link.
    /// Whatever comes after this is for [`Self::complete_history_upload`].
    ///
    /// # Errors
    ///
    /// Returns an error when the entry cannot be represented or committed. Nothing changes then.
    pub fn insert_new_capture(&self, entry: &HistoryEntry) -> Result<i64> {
        const FAILURE: &str = "failed to append upload history";

        let connection = self.connection.borrow();
        let transaction = connection.unchecked_transaction().or_locked(FAILURE)?;

        // A capture that was only uploaded has no path, like many other records.
        if !entry.local_path.is_empty() {
            forget_path(&transaction, &entry.local_path).or_locked(FAILURE)?;
        }

        let id = insert_record(&transaction, entry)?;

        transaction.commit().or_locked(FAILURE)?;

        Ok(id)
    }

    /// Read a history record before starting an action on its local file.
    ///
    /// # Errors
    ///
    /// Returns an error when `SQLite` cannot read or decode the record.
    pub fn history_entry(&self, id: i64) -> Result<Option<HistoryEntry>> {
        self.connection
            .borrow()
            .query_row(
                &format!("SELECT {HISTORY_COLUMNS} FROM upload_history WHERE id = ?1"),
                [id],
                history_entry_from_row,
            )
            .optional()
            .or_locked("failed to read history entry")
    }

    /// Record how an upload has ended, with its links if there are any.
    ///
    /// `original` is what was known about the file before. Its record gets the result.
    /// If it is gone, was changed, was never stored, or has a link, the result is a new record.
    /// So no link gets lost, and none takes the place of another one.
    /// Its date stays that of the capture, or a second link would look like a newer capture.
    ///
    /// Somebody can take the file away meanwhile, and a newer capture can get its name.
    /// So a record that has lost its path never gets it back.
    /// A new one gets the path only if no record of another capture has it.
    /// Only the records tell whose file it is, and that has two limits:
    /// - If `original` has no record, nobody knows of a newer capture that was removed again.
    ///   The new record gets the path to its file then.
    /// - Records with the same path, name, size, and second are about the same capture here.
    ///   `SQLite` gives the number of a removed record to the next one, which gets the links then.
    ///
    /// `uploaded` tells afterwards what is stored. Files on disk are never changed.
    ///
    /// # Errors
    ///
    /// Returns an error for another path, an invalid size, or a database failure.
    /// Nothing changes then.
    pub fn complete_history_upload(
        &self,
        original: &HistoryEntry,
        uploaded: &mut HistoryEntry,
    ) -> Result<()> {
        const FAILURE: &str = "failed to update local capture history";

        anyhow::ensure!(
            uploaded.local_path == original.local_path,
            "history upload receipt must retain the original local path"
        );
        let original_size = i64::try_from(original.size_bytes)
            .context("original size exceeds SQLite's integer range")?;
        let uploaded_size = i64::try_from(uploaded.size_bytes)
            .context("upload size exceeds SQLite's integer range")?;
        let connection = self.connection.borrow();
        // Another process can save a capture at any moment, also between two of these steps.
        let transaction = Transaction::new_unchecked(&connection, TransactionBehavior::Immediate)
            .or_locked(FAILURE)?;
        let kept_path = transaction
            .query_row(
                "UPDATE upload_history
             SET original_name = ?1, size_bytes = ?2, link = ?3, delete_url = ?4, expires_at = ?5,
                 uploaded_at = ?13, link_ends_at = ?14
             WHERE id = ?6 AND created_at = ?7 AND original_name = ?8 AND size_bytes = ?9
               AND link = '' AND delete_url = ?10 AND expires_at = ?11
               AND local_path IN (?12, '')
             RETURNING local_path",
                params![
                    uploaded.filename,
                    uploaded_size,
                    uploaded.link,
                    uploaded.delete_url,
                    uploaded.expires_at,
                    original.id,
                    original.created_at,
                    original.filename,
                    original_size,
                    original.delete_url,
                    original.expires_at,
                    original.local_path,
                    uploaded.uploaded_at,
                    uploaded.link_ends_at(),
                ],
                |row| row.get(0),
            )
            .optional()
            .or_locked(FAILURE)?;
        let mut stored = uploaded.clone();

        if let Some(local_path) = kept_path {
            stored.id = original.id;
            stored.created_at = original.created_at;
            stored.local_path = local_path;
        } else {
            stored.created_at = original.created_at;

            if !has_its_path(&transaction, original).or_locked(FAILURE)? {
                stored.local_path.clear();
            }

            stored.id = insert_record(&transaction, &stored)?;
        }

        transaction.commit().or_locked(FAILURE)?;
        *uploaded = stored;

        Ok(())
    }

    /// Take from an entry what its record has lost.
    ///
    /// This is for an upload that has brought no link. Nothing changes in the history.
    /// The entry keeps the path only as long as the record of its capture has it.
    /// If that is gone, the number is gone as well, because the next record can get it.
    /// The links stay in any case.
    ///
    /// # Errors
    ///
    /// Returns an error when `SQLite` cannot read the record. The entry stays as it is then.
    pub fn follow_record(&self, entry: &mut HistoryEntry) -> Result<()> {
        let recorded = recorded_path(&self.connection.borrow(), entry)
            .or_locked("failed to read history entry")?;

        if recorded.is_none() {
            entry.id = 0;
        }

        entry.local_path = recorded.unwrap_or_default();

        Ok(())
    }

    /// Load one newest-first page from the complete upload archive.
    ///
    /// # Errors
    ///
    /// Returns an error when the page bounds overflow or `SQLite` cannot read a row.
    pub fn history_page(&self, offset: usize, limit: usize) -> Result<Vec<HistoryEntry>> {
        self.history_page_sorted(offset, limit, HistorySort::default())
    }

    /// Load one page from the complete capture archive in the requested table order.
    ///
    /// # Errors
    ///
    /// Returns an error when the page bounds overflow or `SQLite` cannot read a row.
    pub fn history_page_sorted(
        &self,
        offset: usize,
        limit: usize,
        sort: HistorySort,
    ) -> Result<Vec<HistoryEntry>> {
        self.history_page_filtered(offset, limit, sort, "", HistoryFilter::All)
    }

    /// How many records stand before this one in the newest-first archive.
    ///
    /// There is no answer for a record that does not exist.
    ///
    /// # Errors
    ///
    /// Returns an error when `SQLite` cannot read the archive.
    pub fn history_position(&self, id: i64) -> Result<Option<u64>> {
        // The same order as the default one of `history_page`.
        const NEWER: &str = "SELECT count(*) FROM upload_history
             WHERE (created_at, id) > (SELECT created_at, id FROM upload_history WHERE id = ?1)";

        if self.history_entry(id)?.is_none() {
            return Ok(None);
        }

        let newer: i64 = self
            .connection
            .borrow()
            .query_row(NEWER, [id], |row| row.get(0))
            .or_locked("failed to find a record in the upload history")?;

        Ok(u64::try_from(newer).ok())
    }

    /// Load one bounded, sorted page matching a literal substring and receipt state.
    ///
    /// Search matches filenames, public links, and local paths with `SQLite`'s ASCII case folding.
    /// It also matches the days that [`crate::history::days`] understands, in local time.
    /// Whitespace around the query is ignored, and deletion URLs are never searched.
    /// Local-only records include missing files so their history can still be found and removed.
    ///
    /// # Errors
    ///
    /// Returns an error when page bounds overflow or `SQLite` cannot read a row.
    pub fn history_page_filtered(
        &self,
        offset: usize,
        limit: usize,
        sort: HistorySort,
        query: &str,
        filter: HistoryFilter,
    ) -> Result<Vec<HistoryEntry>> {
        let offset = i64::try_from(offset).context("history offset is too large")?;
        let page_limit = history_page_limit(limit)?;
        let order = history_order(sort);
        let sql = format!(
            "SELECT {HISTORY_COLUMNS}
             FROM upload_history {HISTORY_SELECTION} ORDER BY {order} LIMIT ?5 OFFSET ?6"
        );
        let created = moments_of(query);
        let connection = self.connection.borrow();

        read_history_page(
            &connection,
            &sql,
            params![
                query.trim(),
                filter.index(),
                created.start,
                created.end,
                page_limit,
                offset
            ],
            limit,
        )
    }

    /// Count the records that match a search, separately for local and uploaded ones.
    ///
    /// Search semantics match [`Self::history_page_filtered`].
    ///
    /// # Errors
    ///
    /// Returns an error when `SQLite` cannot count the matching records.
    pub fn history_counts(&self, query: &str) -> Result<HistoryCounts> {
        let sql = format!(
            "SELECT COUNT(*) FILTER (WHERE link = ''), COUNT(*) FILTER (WHERE link <> '')
             FROM upload_history {HISTORY_SELECTION}"
        );
        let created = moments_of(query);
        let (local_only, uploaded) = self
            .connection
            .borrow()
            .query_row(
                &sql,
                params![
                    query.trim(),
                    HistoryFilter::All.index(),
                    created.start,
                    created.end
                ],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .or_locked("failed to count upload history")?;
        let count =
            |value| u64::try_from(value).context("SQLite returned a negative history count");

        Ok(HistoryCounts {
            local_only: count(local_only)?,
            uploaded: count(uploaded)?,
        })
    }

    /// Remove one history record without deleting local or remote files.
    ///
    /// # Errors
    ///
    /// Returns an error when the record cannot be removed.
    pub fn remove_history(&self, id: i64) -> Result<()> {
        self.connection
            .borrow()
            .execute("DELETE FROM upload_history WHERE id = ?1", [id])
            .or_locked("failed to remove history entry")?;

        Ok(())
    }

    /// Forget where a file was after `ShareR` has deleted it. Returns the records that are gone.
    ///
    /// A record that knows an upload loses the path and keeps everything else.
    /// Nothing is left of the others, see [`HistoryEntry::knows_an_upload`].
    /// Only the first record of a new capture takes a path away as well, because its file is there.
    /// Nothing else may do this: a file that cannot be found can come back with its drive.
    ///
    /// # Errors
    ///
    /// Returns an error when the history records cannot be updated. All of them stay then.
    pub fn forget_deleted_file(&self, local_path: &str) -> Result<Vec<i64>> {
        const FAILURE: &str = "failed to update history entry";

        let connection = self.connection.borrow();
        let transaction = connection.unchecked_transaction().or_locked(FAILURE)?;
        let removed = transaction
            .prepare(
                "DELETE FROM upload_history
                 WHERE local_path = ?1 AND link = '' AND delete_url = '' AND uploaded_at <= 0
                 RETURNING id",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([local_path], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<i64>>>()
            })
            .or_locked(FAILURE)?;

        forget_path(&transaction, local_path).or_locked(FAILURE)?;
        transaction.commit().or_locked(FAILURE)?;

        Ok(removed)
    }

    fn read_setting(&self, name: &str) -> rusqlite::Result<Option<Vec<u8>>> {
        self.connection
            .borrow()
            .query_row("SELECT value FROM settings WHERE key = ?1", [name], |row| {
                row.get(0)
            })
            .optional()
    }

    fn write_setting(&self, name: &str, contents: &[u8]) -> rusqlite::Result<()> {
        self.connection.borrow().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![name, contents],
        )?;

        Ok(())
    }

    fn update_setting(
        &self,
        name: &str,
        change: impl FnOnce(Option<Vec<u8>>) -> Result<Vec<u8>>,
    ) -> Result<()> {
        let connection = self.connection.borrow();
        // The lock for writing comes before the read, or two processes could read the same.
        let transaction = Transaction::new_unchecked(&connection, TransactionBehavior::Immediate)
            .map_err(sqlite_io_error)?;
        let contents = change(self.read(name)?)?;

        self.write(name, &contents)?;
        transaction.commit().map_err(sqlite_io_error)?;

        Ok(())
    }
}

fn insert_record(connection: &Connection, entry: &HistoryEntry) -> Result<i64> {
    let size_bytes =
        i64::try_from(entry.size_bytes).context("upload size exceeds SQLite's integer range")?;

    connection
        .execute(
            "INSERT INTO upload_history
             (created_at, original_name, size_bytes, link, delete_url, expires_at, local_path,
              uploaded_at, link_ends_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                entry.created_at,
                entry.filename,
                size_bytes,
                entry.link,
                entry.delete_url,
                entry.expires_at,
                entry.local_path,
                entry.uploaded_at,
                entry.link_ends_at()
            ],
        )
        .or_locked("failed to append upload history")?;

    Ok(connection.last_insert_rowid())
}

/// Whether the path still leads to the file of `original`.
///
/// Only the records can tell that. The disk does not say which capture a file is.
fn has_its_path(connection: &Connection, original: &HistoryEntry) -> rusqlite::Result<bool> {
    if original.local_path.is_empty() {
        return Ok(false);
    }

    if original.id != 0 {
        // A newer capture takes the path away from its record, and without that nobody knows.
        return Ok(recorded_path(connection, original)?.as_ref() == Some(&original.local_path));
    }

    // No record has lost the path to its file yet. The name was free when that was made, so the
    // files of older captures are gone. Every other one with the path is newer, or it is the same.
    connection.execute(
        "UPDATE upload_history SET local_path = '' WHERE local_path = ?1 AND created_at < ?2",
        params![original.local_path, original.created_at],
    )?;
    connection.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM upload_history WHERE local_path = ?1
           AND NOT (created_at = ?2 AND original_name = ?3 AND size_bytes = ?4))",
        params![
            original.local_path,
            original.created_at,
            original.filename,
            original.size_bytes
        ],
        |row| row.get(0),
    )
}

/// The path that the record of a capture still has.
///
/// Nothing if that record is gone. Another capture can have its number by now.
fn recorded_path(
    connection: &Connection,
    original: &HistoryEntry,
) -> rusqlite::Result<Option<String>> {
    connection
        .query_row(
            "SELECT local_path FROM upload_history
             WHERE id = ?1 AND created_at = ?2 AND original_name = ?3 AND size_bytes = ?4
               AND local_path IN (?5, '')",
            params![
                original.id,
                original.created_at,
                original.filename,
                original.size_bytes,
                original.local_path
            ],
            |row| row.get(0),
        )
        .optional()
}

/// Take a path away from every record that has it. Everything else about them stays.
fn forget_path(connection: &Connection, local_path: &str) -> rusqlite::Result<usize> {
    connection.execute(
        "UPDATE upload_history SET local_path = '' WHERE local_path = ?1",
        [local_path],
    )
}

/// The moments from the first to the last day that a search names. Mostly there are none.
fn moments_of(query: &str) -> Range<i64> {
    history::days(query, Local::now().date_naive())
        .and_then(|days| Some(start_of(days.start)?..start_of(days.end)?))
        .unwrap_or_default()
}

/// When a day begins here. Some clocks skip the first hour when summer comes.
fn start_of(day: NaiveDate) -> Option<i64> {
    (0..3).find_map(|hour| {
        let start = day.and_hms_opt(hour, 0, 0)?.and_local_timezone(Local);

        start.earliest().map(|start| start.timestamp())
    })
}

fn history_page_limit(limit: usize) -> Result<i64> {
    anyhow::ensure!(
        (1..=MAX_HISTORY_PAGE_SIZE).contains(&limit),
        "history page size must be between 1 and {MAX_HISTORY_PAGE_SIZE}"
    );

    i64::try_from(limit).context("history page size is too large")
}

fn read_history_page(
    connection: &Connection,
    sql: &str,
    parameters: impl rusqlite::Params,
    limit: usize,
) -> Result<Vec<HistoryEntry>> {
    let mut statement = connection
        .prepare(sql)
        .or_locked("failed to prepare history page query")?;
    let rows = statement
        .query_map(parameters, history_entry_from_row)
        .or_locked("failed to query upload history")?;
    let mut entries = Vec::with_capacity(limit);

    for row in rows {
        entries.push(row.or_locked("failed to decode upload history")?);
    }

    Ok(entries)
}

fn history_order(sort: HistorySort) -> &'static str {
    match (sort.column, sort.direction) {
        (HistorySortColumn::Filename, SortDirection::Ascending) => {
            "original_name COLLATE NOCASE ASC, id ASC"
        }

        (HistorySortColumn::Filename, SortDirection::Descending) => {
            "original_name COLLATE NOCASE DESC, id DESC"
        }

        (HistorySortColumn::CreatedAt, SortDirection::Ascending) => "created_at ASC, id ASC",

        (HistorySortColumn::CreatedAt, SortDirection::Descending) => "created_at DESC, id DESC",

        (HistorySortColumn::Size, SortDirection::Ascending) => "size_bytes ASC, id ASC",

        (HistorySortColumn::Size, SortDirection::Descending) => "size_bytes DESC, id DESC",

        (HistorySortColumn::ExpiresAt, SortDirection::Ascending) => {
            "(link_ends_at IS NULL) ASC, link_ends_at ASC, id ASC"
        }

        (HistorySortColumn::ExpiresAt, SortDirection::Descending) => {
            "(link_ends_at IS NULL) ASC, link_ends_at DESC, id DESC"
        }
    }
}

fn history_entry_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: row.get(0)?,
        created_at: row.get(1)?,
        filename: row.get(2)?,
        size_bytes: row.get(3)?,
        link: row.get(4)?,
        delete_url: row.get(5)?,
        expires_at: row.get(6)?,
        local_path: row.get(7)?,
        uploaded_at: row.get(8)?,
    })
}

fn open_folder_of(path: &Path) -> IoResult<Dir> {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    Dir::open_ambient_dir(folder, ambient_authority())
}

impl Storage for PlatformStorage {
    fn read(&self, name: &str) -> IoResult<Option<Vec<u8>>> {
        self.read_setting(name).map_err(sqlite_io_error)
    }

    fn write(&self, name: &str, contents: &[u8]) -> IoResult<()> {
        self.write_setting(name, contents).map_err(sqlite_io_error)
    }

    fn update(
        &self,
        name: &str,
        change: impl FnOnce(Option<Vec<u8>>) -> Result<Vec<u8>>,
    ) -> Result<()> {
        self.update_setting(name, change)
    }
}

impl std::fmt::Debug for PlatformStorage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlatformStorage")
            .finish_non_exhaustive()
    }
}

/// The kind says what stands in the way, so a user can be told.
fn sqlite_io_error(error: rusqlite::Error) -> IoError {
    use rusqlite::ErrorCode;

    let kind = match error.sqlite_error_code() {
        Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied | ErrorCode::CannotOpen) => {
            ErrorKind::PermissionDenied
        }

        Some(ErrorCode::DiskFull) => ErrorKind::StorageFull,

        _ if is_lock(&error) => ErrorKind::ResourceBusy,

        _ => ErrorKind::Other,
    };

    IoError::new(kind, error)
}

/// Return the default user-visible directory for retained captures.
///
/// # Errors
///
/// Returns an error when nobody is known whose home this could be.
pub fn default_capture_directory() -> Result<PathBuf> {
    let directories = UserDirs::new().context("could not find the home directory")?;

    Ok(capture_directory_in(
        directories.picture_dir(),
        directories.home_dir(),
    ))
}

/// Not every Linux desktop has set up a folder for pictures. Captures never go to a hidden one.
fn capture_directory_in(pictures: Option<&Path>, home: &Path) -> PathBuf {
    pictures
        .map_or_else(|| home.join("Pictures"), Path::to_path_buf)
        .join("ShareR")
}

/// Return whether a configured capture root must be replaced with the platform default.
#[must_use]
pub fn capture_directory_needs_default(configured: &str) -> bool {
    let configured = configured.trim();

    configured.is_empty() || !Path::new(configured).is_absolute()
}

/// Resolve an empty or relative capture-directory setting to the platform default.
///
/// # Errors
///
/// Returns an error when a default directory is required but unavailable.
pub fn capture_directory_or_default(configured: &str) -> Result<PathBuf> {
    if capture_directory_needs_default(configured) {
        default_capture_directory()
    } else {
        Ok(PathBuf::from(configured.trim()))
    }
}

/// Return the year-month folder used for a newly generated capture.
#[must_use]
pub fn monthly_capture_directory(root: &Path) -> PathBuf {
    root.join(chrono::Local::now().format("%Y-%m").to_string())
}

/// Create the configured local capture directory when it does not exist.
///
/// # Errors
///
/// Returns an error when the directory cannot be created.
pub fn ensure_capture_directory(path: &Path) -> Result<()> {
    Dir::create_ambient_dir_all(path, ambient_authority())
        .with_context(|| format!("failed to create {}", path.display()))
}

/// Look for the file of a saved capture.
///
/// Only a folder that can be opened proves that a file is not in it.
#[must_use]
pub fn look_for_local_file(path: &Path) -> LocalFile {
    let Some(filename) = path.file_name() else {
        return LocalFile::Missing;
    };
    let Ok(folder) = open_folder_of(path) else {
        return LocalFile::Unreachable;
    };

    match folder.metadata(filename) {
        Ok(metadata) if metadata.is_file() => LocalFile::Present,
        // Something else has taken the name of the capture.
        Ok(_) => LocalFile::Missing,
        Err(error) if error.kind() == ErrorKind::NotFound => LocalFile::Missing,
        Err(_) => LocalFile::Unreachable,
    }
}

/// Create the folder of a profile, which only its owner may look into.
///
/// A folder that exists already keeps its permissions.
///
/// # Errors
///
/// Returns an error when the folder cannot be created.
pub fn create_profile_directory(path: &Path) -> IoResult<()> {
    let mut builder = std::fs::DirBuilder::new();

    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;

        builder.mode(0o700);
    }

    builder.create(path)
}

/// Make sure that nobody else can ever read the database.
///
/// `SQLite` would create it for everybody, and it holds secrets from its first moment on.
/// The files that `SQLite` puts beside it get the same permissions.
#[cfg(unix)]
fn protect_database(profile: &Path) -> IoResult<()> {
    let directory = Dir::open_ambient_dir(profile, ambient_authority())?;
    let mut options = OpenOptions::new();

    options.write(true).create_new(true).mode(0o600);

    match directory.open_with(DATABASE_FILE, &options) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            directory.set_permissions(DATABASE_FILE, Permissions::from_mode(0o600))
        }

        created => created.map(drop),
    }
}

#[cfg(test)]
mod tests {
    use std::{io::ErrorKind, path::Path, time::Duration};

    use anyhow::Context as _;
    use directories::ProjectDirs;

    use super::{
        LocalFile, PlatformStorage, Storage as _, capture_directory_in,
        capture_directory_needs_default, capture_directory_or_default, chosen_directory,
        default_capture_directory, look_for_local_file, place_of_large_files,
    };
    use crate::history::HistoryEntry;

    #[test]
    fn only_a_chosen_directory_holds_settings_and_large_files() {
        let settings = |chosen: Option<&str>| {
            chosen_directory(chosen.map(Into::into), ProjectDirs::config_dir).unwrap()
        };
        let large = |chosen: Option<&str>| {
            chosen_directory(chosen.map(Into::into), place_of_large_files).unwrap()
        };

        assert_eq!(settings(Some("stick")), Path::new("stick"));
        assert_eq!(large(Some("stick")), Path::new("stick"));
        assert_eq!(large(Some("")), large(None));
        // Everywhere else the lock of the settings has to cover both.
        assert_eq!(settings(None) == large(None), !cfg!(windows));
    }

    #[test]
    fn relative_capture_directories_fall_back_to_the_user_pictures_folder() {
        assert!(capture_directory_needs_default(""));
        assert!(capture_directory_needs_default("."));
        assert!(capture_directory_needs_default("captures"));
        assert!(!capture_directory_needs_default(
            std::env::temp_dir().to_string_lossy().as_ref()
        ));
    }

    #[test]
    fn captures_never_go_to_a_hidden_folder() {
        let home = Path::new("/home/someone");
        let directory =
            |pictures: Option<&str>| capture_directory_in(pictures.map(Path::new), home);

        assert_eq!(
            directory(Some("/home/someone/Bilder")),
            Path::new("/home/someone/Bilder/ShareR")
        );
        assert_eq!(directory(None), Path::new("/home/someone/Pictures/ShareR"));
    }

    #[test]
    fn an_empty_capture_directory_resolves_to_the_platform_default() {
        assert_eq!(
            capture_directory_or_default("  ").unwrap(),
            default_capture_directory().unwrap()
        );

        let explicit = std::env::temp_dir().join("sharer-explicit-captures");

        assert_eq!(
            capture_directory_or_default(explicit.to_string_lossy().as_ref()).unwrap(),
            explicit
        );
    }

    #[test]
    fn only_a_folder_that_can_be_opened_proves_that_a_file_is_gone() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("2026-12");
        let away = directory.path().join("unplugged");
        let file = folder.join("capture.png");

        assert_eq!(look_for_local_file(&file), LocalFile::Unreachable);
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(look_for_local_file(&file), LocalFile::Missing);
        std::fs::write(&file, b"capture").unwrap();
        assert_eq!(look_for_local_file(&file), LocalFile::Present);

        std::fs::rename(&folder, &away).unwrap();
        assert_eq!(look_for_local_file(&file), LocalFile::Unreachable);
        std::fs::rename(&away, &folder).unwrap();
        assert_eq!(look_for_local_file(&file), LocalFile::Present);

        // A file cannot hold another one, and a folder is no capture.
        assert_eq!(
            look_for_local_file(&file.join("inside.png")),
            LocalFile::Unreachable
        );
        assert_eq!(look_for_local_file(&folder), LocalFile::Missing);
    }

    #[test]
    fn a_deleted_file_leaves_only_records_that_know_an_upload() {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let [deleted, kept] = ["deleted.png", "kept.png"].map(|name| directory.path().join(name));
        let of = |path| HistoryEntry::local("capture.png".to_owned(), 1, path);
        let link = "https://files.example/a".to_owned();
        let records = [
            of(&deleted),
            HistoryEntry {
                link: link.clone(),
                ..of(&deleted)
            },
            of(&deleted),
            HistoryEntry {
                delete_url: link,
                ..of(&deleted)
            },
            // The host has not told whether it took the file.
            HistoryEntry {
                uploaded_at: 1,
                ..of(&deleted)
            },
            of(&kept),
        ];
        let ids = records
            .each_ref()
            .map(|entry| storage.insert_history(entry).unwrap());
        let removed = storage
            .forget_deleted_file(&deleted.to_string_lossy())
            .unwrap();

        assert_eq!(removed, [ids[0], ids[2]]);

        for (id, before) in ids.into_iter().zip(records) {
            let expected = (!removed.contains(&id)).then(|| HistoryEntry {
                id,
                local_path: if before.local_path == kept.to_string_lossy() {
                    before.local_path.clone()
                } else {
                    String::new()
                },
                ..before
            });

            assert_eq!(storage.history_entry(id).unwrap(), expected);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_new_profile_belongs_to_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let profile = directory.path().join("config").join("sharer");
        let database = profile.join(super::DATABASE_FILE);
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;

        super::create_profile_directory(&profile).unwrap();
        super::protect_database(&profile).unwrap();
        // This is what stands there before SQLite writes the first byte.
        assert_eq!(mode(&profile), 0o700);
        assert_eq!(mode(&database), 0o600);
        drop(PlatformStorage::open_in(&profile).unwrap());
        assert_eq!(mode(&database), 0o600);

        // An older version has left the file open to everybody.
        std::fs::set_permissions(&database, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(PlatformStorage::open_in(&profile).unwrap());
        assert_eq!(mode(&database), 0o600);
    }

    #[test]
    fn nobody_else_writes_while_a_setting_is_updated() {
        let directory = tempfile::tempdir().unwrap();
        let [storage, other] =
            [(); 2].map(|()| PlatformStorage::open_in(directory.path()).unwrap());

        other.set_lock_wait_timeout(Duration::ZERO).unwrap();
        storage.write("choice", b"first").unwrap();
        storage
            .update("choice", |stored| {
                assert_eq!(stored.unwrap(), b"first");
                assert_eq!(
                    other.write("choice", b"lost").unwrap_err().kind(),
                    ErrorKind::ResourceBusy
                );

                Ok(b"second".to_vec())
            })
            .unwrap();
        assert_eq!(other.read("choice").unwrap().unwrap(), b"second");

        storage
            .update("choice", |_| anyhow::bail!("no idea"))
            .unwrap_err();
        // The lock is gone, and nothing has changed.
        other.write("other", b"third").unwrap();
        assert_eq!(storage.read("choice").unwrap().unwrap(), b"second");
    }

    #[test]
    fn a_locked_database_is_explained_without_its_own_words() {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let other =
            rusqlite::Connection::open(directory.path().join(super::DATABASE_FILE)).unwrap();

        storage.set_lock_wait_timeout(Duration::ZERO).unwrap();
        other.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let error = storage
            .history_counts("")
            .context("Could not load history")
            .unwrap_err();

        assert_eq!(
            format!("{error:#}"),
            "Could not load history: another program is using the ShareR database"
        );
        other.execute_batch("COMMIT").unwrap();
        storage.history_counts("").unwrap();
    }
}
