//! Regression tests for the asynchronous, bounded history loader.

use std::{
    sync::mpsc::sync_channel,
    time::{Duration, Instant},
};

use sharer::{
    history::{HistoryEntry, HistoryFilter, HistorySort},
    storage::{LocalFile, PlatformStorage},
};

use super::{HistoryLoader, HistoryPage, Reply};
use crate::app::tests::support::entry_count;

fn next_reply(loader: &mut HistoryLoader, deadline: Instant) -> Reply {
    loader
        .wait_for_reply(deadline.saturating_duration_since(Instant::now()))
        .expect("history worker did not reply before its deadline")
}

fn completion(loader: &mut HistoryLoader, generation: u64) -> HistoryPage {
    let reply = next_reply(loader, Instant::now() + Duration::from_secs(5));

    assert_eq!(reply.generation, generation, "stale completion escaped");

    reply.page.unwrap()
}

fn entry(index: i64) -> HistoryEntry {
    HistoryEntry {
        id: 0,
        created_at: index + 1,
        uploaded_at: 0,
        filename: format!("capture-{index:02}.png"),
        size_bytes: 42,
        link: String::new(),
        delete_url: String::new(),
        local_path: String::new(),
        expires_at: String::new(),
    }
}

#[test]
fn worker_completes_pages_and_clamps_an_out_of_range_page() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    for index in 0..61 {
        storage.insert_history(&entry(index)).unwrap();
    }

    let mut loader = HistoryLoader::new(&storage).unwrap();
    let generation = loader
        .submit(1, HistorySort::default(), String::new(), HistoryFilter::All)
        .unwrap();
    let page = completion(&mut loader, generation);

    assert_eq!(page.page, 1);
    assert_eq!(page.total, 61);
    assert_eq!(page.entries.len(), 25);
    assert_eq!(page.entries.first().unwrap().filename, "capture-35.png");
    assert_eq!(page.entries.last().unwrap().filename, "capture-11.png");
    assert!(page.files.is_empty(), "these records have no files");
    let generation = loader
        .submit(
            99,
            HistorySort::default(),
            String::new(),
            HistoryFilter::All,
        )
        .unwrap();
    let page = completion(&mut loader, generation);

    assert_eq!(page.page, 2);
    assert_eq!(page.total, 61);
    assert_eq!(page.entries.len(), 11);
    assert_eq!(page.entries.first().unwrap().filename, "capture-10.png");
    assert_eq!(page.entries.last().unwrap().filename, "capture-00.png");
}

#[test]
fn worker_waits_until_another_program_has_written() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage.insert_history(&entry(0)).unwrap();
    let mut loader = HistoryLoader::new(&storage).unwrap();
    let other = rusqlite::Connection::open(directory.path().join("sharer.sqlite3")).unwrap();

    other.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let generation = loader
        .submit(0, HistorySort::default(), String::new(), HistoryFilter::All)
        .unwrap();

    std::thread::sleep(Duration::from_millis(200));
    other.execute_batch("COMMIT").unwrap();
    assert_eq!(completion(&mut loader, generation).total, 1);
}

#[test]
fn a_page_says_which_of_its_files_are_there_and_changes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let folder = directory.path().join("2026-12");
    let elsewhere = directory.path().join("unplugged");

    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("there.png"), b"capture").unwrap();

    let records = ["there.png", "gone.png", ""].map(|name| {
        let path = folder.join(name);
        let mut record = entry(1);

        if !name.is_empty() {
            record.local_path = path.to_string_lossy().into_owned();
        }

        record.id = storage.insert_history(&record).unwrap();
        record
    });
    let mut loader = HistoryLoader::new(&storage).unwrap();
    let mut look = || {
        let generation = loader
            .submit(0, HistorySort::default(), String::new(), HistoryFilter::All)
            .unwrap();
        let page = completion(&mut loader, generation);

        for record in &records {
            assert!(page.entries.contains(record));
            assert_eq!(
                storage.history_entry(record.id).unwrap().as_ref(),
                Some(record)
            );
        }

        page.files.into_iter().collect::<Vec<_>>()
    };
    let [there, gone] = [records[0].id, records[1].id];

    assert_eq!(
        look(),
        [(there, LocalFile::Present), (gone, LocalFile::Missing)]
    );
    std::fs::rename(&folder, &elsewhere).unwrap();
    assert_eq!(
        look(),
        [
            (there, LocalFile::Unreachable),
            (gone, LocalFile::Unreachable)
        ]
    );
    std::fs::rename(&elsewhere, &folder).unwrap();
    assert_eq!(
        look(),
        [(there, LocalFile::Present), (gone, LocalFile::Missing)]
    );
}

#[test]
fn rapid_requests_and_cancellation_deliver_only_the_latest_completion() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    for index in 0..61 {
        storage.insert_history(&entry(index)).unwrap();
    }

    let mut loader = HistoryLoader::new(&storage).unwrap();
    let mut previous = 0;

    for index in 0..100 {
        let generation = loader
            .submit(
                0,
                HistorySort::default(),
                format!("capture-{index:02}"),
                HistoryFilter::All,
            )
            .unwrap();

        assert!(generation > previous);
        previous = generation;
    }

    let cancelled = loader.cancel().unwrap();

    assert!(cancelled > previous);
    let generation = loader
        .submit(
            0,
            HistorySort::default(),
            "capture-42".to_owned(),
            HistoryFilter::LocalOnly,
        )
        .unwrap();

    assert!(generation > cancelled);
    let page = completion(&mut loader, generation);

    assert_eq!(page.total, 1);
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].filename, "capture-42.png");
    assert!(loader.poll().is_none());
}

#[test]
fn worker_keeps_its_original_profile_and_connection_alive() {
    let original = tempfile::tempdir().unwrap();
    let unrelated = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(original.path()).unwrap();

    storage.insert_history(&entry(1)).unwrap();
    let mut loader = HistoryLoader::new(&storage).unwrap();

    drop(storage);
    let unrelated_storage = PlatformStorage::open_in(unrelated.path()).unwrap();

    unrelated_storage.insert_history(&entry(99)).unwrap();
    let reopened = PlatformStorage::open_in(original.path()).unwrap();

    reopened.insert_history(&entry(2)).unwrap();
    let generation = loader
        .submit(0, HistorySort::default(), String::new(), HistoryFilter::All)
        .unwrap();
    let page = completion(&mut loader, generation);

    assert_eq!(page.total, 2);
    assert_eq!(page.entries[0].filename, "capture-02.png");
    assert_eq!(page.entries[1].filename, "capture-01.png");
    assert_eq!(entry_count(&unrelated_storage), 1);
}

#[test]
fn worker_retries_a_transient_profile_open_failure() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    let saved_profile = directory.path().join("saved-profile");
    let storage = PlatformStorage::open_in(&profile).unwrap();

    storage.insert_history(&entry(7)).unwrap();
    let mut loader = HistoryLoader::new(&storage).unwrap();

    // The worker opens lazily on its first request, so no connection races this fixture.
    drop(storage);
    std::fs::rename(&profile, &saved_profile).unwrap();
    std::fs::write(&profile, b"temporarily unavailable profile directory").unwrap();
    let failed_generation = loader
        .submit(0, HistorySort::default(), String::new(), HistoryFilter::All)
        .unwrap();
    let reply = next_reply(&mut loader, Instant::now() + Duration::from_secs(5));

    assert_eq!(reply.generation, failed_generation);
    let Err(error) = reply.page else {
        panic!("an unavailable profile must report the failed open");
    };

    assert!(
        error
            .to_string()
            .contains("could not open the history database")
    );
    std::fs::remove_file(&profile).unwrap();
    std::fs::rename(&saved_profile, &profile).unwrap();
    let recovered_generation = loader
        .submit(0, HistorySort::default(), String::new(), HistoryFilter::All)
        .unwrap();
    let page = completion(&mut loader, recovered_generation);

    assert!(recovered_generation > failed_generation);
    assert_eq!(page.total, 1);
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].filename, "capture-07.png");
}

#[test]
fn a_cancelled_request_is_not_awaited() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut loader = HistoryLoader::new(&storage).unwrap();

    assert!(!loader.is_active(), "nothing was requested yet");
    loader
        .submit(0, HistorySort::default(), String::new(), HistoryFilter::All)
        .unwrap();
    assert!(loader.is_active());
    loader.cancel().unwrap();
    assert!(!loader.is_active());
}

#[test]
fn a_request_that_a_stopped_worker_cannot_receive_is_not_awaited() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut loader = HistoryLoader::new(&storage).unwrap();
    let (nobody, _) = sync_channel(1);

    // The worker ends with the last sender of its requests, and it never saw the older one.
    loader.requests = nobody;
    loader.awaiting = true;

    for _ in 0..2 {
        assert!(
            loader
                .submit(0, HistorySort::default(), String::new(), HistoryFilter::All)
                .is_err()
        );
        assert!(
            !loader.is_active(),
            "the interface must not poll forever for an answer that cannot come"
        );
    }
}
