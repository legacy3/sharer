//! The tables of a profile, and what databases of older versions need.

use std::{path::Path, time::UNIX_EPOCH};

use anyhow::Result;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::{HISTORY_COLUMNS, OrLocked as _, open_folder_of, read_history_page};

/// Stored as `user_version`. Tables, columns, indexes, and dates are complete.
const COMPLETE: i64 = 1;
/// The file has no remains of records that an older version removed.
const SWEPT: i64 = 2;
/// Records have the names of their files here, and not those of the hosts.
const NAMED: i64 = 3;
/// Records whose dates are missing.
///
/// A zero is an end that nobody has looked for, and NULL one that the host did not name.
/// An older version that is used again writes such records.
const UNFINISHED: &str = "(link_ends_at = 0 OR (link <> '' AND uploaded_at = 0))";

/// Create the tables, or bring those of an older version up to date.
///
/// Two processes can start at once after an update, so everything happens in one transaction.
/// The second process waits for the first, and finds nothing left to do.
pub(super) fn prepare(connection: &mut Connection) -> Result<()> {
    if version(connection)? < COMPLETE || has_unfinished_records(connection)? {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .or_locked("failed to start the migration of the ShareR database")?;

        migrate(&transaction)?;
        transaction
            .commit()
            .or_locked("failed to complete the migration of the ShareR database")?;
    }

    if version(connection)? < SWEPT {
        // A database in use or a full disk refuses this. The next start tries it again.
        let _ = connection.execute_batch(&format!("VACUUM; PRAGMA user_version = {SWEPT};"));
    }

    if version(connection)? == SWEPT {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .or_locked("failed to start the migration of the ShareR database")?;

        name_after_files(&transaction)?;
        set_version(&transaction, NAMED)?;
        transaction
            .commit()
            .or_locked("failed to complete the migration of the ShareR database")?;
    }

    Ok(())
}

fn migrate(transaction: &Transaction<'_>) -> Result<()> {
    let is_new = !has_tables(transaction)?;
    let before = version(transaction)?;

    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                 key TEXT PRIMARY KEY NOT NULL,
                 value BLOB NOT NULL
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS upload_history (
                 id INTEGER PRIMARY KEY,
                 created_at INTEGER NOT NULL DEFAULT 0,
                 original_name TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
                 link TEXT NOT NULL,
                 delete_url TEXT NOT NULL,
                 expires_at TEXT NOT NULL,
                 local_path TEXT NOT NULL DEFAULT '',
                 uploaded_at INTEGER NOT NULL DEFAULT 0,
                 link_ends_at INTEGER DEFAULT 0
             );",
        )
        .or_locked("failed to initialize the ShareR database")?;
    add_missing_history_columns(transaction)?;
    transaction
        .execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS history_filename
                 ON upload_history (original_name COLLATE NOCASE, id);
             CREATE INDEX IF NOT EXISTS history_created_at
                 ON upload_history (created_at, id);
             CREATE INDEX IF NOT EXISTS history_size
                 ON upload_history (size_bytes, id);
             DROP INDEX IF EXISTS history_expiration_ascending;
             DROP INDEX IF EXISTS history_expiration_descending;
             CREATE INDEX IF NOT EXISTS history_link_end_ascending
                 ON upload_history ((link_ends_at IS NULL) ASC, link_ends_at ASC, id ASC);
             CREATE INDEX IF NOT EXISTS history_link_end_descending
                 ON upload_history ((link_ends_at IS NULL) ASC, link_ends_at DESC, id DESC);
             CREATE INDEX IF NOT EXISTS history_unfinished
                 ON upload_history (id) WHERE {UNFINISHED};",
        ))
        .or_locked("failed to index capture history")?;
    backfill_creation_dates(transaction)?;
    backfill_link_ends(transaction)?;

    let after = if is_new { NAMED } else { before.max(COMPLETE) };

    set_version(transaction, after)
}

fn set_version(transaction: &Transaction<'_>, version: i64) -> Result<()> {
    transaction
        .pragma_update(None, "user_version", version)
        .or_locked("failed to mark the ShareR database as complete")
}

fn version(connection: &Connection) -> Result<i64> {
    connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .or_locked("failed to read the version of the ShareR database")
}

fn has_tables(connection: &Connection) -> Result<bool> {
    connection
        .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master)", [], |row| {
            row.get(0)
        })
        .or_locked("failed to inspect the ShareR database")
}

fn has_unfinished_records(connection: &Connection) -> Result<bool> {
    connection
        .query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM upload_history WHERE {UNFINISHED})"),
            [],
            |row| row.get(0),
        )
        .or_locked("failed to inspect the capture history")
}

/// Databases of older versions lack some columns.
fn add_missing_history_columns(transaction: &Transaction<'_>) -> Result<()> {
    let mut statement = transaction
        .prepare("PRAGMA table_info(upload_history)")
        .or_locked("failed to inspect upload history schema")?;
    let existing = statement
        .query_map([], |row| row.get::<_, String>(1))
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .or_locked("failed to read upload history schema")?;

    for (column, declaration) in [
        ("local_path", "TEXT NOT NULL DEFAULT ''"),
        ("created_at", "INTEGER NOT NULL DEFAULT 0"),
        ("uploaded_at", "INTEGER NOT NULL DEFAULT 0"),
        ("link_ends_at", "INTEGER DEFAULT 0"),
    ] {
        if !existing.iter().any(|name| name == column) {
            transaction
                .execute(
                    &format!("ALTER TABLE upload_history ADD COLUMN {column} {declaration}"),
                    [],
                )
                .or_locked("failed to add a column to the upload history")?;
        }
    }

    Ok(())
}

fn backfill_creation_dates(transaction: &Transaction<'_>) -> Result<()> {
    let candidates = read_history_page(
        transaction,
        &format!(
            "SELECT {HISTORY_COLUMNS} FROM upload_history
             WHERE created_at = 0 AND local_path <> ''"
        ),
        [],
        0,
    )?;

    for entry in candidates {
        let Some(created_at) = file_timestamp(Path::new(&entry.local_path)) else {
            continue;
        };

        transaction
            .execute(
                "UPDATE upload_history SET created_at = ?1 WHERE id = ?2",
                params![created_at, entry.id],
            )
            .or_locked("failed to backfill a local capture date")?;
    }

    Ok(())
}

/// Learn when the links end in records that were written without that moment.
///
/// A host names the end in words or as a date, so the text cannot be compared.
/// It counts from the upload, whose moment older versions have not stored.
/// The link cannot be newer than this migration, and without a moment it would never end.
fn backfill_link_ends(transaction: &Transaction<'_>) -> Result<()> {
    let candidates = read_history_page(
        transaction,
        &format!("SELECT {HISTORY_COLUMNS} FROM upload_history WHERE {UNFINISHED}"),
        [],
        0,
    )?;
    let now = chrono::Utc::now().timestamp();

    for mut entry in candidates {
        if !entry.link.is_empty() && entry.uploaded_at == 0 {
            entry.uploaded_at = now;
        }

        transaction
            .execute(
                "UPDATE upload_history SET uploaded_at = ?1, link_ends_at = ?2 WHERE id = ?3",
                params![entry.uploaded_at, entry.link_ends_at(), entry.id],
            )
            .or_locked("failed to store the end of a link")?;
    }

    Ok(())
}

/// Give the records of files the names that these files have here.
///
/// Older versions have stored the name that the host answered with.
/// A server may call all captures the same, and a question must name the right file.
fn name_after_files(transaction: &Transaction<'_>) -> Result<()> {
    let candidates = read_history_page(
        transaction,
        &format!("SELECT {HISTORY_COLUMNS} FROM upload_history WHERE local_path <> ''"),
        [],
        0,
    )?;

    for entry in candidates {
        let Some(name) = Path::new(&entry.local_path).file_name() else {
            continue;
        };
        let name = name.to_string_lossy();

        if name == entry.filename {
            continue;
        }

        transaction
            .execute(
                "UPDATE upload_history SET original_name = ?1 WHERE id = ?2",
                params![name, entry.id],
            )
            .or_locked("failed to store the name of a local capture")?;
    }

    Ok(())
}

fn file_timestamp(path: &Path) -> Option<i64> {
    let metadata = open_folder_of(path)
        .ok()?
        .metadata(path.file_name()?)
        .ok()?;

    if !metadata.is_file() {
        return None;
    }

    let timestamp = metadata.created().or_else(|_| metadata.modified()).ok()?;
    let seconds = timestamp
        .into_std()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();

    i64::try_from(seconds).ok()
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use rusqlite::Connection;

    use super::{NAMED, version};
    use crate::{
        history::HistoryEntry,
        storage::{DATABASE_FILE, PlatformStorage},
    };

    const LINK: &str = "https://files.example/old.png";
    const DELETION_LINK: &str = "https://files.example/delete/private-token";

    /// A database as version 0.1.3 has left it, with these texts about the end of a link.
    fn old_database(directory: &std::path::Path, ends: &[&str]) -> Connection {
        let connection = Connection::open(directory.join(DATABASE_FILE)).unwrap();

        connection
            .execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value BLOB NOT NULL)
                     WITHOUT ROWID;
                 CREATE TABLE upload_history (
                     id INTEGER PRIMARY KEY,
                     created_at INTEGER NOT NULL DEFAULT 0,
                     original_name TEXT NOT NULL,
                     size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
                     link TEXT NOT NULL,
                     delete_url TEXT NOT NULL,
                     expires_at TEXT NOT NULL,
                     local_path TEXT NOT NULL DEFAULT ''
                 );",
            )
            .unwrap();

        for expires_at in ends {
            insert_as_before(&connection, LINK, expires_at);
        }

        connection
    }

    /// The columns that version 0.1.3 knows.
    fn insert_as_before(connection: &Connection, link: &str, expires_at: &str) {
        connection
            .execute(
                "INSERT INTO upload_history
                     (created_at, original_name, size_bytes, link, delete_url, expires_at)
                 VALUES (100, 'old.png', 7, ?1, ?2, ?3)",
                [link, DELETION_LINK, expires_at],
            )
            .unwrap();
    }

    fn records(storage: &PlatformStorage) -> Vec<HistoryEntry> {
        let mut records = storage.history_page(0, 25).unwrap();

        records.sort_by_key(|entry| entry.id);
        records
    }

    #[test]
    fn links_of_older_versions_end_at_last() {
        let directory = tempfile::tempdir().unwrap();
        let before = chrono::Utc::now().timestamp();

        drop(old_database(
            directory.path(),
            &["3 hours (host policy)", "2 years without access"],
        ));
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let [ending, lasting] = records(&storage).try_into().unwrap();

        assert!(ending.uploaded_at >= before);
        assert_eq!(
            ending.link_ends_at(),
            Some(ending.uploaded_at + 3 * 3_600),
            "it was uploaded before the update, so it has ended by then"
        );
        assert_eq!(lasting.link_ends_at(), None);
        assert_eq!(lasting.expires_at, "2 years without access");
        drop(storage);

        // Nothing is counted anew at the next start.
        let storage = PlatformStorage::open_in(directory.path()).unwrap();

        assert_eq!(records(&storage), [ending, lasting]);
    }

    #[test]
    fn records_of_an_older_version_that_was_used_again_are_finished() {
        let directory = tempfile::tempdir().unwrap();

        drop(PlatformStorage::open_in(directory.path()).unwrap());
        let connection = Connection::open(directory.path().join(DATABASE_FILE)).unwrap();

        insert_as_before(&connection, LINK, "3 hours (host policy)");
        insert_as_before(&connection, "", "");
        // It has also uploaded a capture that the newer version had saved.
        connection
            .execute_batch("UPDATE upload_history SET link_ends_at = NULL WHERE link <> ''")
            .unwrap();
        drop(connection);
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let [uploaded, local] = records(&storage).try_into().unwrap();

        assert!(uploaded.link_ends_at().is_some());
        assert_eq!(local.uploaded_at, 0);
        drop(storage);

        let connection = Connection::open(directory.path().join(DATABASE_FILE)).unwrap();

        assert!(!super::has_unfinished_records(&connection).unwrap());
    }

    #[test]
    fn records_get_the_names_of_their_files_back() {
        let directory = tempfile::tempdir().unwrap();
        let connection = old_database(directory.path(), &["soon", "soon"]);
        let file = directory.path().join("Release-checklist.png");

        connection
            .execute(
                "UPDATE upload_history SET original_name = 'x.png', local_path = ?1 WHERE id = 1",
                [file.to_str().unwrap()],
            )
            .unwrap();
        drop(connection);
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let [kept, published] = records(&storage).try_into().unwrap();

        assert_eq!(kept.filename, "Release-checklist.png");
        assert_eq!(
            published.filename, "old.png",
            "no file here has a better one"
        );
    }

    #[test]
    fn two_processes_can_open_an_old_database_at_once() {
        for _ in 0..10 {
            let directory = tempfile::tempdir().unwrap();
            let barrier = Barrier::new(2);

            drop(old_database(directory.path(), &["3 hours (host policy)"]));
            std::thread::scope(|scope| {
                let processes = [(); 2].map(|()| {
                    scope.spawn(|| {
                        barrier.wait();
                        PlatformStorage::open_in(directory.path()).map(drop)
                    })
                });

                for process in processes {
                    process.join().unwrap().unwrap();
                }
            });
        }
    }

    #[test]
    fn two_processes_can_create_a_database_at_once() {
        for _ in 0..10 {
            let directory = tempfile::tempdir().unwrap();
            let barrier = Barrier::new(2);

            std::thread::scope(|scope| {
                let processes = [(); 2].map(|()| {
                    scope.spawn(|| {
                        barrier.wait();
                        PlatformStorage::open_in(directory.path()).map(drop)
                    })
                });

                for process in processes {
                    process.join().unwrap().unwrap();
                }
            });
        }
    }

    #[test]
    fn a_removed_record_leaves_nothing_in_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join(DATABASE_FILE);
        let holds = |text: &str| {
            std::fs::read(&file)
                .unwrap()
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        };

        // One was removed by the older version, and one is removed now.
        let connection = old_database(directory.path(), &["soon"]);

        connection
            .execute_batch(
                "PRAGMA secure_delete = OFF;
                 UPDATE upload_history SET delete_url = 'https://files.example/later';",
            )
            .unwrap();
        insert_as_before(&connection, LINK, "soon");
        connection
            .execute_batch("DELETE FROM upload_history WHERE id = 2")
            .unwrap();
        drop(connection);
        assert!(holds(DELETION_LINK), "the older version has left it there");

        let storage = PlatformStorage::open_in(directory.path()).unwrap();

        assert_eq!(version(&storage.connection.borrow()).unwrap(), NAMED);
        assert!(!holds(DELETION_LINK));
        assert!(holds("https://files.example/later"));
        storage.remove_history(records(&storage)[0].id).unwrap();
        assert!(!holds("https://files.example/later"));
    }
}
