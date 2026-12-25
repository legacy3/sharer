//! Recognizes a damaged database, and moves it out of the way without losing it.

use std::{error::Error, io::Error as IoError, path::Path};

use anyhow::{Context as _, Result};
use cap_std::{ambient_authority, fs::Dir};
use rusqlite::ErrorCode;

use super::DATABASE_FILE;

/// What `SQLite` keeps beside a database. It belongs to the damaged file, not to a new one.
const COMPANIONS: [&str; 3] = ["-journal", "-wal", "-shm"];

const MOST_DAMAGED: u32 = 1_000;

/// Whether the file itself is damaged, so that trying again never helps.
#[must_use]
pub fn is_damaged(error: &(dyn Error + 'static)) -> bool {
    std::iter::successors(Some(error), |&error| error.source()).any(|cause| {
        let error = cause
            .downcast_ref::<rusqlite::Error>()
            .or_else(|| cause.downcast_ref::<IoError>()?.get_ref()?.downcast_ref());

        matches!(
            error.and_then(rusqlite::Error::sqlite_error_code),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
        )
    })
}

/// Give the database of a profile another name, and return that name.
///
/// The next start finds none and creates an empty one.
///
/// # Errors
///
/// Returns an error when the folder does not allow it.
pub fn set_aside(profile: &Path) -> Result<String> {
    let directory = Dir::open_ambient_dir(profile, ambient_authority())
        .context("failed to open the folder of the ShareR database")?;
    let name = (1..=MOST_DAMAGED)
        .map(|number| format!("sharer-damaged-{number}.sqlite3"))
        .find(|name| !directory.exists(name))
        .context("the folder is full of damaged databases")?;

    // A repair may need them, and beside a new database they would damage that as well.
    for companion in COMPANIONS {
        let current = format!("{DATABASE_FILE}{companion}");

        if directory.exists(&current) {
            directory
                .rename(&current, &directory, format!("{name}{companion}"))
                .with_context(|| format!("failed to rename {current}"))?;
        }
    }

    directory
        .rename(DATABASE_FILE, &directory, &name)
        .with_context(|| format!("failed to rename {DATABASE_FILE}"))?;

    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{PlatformStorage, Storage as _};

    #[test]
    fn a_damaged_database_is_recognized_and_kept_under_another_name() {
        let profile = tempfile::tempdir().unwrap();
        let at = |name: &str| profile.path().join(name);

        for name in ["sharer-damaged-1.sqlite3", "sharer-damaged-2.sqlite3"] {
            std::fs::write(at(DATABASE_FILE), b"This was a database once.").unwrap();

            let error = PlatformStorage::open_in(profile.path()).unwrap_err();

            assert!(is_damaged(error.as_ref()), "{error:#}");
            std::fs::write(at("sharer.sqlite3-journal"), b"remains").unwrap();
            assert_eq!(set_aside(profile.path()).unwrap(), name);
            assert_eq!(
                std::fs::read(at(name)).unwrap(),
                b"This was a database once."
            );
            assert!(at(&format!("{name}-journal")).exists());
            assert!(!at("sharer.sqlite3-journal").exists());

            let storage = PlatformStorage::open_in(profile.path()).unwrap();

            assert_eq!(storage.read("application").unwrap(), None);
        }
    }

    #[test]
    fn damage_that_only_reading_a_setting_finds_is_recognized_too() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join(DATABASE_FILE);
        let storage = PlatformStorage::open_in(profile.path()).unwrap();

        storage.write("application", &vec![b'x'; 40_000]).unwrap();
        drop(storage);

        // Everything after the first page, which holds the description of the tables.
        let mut contents = std::fs::read(&path).unwrap();

        contents[4_096..].fill(0xff);
        std::fs::write(&path, contents).unwrap();

        let error = PlatformStorage::open_in(profile.path())
            .and_then(|storage| Ok(storage.read("application")?))
            .unwrap_err();

        assert!(is_damaged(error.as_ref()), "{error:#}");
    }

    #[test]
    fn other_troubles_are_not_taken_for_damage() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");

        std::fs::write(&file, b"no folder").unwrap();
        let error = PlatformStorage::open_in(&file.join("profile")).unwrap_err();

        assert!(!is_damaged(error.as_ref()), "{error:#}");
    }
}
