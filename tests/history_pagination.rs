use std::path::Path;

use chrono::{Days, Local, NaiveTime};
use sharer::{
    MAX_HISTORY_PAGE_SIZE,
    config::{AppConfig, CaptureNameMode},
    history::{HistoryEntry, HistoryFilter, HistorySort, HistorySortColumn, SortDirection},
    storage::{PlatformStorage, Storage as _},
};

fn entry(index: u64) -> HistoryEntry {
    HistoryEntry {
        id: 0,
        created_at: i64::try_from(index).unwrap() + 1,
        uploaded_at: 0,
        link: format!("https://files.example/{index}"),
        delete_url: format!("https://files.example/delete/{index}"),
        local_path: String::new(),
        filename: format!("capture-{index}.png"),
        size_bytes: index,
        expires_at: "2026-09-09T00:00:00Z".to_owned(),
    }
}

fn entry_count(storage: &PlatformStorage) -> u64 {
    storage.history_counts("").unwrap().of(HistoryFilter::All)
}

#[test]
fn settings_and_all_history_share_one_database() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage
        .write("application", br#"{"configured":true}"#)
        .unwrap();

    for index in 0..60 {
        storage.insert_history(&entry(index)).unwrap();
    }

    let first_page = storage.history_page(0, 25).unwrap();
    let last_page = storage.history_page(50, 25).unwrap();

    assert_eq!(entry_count(&storage), 60);
    assert_eq!(first_page.len(), 25);
    assert_eq!(first_page[0].filename, "capture-59.png");
    assert_eq!(last_page.len(), 10);
    assert_eq!(last_page[9].filename, "capture-0.png");

    let oldest_page = storage
        .history_page_sorted(
            0,
            25,
            HistorySort {
                column: HistorySortColumn::CreatedAt,
                direction: SortDirection::Ascending,
            },
        )
        .unwrap();

    assert_eq!(oldest_page[0].filename, "capture-0.png");
    assert_eq!(oldest_page[24].filename, "capture-24.png");
    assert_eq!(
        storage.read("application").unwrap().unwrap(),
        br#"{"configured":true}"#
    );
    assert!(directory.path().join("sharer.sqlite3").is_file());
}

#[test]
fn the_position_of_a_record_is_its_place_in_the_archive() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    for index in 0..30 {
        // Three records share every date, so the identity has to decide.
        storage.insert_history(&entry(index / 3)).unwrap();
    }

    let archive = storage.history_page(0, 30).unwrap();

    for (position, record) in (0..).zip(&archive) {
        assert_eq!(storage.history_position(record.id).unwrap(), Some(position));
    }

    assert_eq!(storage.history_position(1_000).unwrap(), None);
}

#[test]
fn configuration_round_trips_through_sqlite() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut expected = AppConfig {
        uploader_url: "https://uploads.example/files".to_owned(),
        upload_header_name: "Authorization".to_owned(),
        upload_header_value: "Bearer private".to_owned(),
        upload_header_endpoint: Some("https://uploads.example/files".to_owned()),
        ..AppConfig::default()
    };

    expected.behavior.force_sdr_captures = true;
    expected.privacy.remove_exif = true;

    expected.save(&storage).unwrap();

    assert_eq!(AppConfig::load(&storage).unwrap(), expected);
}

#[test]
fn legacy_private_name_setting_migrates_to_the_naming_selector() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage
        .write(
            "application",
            br#"{"private_capture_names":true,"capture_naming":{"mode":"friendly","custom_name":"screenshot"}}"#,
        )
        .unwrap();

    let config = AppConfig::load(&storage).unwrap();

    assert_eq!(config.capture_naming.mode, CaptureNameMode::Random);
    assert_eq!(config.capture_naming.custom_name, "");
    assert!(!config.privacy.private_capture_names);
}

#[test]
fn legacy_custom_header_is_bound_to_its_existing_endpoint_on_load() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage
        .write(
            "application",
            br#"{"uploader_url":"https://uploads.example:443/upload","upload_header_name":"X-Api-Key","upload_header_value":"fake-secret"}"#,
        )
        .unwrap();

    let mut config = AppConfig::load(&storage).unwrap();

    assert_eq!(
        config.upload_header_endpoint.as_deref(),
        Some("https://uploads.example/upload")
    );
    assert!(config.upload_target().validate().is_ok());

    config.uploader_url = "https://other.example/upload".to_owned();
    assert!(config.upload_target().validate().is_err());
    config.save(&storage).unwrap();
    assert!(
        AppConfig::load(&storage)
            .unwrap()
            .upload_target()
            .validate()
            .is_err()
    );
}

#[test]
fn history_can_sort_by_every_visible_data_column() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let entries = [
        HistoryEntry {
            filename: "bravo.png".to_owned(),
            created_at: 20,
            size_bytes: 300,
            expires_at: "2026-09-20T00:00:00Z".to_owned(),
            ..entry(1)
        },
        HistoryEntry {
            filename: "Alpha.png".to_owned(),
            created_at: 30,
            size_bytes: 100,
            expires_at: String::new(),
            ..entry(2)
        },
        HistoryEntry {
            filename: "charlie.png".to_owned(),
            created_at: 10,
            size_bytes: 200,
            expires_at: "2026-09-18T00:00:00Z".to_owned(),
            ..entry(3)
        },
    ];

    for entry in &entries {
        storage.insert_history(entry).unwrap();
    }

    let filenames = storage
        .history_page_sorted(
            0,
            25,
            HistorySort {
                column: HistorySortColumn::Filename,
                direction: SortDirection::Ascending,
            },
        )
        .unwrap();

    assert_eq!(filenames[0].filename, "Alpha.png");
    assert_eq!(filenames[2].filename, "charlie.png");

    let sizes = storage
        .history_page_sorted(
            0,
            25,
            HistorySort {
                column: HistorySortColumn::Size,
                direction: SortDirection::Descending,
            },
        )
        .unwrap();

    assert_eq!(sizes[0].size_bytes, 300);
    assert_eq!(sizes[2].size_bytes, 100);

    let expirations = storage
        .history_page_sorted(
            0,
            25,
            HistorySort {
                column: HistorySortColumn::ExpiresAt,
                direction: SortDirection::Ascending,
            },
        )
        .unwrap();

    assert_eq!(expirations[0].expires_at, "2026-09-18T00:00:00Z");
    assert_eq!(expirations[2].expires_at, "");
}

/// The names of all records in the order in which their links end.
fn by_link_end(storage: &PlatformStorage, direction: SortDirection) -> Vec<String> {
    let sort = HistorySort {
        column: HistorySortColumn::ExpiresAt,
        direction,
    };

    storage
        .history_page_sorted(0, 25, sort)
        .unwrap()
        .into_iter()
        .map(|entry| entry.filename)
        .collect()
}

#[test]
fn links_are_sorted_by_the_moment_they_end_and_not_by_the_words_of_the_host() {
    const UPLOADED: i64 = 1_800_000_000;
    // The moment, as text, comes after "12" and before "3".
    const TWO_HOURS_LATER: &str = "2027-01-15T12:00:00+02:00";

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    for (name, uploaded_at, expires_at) in [
        ("after half a day", UPLOADED, "12 hours (requested)"),
        ("no end", UPLOADED, "2 years without access"),
        ("after two hours", 0, TWO_HOURS_LATER),
        ("after three hours", UPLOADED, "3 hours (host policy)"),
        (
            "after one hour",
            UPLOADED - 71 * 3_600,
            "72 hours (requested)",
        ),
    ] {
        storage
            .insert_history(&HistoryEntry {
                filename: name.to_owned(),
                uploaded_at,
                expires_at: expires_at.to_owned(),
                ..entry(1)
            })
            .unwrap();
    }

    let soonest_first = [
        "after one hour",
        "after two hours",
        "after three hours",
        "after half a day",
        "no end",
    ];
    let latest_first = [
        "after half a day",
        "after three hours",
        "after two hours",
        "after one hour",
        "no end",
    ];

    assert_eq!(
        by_link_end(&storage, SortDirection::Ascending),
        soonest_first
    );
    assert_eq!(
        by_link_end(&storage, SortDirection::Descending),
        latest_first
    );

    // Older versions have not stored the moment, only the words.
    drop(storage);
    rusqlite::Connection::open(directory.path().join("sharer.sqlite3"))
        .unwrap()
        .execute_batch("UPDATE upload_history SET link_ends_at = 0")
        .unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    assert_eq!(
        by_link_end(&storage, SortDirection::Ascending),
        soonest_first
    );
}

#[test]
fn local_paths_and_history_mutations_persist() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let local_path = directory.path().join("2026-09").join("capture.png");
    let mut local = HistoryEntry::local("capture.png".to_owned(), 42, &local_path);

    local.id = storage.insert_history(&local).unwrap();

    let loaded = storage.history_page(0, 25).unwrap();

    assert_eq!(loaded[0], local);

    let uploaded = HistoryEntry {
        link: "https://files.example/a".to_owned(),
        ..local.clone()
    };
    let uploaded = storage.insert_history(&uploaded).unwrap();

    // Nothing is left of the first one without its file.
    assert_eq!(
        storage.forget_deleted_file(&local.local_path).unwrap(),
        [local.id]
    );
    let left = storage.history_page(0, 25).unwrap();

    assert_eq!(left.len(), 1);
    assert_eq!((left[0].id, left[0].local_path.as_str()), (uploaded, ""));

    storage.remove_history(uploaded).unwrap();
    assert_eq!(entry_count(&storage), 0);
}

#[test]
fn a_new_capture_takes_nothing_but_its_path_from_older_records() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let [reused, other] = ["capture.png", "other.png"].map(|name| directory.path().join(name));
    let of = |path| HistoryEntry::local("capture.png".to_owned(), 1, path);
    let uploaded = |path| HistoryEntry {
        uploaded_at: 1,
        link: "https://files.example/a".to_owned(),
        delete_url: "https://files.example/delete/a".to_owned(),
        expires_at: "3 hours (host policy)".to_owned(),
        ..of(path)
    };
    let ids = [
        of(&reused),
        uploaded(&reused),
        // The host has not told whether it took the file.
        HistoryEntry {
            uploaded_at: 1,
            ..of(&reused)
        },
        uploaded(&other),
        uploaded(Path::new("")),
    ]
    .map(|entry| storage.insert_history(&entry).unwrap());
    let stored = |id| storage.history_entry(id).unwrap().unwrap();
    let before = ids.map(stored);
    let database = rusqlite::Connection::open(directory.path().join("sharer.sqlite3")).unwrap();

    database
        .execute_batch(
            "CREATE TRIGGER refuse_entry BEFORE INSERT ON upload_history
             BEGIN SELECT RAISE(ABORT, 'injected database failure'); END;",
        )
        .unwrap();
    storage.insert_new_capture(&of(&reused)).unwrap_err();
    assert_eq!(
        ids.map(stored),
        before,
        "a capture without a record takes no path"
    );
    database.execute_batch("DROP TRIGGER refuse_entry").unwrap();

    // It was only uploaded, so it has no file that could be the one of another record.
    storage
        .insert_new_capture(&uploaded(Path::new("")))
        .unwrap();
    assert_eq!(ids.map(stored), before);

    let new = storage.insert_new_capture(&of(&reused)).unwrap();

    assert_eq!(Path::new(&stored(new).local_path), reused);
    assert_eq!(
        ids.map(stored),
        before.map(|entry| HistoryEntry {
            local_path: if Path::new(&entry.local_path) == reused {
                String::new()
            } else {
                entry.local_path
            },
            ..entry
        })
    );

    // A second upload of the same file is another record beside the first one.
    storage.insert_history(&uploaded(&reused)).unwrap();
    assert_eq!(Path::new(&stored(new).local_path), reused);
}

/// The first file was taken away during its upload, and the next capture has got its name.
#[test]
fn a_finished_upload_gets_its_links_but_not_the_file_of_a_newer_capture() {
    for [is_original_removed, is_newer_removed] in
        [[false, false], [true, false], [false, true], [true, true]]
    {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let path = directory.path().join("capture.png");
        let mut original = HistoryEntry::local("capture.png".to_owned(), 1, &path);

        original.id = storage.insert_new_capture(&original).unwrap();
        let newer = storage
            .insert_new_capture(&HistoryEntry::local("capture.png".to_owned(), 2, &path))
            .unwrap();

        if is_original_removed {
            storage.remove_history(original.id).unwrap();
        }

        if is_newer_removed {
            storage.remove_history(newer).unwrap();
        }

        let mut uploaded = HistoryEntry {
            uploaded_at: 1,
            link: "https://files.example/a".to_owned(),
            delete_url: "https://files.example/delete/a".to_owned(),
            ..original.clone()
        };
        let expected = HistoryEntry {
            local_path: String::new(),
            ..uploaded.clone()
        };

        storage
            .complete_history_upload(&original, &mut uploaded)
            .unwrap();
        assert_eq!(
            uploaded,
            HistoryEntry {
                id: uploaded.id,
                ..expected
            }
        );
        assert!(is_original_removed || uploaded.id == original.id);
        assert_eq!(
            storage.history_entry(uploaded.id).unwrap(),
            Some(uploaded.clone())
        );

        if !is_newer_removed {
            let newer = storage.history_entry(newer).unwrap().unwrap();

            assert_eq!(Path::new(&newer.local_path), path);
        }
    }
}

/// `SQLite` gives the number of a removed record to the next one, here with the same path.
#[test]
fn an_entry_keeps_its_number_and_its_file_only_with_its_own_record() {
    for (is_removed, has_newer) in [(false, false), (true, false), (false, true), (true, true)] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let path = directory.path().join("capture.png");
        let mut entry = HistoryEntry {
            link: "https://files.example/a".to_owned(),
            ..HistoryEntry::local("capture.png".to_owned(), 1, &path)
        };

        entry.id = storage.insert_new_capture(&entry).unwrap();
        let recorded = entry.clone();

        if is_removed {
            storage.remove_history(entry.id).unwrap();
        }

        if has_newer {
            let newer = HistoryEntry::local("capture.png".to_owned(), 2, &path);
            let id = storage.insert_new_capture(&newer).unwrap();

            assert_eq!(id == entry.id, is_removed);
        }

        storage.follow_record(&mut entry).unwrap();
        assert_eq!(
            entry,
            HistoryEntry {
                id: if is_removed { 0 } else { recorded.id },
                local_path: if is_removed || has_newer {
                    String::new()
                } else {
                    recorded.local_path.clone()
                },
                ..recorded
            }
        );
    }
}

/// The database was locked at first, so nothing knows them in the order in which they were made.
#[test]
fn only_the_newest_of_several_captures_with_one_name_gets_the_file_however_late_they_are_recorded()
{
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let path = directory.path().join("capture.png");

        for moment in order {
            let original = HistoryEntry {
                created_at: 100 + moment,
                ..HistoryEntry::local("capture.png".to_owned(), 1, &path)
            };
            let mut uploaded = HistoryEntry {
                created_at: 200,
                uploaded_at: 200,
                link: format!("https://files.example/{moment}"),
                ..original.clone()
            };

            storage
                .complete_history_upload(&original, &mut uploaded)
                .unwrap();
            assert_eq!(uploaded.created_at, original.created_at);
            assert_eq!(storage.history_entry(uploaded.id).unwrap(), Some(uploaded));
        }

        let mut records = storage.history_page(0, 25).unwrap();

        records.retain(|record| !record.local_path.is_empty());
        assert_eq!(records.len(), 1, "{order:?}");
        assert_eq!(records[0].link, "https://files.example/2", "{order:?}");
    }
}

/// The older one gets a second link while the newer one has no record yet.
#[test]
fn a_second_link_does_not_make_a_capture_newer_than_the_next_one() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let path = directory.path().join("capture.png");
    let capture = |created_at| HistoryEntry {
        created_at,
        ..HistoryEntry::local("capture.png".to_owned(), 1, &path)
    };
    let uploaded = |original: &HistoryEntry, uploaded_at| HistoryEntry {
        created_at: uploaded_at,
        uploaded_at,
        link: format!("https://files.example/{uploaded_at}"),
        ..original.clone()
    };
    let mut first = uploaded(&capture(100), 100);

    first.id = storage.insert_new_capture(&first).unwrap();
    let mut second = uploaded(&first, 160);

    storage
        .complete_history_upload(&first, &mut second)
        .unwrap();
    assert_eq!((second.created_at, second.uploaded_at), (100, 160));
    assert_eq!(second.local_path, first.local_path);

    let newer = capture(150);
    let mut late = uploaded(&newer, 170);

    storage.complete_history_upload(&newer, &mut late).unwrap();
    let mut records = storage.history_page(0, 25).unwrap();

    assert_eq!(records.len(), 3);
    records.retain(|record| !record.local_path.is_empty());
    assert_eq!(records, [late]);
}

#[test]
fn existing_upload_history_schema_gains_capture_columns() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sharer.sqlite3");
    let connection = rusqlite::Connection::open(database).unwrap();

    connection
        .execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value BLOB NOT NULL) WITHOUT ROWID;
             CREATE TABLE upload_history (
                 id INTEGER PRIMARY KEY,
                 original_name TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL,
                 link TEXT NOT NULL,
                 delete_url TEXT NOT NULL,
                 expires_at TEXT NOT NULL
             );
             INSERT INTO upload_history
                 (original_name, size_bytes, link, delete_url, expires_at)
             VALUES ('old.png', 7, 'https://example.test/old', '', 'managed');",
        )
        .unwrap();
    drop(connection);

    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let entry = storage.history_page(0, 25).unwrap().remove(0);

    assert_eq!(entry.filename, "old.png");
    assert_eq!(entry.local_path, "");
    assert_eq!(entry.created_at, 0);
}

#[test]
fn legacy_local_history_uses_the_file_timestamp() {
    let directory = tempfile::tempdir().unwrap();
    let local_file = directory.path().join("legacy.png");

    std::fs::write(&local_file, b"png").unwrap();
    let database = directory.path().join("sharer.sqlite3");
    let connection = rusqlite::Connection::open(database).unwrap();

    connection
        .execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value BLOB NOT NULL) WITHOUT ROWID;
             CREATE TABLE upload_history (
                 id INTEGER PRIMARY KEY,
                 original_name TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL,
                 link TEXT NOT NULL,
                 delete_url TEXT NOT NULL,
                 expires_at TEXT NOT NULL,
                 local_path TEXT NOT NULL DEFAULT ''
             );",
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO upload_history
             (original_name, size_bytes, link, delete_url, expires_at, local_path)
             VALUES ('legacy.png', 3, '', '', '', ?1)",
            [local_file.to_string_lossy().as_ref()],
        )
        .unwrap();
    drop(connection);

    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let migrated = storage.history_page(0, 25).unwrap().remove(0);

    assert!(migrated.created_at > 0);
    assert_eq!(migrated.uploaded_at, 0);
}

#[test]
fn history_search_combines_visible_fields_with_upload_filters() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let entries = [
        HistoryEntry {
            filename: "Review notes.png".to_owned(),
            link: String::new(),
            local_path: "/captures/notes.png".to_owned(),
            ..entry(1)
        },
        HistoryEntry {
            filename: "remote.png".to_owned(),
            link: "https://files.example/REVIEW/remote".to_owned(),
            ..entry(2)
        },
        HistoryEntry {
            filename: "path.png".to_owned(),
            local_path: "/captures/reView/path.png".to_owned(),
            ..entry(3)
        },
        HistoryEntry {
            filename: "Review missing local file.png".to_owned(),
            link: String::new(),
            ..entry(4)
        },
        entry(5),
    ];

    for item in &entries {
        storage.insert_history(item).unwrap();
    }

    for (filter, indices) in [
        (HistoryFilter::All, vec![3, 2, 1, 0]),
        (HistoryFilter::LocalOnly, vec![3, 0]),
        (HistoryFilter::Uploaded, vec![2, 1]),
    ] {
        let matches = storage
            .history_page_filtered(0, 25, HistorySort::default(), " \t rEvIeW \n", filter)
            .unwrap();
        let expected: Vec<_> = indices
            .into_iter()
            .map(|index| entries[index].filename.as_str())
            .collect();

        assert_eq!(
            matches
                .iter()
                .map(|item| item.filename.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            storage.history_counts(" \t rEvIeW \n").unwrap().of(filter),
            u64::try_from(expected.len()).unwrap()
        );
    }

    assert_eq!(entry_count(&storage), 5);
    assert_eq!(
        storage
            .history_counts("")
            .unwrap()
            .of(HistoryFilter::LocalOnly),
        2
    );
    assert_eq!(
        storage
            .history_counts("")
            .unwrap()
            .of(HistoryFilter::Uploaded),
        3
    );
}

#[test]
fn history_search_treats_sql_wildcards_and_quotes_as_literal_text() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let filename = "100%_D'Angelo\\capture.png";

    for name in [filename, "100percentXDangelo.png"] {
        storage
            .insert_history(&HistoryEntry {
                filename: name.to_owned(),
                ..entry(1)
            })
            .unwrap();
    }

    for query in ["%", "_", "'", "\\", "100%_d'angelo"] {
        let matches = storage
            .history_page_filtered(0, 25, HistorySort::default(), query, HistoryFilter::All)
            .unwrap();

        assert_eq!(matches.len(), 1, "query: {query}");
        assert_eq!(matches[0].filename, filename);
        assert_eq!(
            storage
                .history_counts(query)
                .unwrap()
                .of(HistoryFilter::All),
            1
        );
    }

    let injection = "x' OR 1=1 --";

    assert_eq!(
        storage
            .history_page_filtered(0, 25, HistorySort::default(), injection, HistoryFilter::All)
            .unwrap(),
        Vec::new()
    );
    assert_eq!(
        storage
            .history_counts(injection)
            .unwrap()
            .of(HistoryFilter::All),
        0
    );
    assert_eq!(entry_count(&storage), 2);
}

#[test]
fn history_search_finds_the_days_that_the_history_names() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let today = Local::now().date_naive();
    let midnight = |days_ago| {
        (today - Days::new(days_ago))
            .and_time(NaiveTime::MIN)
            .and_local_timezone(Local)
            .earliest()
            .unwrap()
            .timestamp()
    };

    for (created_at, name) in [
        (midnight(2), "before.png"),
        (midnight(1) - 1, "last second before.png"),
        (midnight(1), "first second.png"),
        (midnight(0) - 1, "last second.png"),
        (midnight(0), "a sketch of yesterday.png"),
        (midnight(0) + 1, "today.png"),
    ] {
        storage
            .insert_history(&HistoryEntry {
                created_at,
                filename: name.to_owned(),
                ..entry(1)
            })
            .unwrap();
    }

    let yesterday = (today - Days::new(1)).format("%A, %b %-d").to_string();

    for (query, expected) in [
        // A name that says so is found as well.
        (
            "Yesterday",
            &[
                "a sketch of yesterday.png",
                "last second.png",
                "first second.png",
            ][..],
        ),
        (&yesterday, &["last second.png", "first second.png"]),
    ] {
        let matches = storage
            .history_page_filtered(0, 25, HistorySort::default(), query, HistoryFilter::All)
            .unwrap();
        let names: Vec<_> = matches.iter().map(|item| item.filename.as_str()).collect();

        assert_eq!(names, expected, "{query}");
        assert_eq!(
            storage
                .history_counts(query)
                .unwrap()
                .of(HistoryFilter::All),
            u64::try_from(expected.len()).unwrap()
        );
    }
}

#[test]
fn history_search_does_not_match_delete_tokens_or_expiration_metadata() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage
        .insert_history(&HistoryEntry {
            delete_url: "https://files.example/delete/private-delete-token".to_owned(),
            expires_at: "provider-expiration-metadata".to_owned(),
            ..entry(1)
        })
        .unwrap();

    for query in ["private-delete-token", "provider-expiration-metadata"] {
        assert_eq!(
            storage
                .history_page_filtered(0, 25, HistorySort::default(), query, HistoryFilter::All)
                .unwrap(),
            Vec::new()
        );
        assert_eq!(
            storage
                .history_counts(query)
                .unwrap()
                .of(HistoryFilter::All),
            0
        );
    }
}

#[test]
fn a_local_record_keeps_its_date_and_learns_when_it_was_uploaded() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut original = HistoryEntry {
        created_at: 1_000,
        filename: "capture.png".to_owned(),
        local_path: directory.path().join("capture.png").display().to_string(),
        ..HistoryEntry::default()
    };

    original.id = storage.insert_history(&original).unwrap();
    let mut uploaded = HistoryEntry {
        id: 0,
        created_at: 90_000,
        uploaded_at: 90_000,
        link: "https://files.example/capture.png".to_owned(),
        expires_at: "3 hours (host policy)".to_owned(),
        ..original.clone()
    };

    storage
        .complete_history_upload(&original, &mut uploaded)
        .unwrap();
    let stored = storage.history_entry(original.id).unwrap().unwrap();

    assert_eq!(stored, uploaded);
    assert_eq!(stored.created_at, 1_000);
    assert_eq!(stored.link_ends_at(), Some(90_000 + 3 * 3_600));
}

#[test]
fn blank_history_search_preserves_the_existing_page_and_count_results() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    for index in 0..60 {
        storage.insert_history(&entry(index)).unwrap();
    }

    for query in ["", " \t\r\n "] {
        assert_eq!(
            storage
                .history_counts(query)
                .unwrap()
                .of(HistoryFilter::default()),
            60
        );

        for offset in [0, 25, 50, 75] {
            assert_eq!(
                storage
                    .history_page_filtered(
                        offset,
                        25,
                        HistorySort::default(),
                        query,
                        HistoryFilter::default()
                    )
                    .unwrap(),
                storage.history_page(offset, 25).unwrap()
            );
        }
    }
}

#[test]
fn filtered_history_pages_keep_ties_stable_for_every_sort_order() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut all_ids = Vec::new();
    let mut local_ids = Vec::new();
    let mut uploaded_ids = Vec::new();

    for index in 0..61 {
        let local_only = index % 2 == 0;
        let id = storage
            .insert_history(&HistoryEntry {
                filename: "same-name.png".to_owned(),
                local_path: "/captures/matching-query/same-name.png".to_owned(),
                expires_at: String::new(),
                link: if local_only {
                    String::new()
                } else {
                    "https://files.example/same".to_owned()
                },
                ..entry(1)
            })
            .unwrap();

        all_ids.push(id);

        if local_only {
            local_ids.push(id);
        } else {
            uploaded_ids.push(id);
        }
    }

    storage.insert_history(&entry(2)).unwrap();

    for column in [
        HistorySortColumn::Filename,
        HistorySortColumn::CreatedAt,
        HistorySortColumn::Size,
        HistorySortColumn::ExpiresAt,
    ] {
        for direction in [SortDirection::Ascending, SortDirection::Descending] {
            for (filter, ids) in [
                (HistoryFilter::All, &all_ids),
                (HistoryFilter::LocalOnly, &local_ids),
                (HistoryFilter::Uploaded, &uploaded_ids),
            ] {
                let sort = HistorySort { column, direction };
                let mut expected = ids.clone();
                let mut actual = Vec::new();

                if direction == SortDirection::Descending {
                    expected.reverse();
                }

                assert_eq!(
                    storage.history_counts("matching-query").unwrap().of(filter),
                    u64::try_from(expected.len()).unwrap()
                );

                for offset in (0..expected.len()).step_by(25) {
                    let page = storage
                        .history_page_filtered(offset, 25, sort, "matching-query", filter)
                        .unwrap();

                    assert_eq!(page.len(), 25.min(expected.len() - offset));
                    actual.extend(page.into_iter().map(|item| item.id));
                }

                assert_eq!(actual, expected, "{sort:?}, {filter:?}");
                assert_eq!(
                    storage
                        .history_page_filtered(expected.len(), 25, sort, "matching-query", filter)
                        .unwrap(),
                    Vec::new()
                );
            }
        }
    }
}

#[test]
fn filtered_history_rejects_invalid_page_bounds() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    for limit in [0, MAX_HISTORY_PAGE_SIZE + 1, usize::MAX] {
        assert!(
            storage
                .history_page_filtered(0, limit, HistorySort::default(), "", HistoryFilter::All)
                .is_err()
        );
    }

    if let Some(offset) = usize::try_from(i64::MAX)
        .ok()
        .and_then(|value| value.checked_add(1))
    {
        assert!(
            storage
                .history_page_filtered(offset, 25, HistorySort::default(), "", HistoryFilter::All)
                .is_err()
        );
    }
}
