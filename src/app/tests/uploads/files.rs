//! What is known about the file of an upload while it travels.

use sharer::storage::LocalFile;

use super::*;
use crate::app::{
    desktop::LOCK_WAIT,
    history::LocalFileAction,
    result::{LOCAL_FILE_GONE, SAVED},
    state::{Failure, JobFile, Latest, Receipt, Status},
    tests::support::{UNSAVED, entry_count, processed},
};

const PREVIOUS_LINK: &str = "https://public.example/previous";
const NEW_LINK: &str = r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/new","deleteLink":"","expiresAt":""}}"#;

/// What the worker reports about a new capture before it sends it.
fn saved_capture(fixture: &Fixture) -> JobResult {
    let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());

    JobResult::FileReady {
        file: JobFile {
            name: entry.filename.clone(),
            size_bytes: entry.size_bytes,
            ..JobFile::default()
        },
        saved: Some(Box::new(entry)),
    }
}

/// Do a job as the worker does it, with the real history.
fn worked_off(fixture: &Fixture, job: Job) -> ProcessedUpload {
    let persist_history = history_writer(|| Ok(fixture.open_storage()));
    let result = process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        callbacks(persist_history),
    )
    .unwrap();

    assert_eq!(result.history_warning, None);
    result
}

/// Do the job that the interface has sent, and show its result.
fn work_off(fixture: &mut Fixture) {
    let job = receive_job(&fixture.jobs, false).unwrap();
    let result = worked_off(fixture, job);

    finish_upload(&mut fixture.desktop, result);
    fixture.desktop.wait_for_history();
}

/// A capture that is still here, while the host has given up its link.
fn capture_with_ended_link(fixture: &Fixture) -> HistoryEntry {
    let storage = fixture.open_storage();
    let mut ended = local_history_capture(fixture.directory.path(), &storage);

    storage.remove_history(ended.id).unwrap();
    ended.link = PREVIOUS_LINK.to_owned();
    ended.delete_url = "https://public.example/delete/previous".to_owned();
    ended.uploaded_at = 1;
    ended.expires_at = "3 hours (host policy)".to_owned();
    ended.id = storage.insert_history(&ended).unwrap();
    ended
}

#[test]
fn a_record_whose_link_has_ended_gets_a_second_one_only_with_a_new_link() {
    let (refused, refusing) = fake_upload_server("503 Service Unavailable", "try later");
    let (accepted, accepting) = fake_upload_server("200 OK", NEW_LINK);
    let mut fixture = Fixture::with_config(|config| use_custom_uploader(config, refused));
    let storage = fixture.open_storage();
    let ended = capture_with_ended_link(&fixture);

    // Once from the history, and once from the capture page.
    show_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &ended).token;

    fixture.desktop.upload(CaptureTarget::Row(token));
    work_off(&mut fixture);
    refusing.join().unwrap();

    let state = &fixture.desktop.state;

    assert_eq!(
        state.status.headline,
        result_status(false, Some(FailureStage::Upload))
    );
    assert_eq!(state.latest.receipt.link, PREVIOUS_LINK);
    assert!(state.failed_uploads.contains_key(&ended.id));
    assert_eq!(
        storage.history_page(0, 25).unwrap(),
        std::slice::from_ref(&ended)
    );

    use_custom_uploader(&mut fixture.desktop.config, accepted);
    fixture.desktop.upload(CaptureTarget::Latest);
    work_off(&mut fixture);
    accepting.join().unwrap();

    let records = storage.history_page(0, 25).unwrap();
    let state = &fixture.desktop.state;

    assert_eq!(state.latest.receipt.link, "https://public.example/new");
    assert!(state.failed_uploads.is_empty());
    assert_eq!(records.len(), 2);
    assert!(
        records.contains(&ended),
        "the first link keeps its record, with the way to delete it"
    );
}

/// The capture page still has a result whose record was removed, and its file is still there.
#[test]
fn an_upload_of_a_removed_record_leaves_the_file_to_the_other_records() {
    for (is_first_removed, has_newer) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let case = format!("first: {is_first_removed}, newer: {has_newer}");
        let (endpoint, server) = silent_upload_server();
        let mut fixture = Fixture::with_config(|config| use_custom_uploader(config, endpoint));
        let storage = fixture.open_storage();
        let ended = capture_with_ended_link(&fixture);

        show_history(&mut fixture.desktop);
        let token = row(&fixture.desktop, &ended).token;

        fixture.desktop.upload(CaptureTarget::Row(token));
        work_off(&mut fixture);
        server.join().unwrap();
        let second = fixture.desktop.state.latest.receipt.entry_id;

        if is_first_removed {
            let entry = storage.history_entry(ended.id).unwrap().unwrap();

            fixture.desktop.show_entry(entry, LocalFile::Present);
        }

        let shown = fixture.desktop.state.latest.receipt.entry_id;
        let token = fixture.desktop.state.history.rows.iter();
        let token = token.map(|row| row.token).find(|row| row.entry_id == shown);

        fixture.desktop.ask_remove_history_entry(token.unwrap());
        fixture.desktop.answer_confirmation(true);
        fixture.desktop.wait_for_history();
        assert_eq!(fixture.desktop.state.latest.receipt.entry_id, 0, "{case}");
        let (endpoint, server) = fake_upload_server("200 OK", NEW_LINK);

        use_custom_uploader(&mut fixture.desktop.config, endpoint);
        fixture.desktop.upload(CaptureTarget::Latest);
        let newer = has_newer.then(|| {
            let newer =
                HistoryEntry::local("capture.png".to_owned(), 5, Path::new(&ended.local_path));

            storage.insert_new_capture(&newer).unwrap()
        });

        work_off(&mut fixture);
        server.join().unwrap();
        let mut records = storage.history_page(0, 25).unwrap();

        records.sort_by_key(|record| record.id);
        let new = fixture.desktop.state.latest.receipt.entry_id;
        let left = if is_first_removed { second } else { ended.id };
        let owners = newer.map_or_else(|| vec![left, new], |newer| vec![newer]);

        assert_eq!(with_file(&records), owners, "{case}");

        // The rows on screen know the same.
        for record in &records {
            let row = row(&fixture.desktop, record);

            assert_eq!(row.has_local_file(), owners.contains(&record.id), "{case}");
        }

        let new = storage.history_entry(new).unwrap().unwrap();

        assert_eq!(new.link, "https://public.example/new", "{case}");
    }
}

/// The host may have the file now, and nobody may read only that its first link has ended.
#[test]
fn a_second_upload_without_an_answer_is_remembered_beside_the_first_link() {
    let (endpoint, server) = silent_upload_server();
    let mut fixture = Fixture::with_config(|config| use_custom_uploader(config, endpoint));
    let ended = capture_with_ended_link(&fixture);

    show_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &ended).token;

    fixture.desktop.upload(CaptureTarget::Row(token));
    work_off(&mut fixture);
    server.join().unwrap();

    // The next start reads the same from the disk.
    let storage = fixture.open_storage();
    let records = storage.history_page(0, 25).unwrap();
    let [unanswered, first] = records.as_slice() else {
        panic!("there must be a record for every upload: {records:?}");
    };

    assert_eq!(first, &ended, "its links stay, with the way to delete it");
    assert!(unanswered.is_unanswered());
    assert_eq!(unanswered.local_path, ended.local_path);
    assert!(row(&fixture.desktop, unanswered).is_unanswered);
    assert_eq!(fixture.desktop.state.latest.receipt.entry_id, unanswered.id);

    // Another attempt that gets its link settles the matter, and adds nothing.
    let (endpoint, server) = fake_upload_server("200 OK", NEW_LINK);

    use_custom_uploader(&mut fixture.desktop.config, endpoint);
    fixture.desktop.upload(CaptureTarget::Latest);
    work_off(&mut fixture);
    server.join().unwrap();
    let settled = storage.history_entry(unanswered.id).unwrap().unwrap();

    assert_eq!(settled.link, "https://public.example/new");
    assert_eq!(entry_count(&storage), 2);
}

fn show_previous_result(desktop: &mut Desktop) {
    desktop.state.latest = Latest {
        receipt: Receipt {
            link: PREVIOUS_LINK.to_owned(),
            ..Receipt::default()
        },
        ..Latest::default()
    };
}

#[test]
fn a_new_capture_is_in_the_history_before_it_travels() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let (endpoint, server) = fake_upload_server(
        "200 OK",
        r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/capture","deleteLink":"https://delete.example/fake-capability","expiresAt":"soon"}}"#,
    );
    let progress = Arc::new(UploadProgress::new());
    let announced = RefCell::new(None);
    let result = process_job_with_history(
        prepared_capture(
            directory.path(),
            custom_upload(endpoint),
            Arc::new(UploadCancellation::new()),
        ),
        &progress,
        JobCallbacks {
            refuges: &[],
            persist_history: |entry: &mut HistoryEntry, original: Option<&HistoryEntry>| {
                if let Some(original) = original {
                    storage.complete_history_upload(original, entry).unwrap();
                } else {
                    entry.id = storage.insert_history(entry).unwrap();
                }

                None
            },
            capture_complete: || {},
            file_ready: |file: JobFile, saved: Option<HistoryEntry>| {
                let saved = saved.unwrap();

                assert!(!progress.is_active(), "nothing was sent yet");
                assert_eq!((file.name.as_str(), file.size_bytes), ("capture.png", 3));
                assert_eq!(
                    storage.history_entry(saved.id).unwrap().as_ref(),
                    Some(&saved)
                );
                assert!(Path::new(&saved.local_path).is_file());
                *announced.borrow_mut() = Some(saved);
            },
        },
    )
    .unwrap();

    server.join().unwrap();
    let announced = announced.into_inner().unwrap();

    assert_eq!(result.entry.id, announced.id);
    assert_eq!(result.entry.local_path, announced.local_path);
    assert_eq!(result.entry.link, "https://public.example/capture");
    assert_eq!(entry_count(&storage), 1);
}

/// Somebody took the first file away outside of `ShareR`, so its name was free again.
#[test]
fn an_old_record_does_not_offer_a_new_capture_with_the_same_name() {
    for moment in ["saved", "travels", "recorded after its upload"] {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let folder = fixture.directory.path().join("captures");
        let path = sharer::storage::monthly_capture_directory(&folder).join("capture.png");
        let old = older_record(&storage, &path);
        let capture = prepared_capture(
            &folder,
            custom_upload(String::new()),
            Arc::new(UploadCancellation::new()),
        );

        show_history(&mut fixture.desktop);
        let result = if moment == "recorded after its upload" {
            travelling(&fixture, capture.source, ANSWERS[1], true, |_| {}).0
        } else {
            let job = Job {
                upload: None,
                ..capture
            };

            worked_off(&fixture, job)
        };
        let new = result.entry.clone();

        assert_eq!(new.local_path, old.local_path);
        finish_job(
            &mut fixture.desktop,
            if moment == "travels" {
                JobResult::FileReady {
                    file: JobFile::default(),
                    saved: Some(Box::new(new.clone())),
                }
            } else {
                JobResult::Success(Box::new(result))
            },
        );

        let desktop = &mut fixture.desktop;

        assert!(desktop.state.history.is_checking());

        for page in ["before the page is loaded again", "after that"] {
            let row = row(desktop, &old);

            assert!(!row.has_local_file(), "{moment}, {page}");
            assert_eq!(row.link, old.link);
            assert_eq!(row.delete_link, old.delete_url);
            desktop.ask_delete_local_file(row.token);
            assert!(desktop.state.confirmation.is_none(), "{moment}, {page}");
            desktop.wait_for_history();
        }

        assert!(row(desktop, &new).has_local_file());
        assert_eq!(storage.history_entry(new.id).unwrap(), Some(new));
        assert_eq!(
            storage.history_entry(old.id).unwrap(),
            Some(HistoryEntry {
                local_path: String::new(),
                ..old
            })
        );
    }
}

/// Another program can hold the database for seconds, and the window must not stand still then.
#[test]
fn rows_with_the_path_of_a_result_ask_no_locked_database() {
    for is_new in [true, false] {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let path = fixture.directory.path().join("capture.png");
        let others = [0; 12].map(|_| older_record(&storage, &path));
        let mut entry = HistoryEntry::local("capture.png".to_owned(), 3, &path);

        std::fs::write(&path, [1, 2, 3]).unwrap();
        show_history(&mut fixture.desktop);
        entry.id = if is_new {
            storage.insert_new_capture(&entry).unwrap()
        } else {
            storage.insert_history(&entry).unwrap()
        };
        let result = if is_new {
            JobResult::FileReady {
                file: JobFile::default(),
                saved: Some(Box::new(entry)),
            }
        } else {
            entry.link = "https://public.example/new".to_owned();

            // A second link leaves the file to the record that has it already.
            JobResult::Success(Box::new(ProcessedUpload {
                original: Some(others[0].clone()),
                ..processed(entry)
            }))
        };
        let other =
            rusqlite::Connection::open(fixture.directory.path().join("sharer.sqlite3")).unwrap();

        other.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let began = Instant::now();

        finish_job(&mut fixture.desktop, result);
        assert!(began.elapsed() < 10 * LOCK_WAIT, "new: {is_new}");

        for is_locked in [true, false] {
            if !is_locked {
                other.execute_batch("COMMIT").unwrap();
                fixture.desktop.wait_for_history();
            }

            for record in &others {
                let row = row(&fixture.desktop, record);

                assert_eq!(row.has_local_file(), !is_new, "locked: {is_locked}");
                assert_eq!(row.link, record.link);
            }
        }
    }
}

/// What happens to a capture while it travels, after somebody has taken its file away.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Meanwhile {
    /// Its file is still there.
    Nothing,
    /// Its record leaves the history, and its file stays.
    Removed,
    /// Another process has saved a capture, and it has got the free name.
    Newer,
    /// The same, and one of the two records leaves the history, or both of them.
    NewerWithoutOriginal,
    NewerWithoutNewer,
    NewerWithoutBoth,
}

impl Meanwhile {
    const ALL: [Self; 6] = [
        Self::Nothing,
        Self::Removed,
        Self::Newer,
        Self::NewerWithoutOriginal,
        Self::NewerWithoutNewer,
        Self::NewerWithoutBoth,
    ];

    /// Do all that, and return the number of the record that has the file now.
    fn happen(self, storage: &PlatformStorage, original: &HistoryEntry) -> Option<i64> {
        if self == Self::Nothing {
            return Some(original.id);
        }

        if self == Self::Removed {
            storage.remove_history(original.id).unwrap();

            return None;
        }

        take_away(&original.local_path);
        std::fs::write(&original.local_path, "newer").unwrap();
        let newer = storage
            .insert_new_capture(&HistoryEntry::local(
                original.filename.clone(),
                5,
                Path::new(&original.local_path),
            ))
            .unwrap();

        if matches!(self, Self::NewerWithoutOriginal | Self::NewerWithoutBoth) {
            storage.remove_history(original.id).unwrap();
        }

        if matches!(self, Self::NewerWithoutNewer | Self::NewerWithoutBoth) {
            storage.remove_history(newer).unwrap();

            return None;
        }

        Some(newer)
    }
}

/// How the host of a test answers: with a link, with a refusal, or not at all.
const ANSWERS: [Option<(&str, &str)>; 3] = [
    Some(("200 OK", LINK_TO_ORIGINAL)),
    Some(("503 Service Unavailable", "try later")),
    None,
];
const LINK_TO_ORIGINAL: &str = r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/original","deleteLink":"https://public.example/delete/original","expiresAt":""}}"#;

/// Upload a file while something happens to it, and return the result with every record.
fn travelling(
    fixture: &Fixture,
    source: JobSource,
    answer: Option<(&str, &str)>,
    is_refused_first: bool,
    mut happen: impl FnMut(Option<HistoryEntry>),
) -> (ProcessedUpload, Vec<HistoryEntry>) {
    let (endpoint, server) = answer.map_or_else(silent_upload_server, |(status, body)| {
        fake_upload_server(status, body)
    });
    let job = Job {
        source,
        ..history_upload_job(
            HistoryEntry::default(),
            endpoint,
            Arc::new(UploadCancellation::new()),
        )
    };
    let mut is_locked = is_refused_first;
    let persist_history = history_writer(|| {
        anyhow::ensure!(!std::mem::take(&mut is_locked), "locked");

        Ok(fixture.open_storage())
    });
    let result = process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        JobCallbacks {
            refuges: &[],
            persist_history,
            capture_complete: || {},
            file_ready: |_, saved| happen(saved),
        },
    )
    .unwrap();

    server.join().unwrap();
    let mut records = fixture.open_storage().history_page(0, 25).unwrap();

    records.sort_by_key(|record| record.id);
    (result, records)
}

/// The numbers of the records that offer a file.
fn with_file(records: &[HistoryEntry]) -> Vec<i64> {
    let with_file = records
        .iter()
        .filter(|record| !record.local_path.is_empty());

    with_file.map(|record| record.id).collect()
}

/// An older capture whose file was taken away outside of `ShareR` before all this.
fn older_record(storage: &PlatformStorage, path: &Path) -> HistoryEntry {
    let mut older = HistoryEntry {
        created_at: 1,
        uploaded_at: 1,
        link: PREVIOUS_LINK.to_owned(),
        delete_url: "https://public.example/delete/previous".to_owned(),
        ..HistoryEntry::local("capture.png".to_owned(), 9, path)
    };

    older.id = storage.insert_history(&older).unwrap();
    older
}

/// Whoever follows the wrong record would open, upload, or delete another capture.
#[test]
fn no_record_gets_the_file_of_another_capture_while_one_travels() {
    use Meanwhile::{
        Newer, NewerWithoutBoth, NewerWithoutNewer, NewerWithoutOriginal, Nothing, Removed,
    };

    for (is_refused_first, meanwhile) in [
        (false, Nothing),
        (false, Removed),
        (false, Newer),
        (false, NewerWithoutOriginal),
        (false, NewerWithoutNewer),
        (false, NewerWithoutBoth),
        // The database could not take the first record. If the newer one is removed again, nobody
        // knows of it, see `complete_history_upload`.
        (true, Nothing),
        (true, Newer),
    ] {
        for answer in ANSWERS {
            let case = format!("{meanwhile:?}, refused first: {is_refused_first}, {answer:?}");
            let mut fixture = Fixture::new();
            let storage = fixture.open_storage();
            let folder = fixture.directory.path().join("captures");
            let path = sharer::storage::monthly_capture_directory(&folder).join("capture.png");
            let older = older_record(&storage, &path);
            let mut original = None;
            let mut owner = None;
            let source = prepared_capture(
                &folder,
                custom_upload(String::new()),
                Arc::new(UploadCancellation::new()),
            )
            .source;
            let (result, records) =
                travelling(&fixture, source, answer, is_refused_first, |saved| {
                    let saved = saved.unwrap();

                    assert_eq!(saved.id == 0, is_refused_first);
                    owner = meanwhile.happen(&storage, &saved);
                    original = Some(saved);
                });
            let original = original.unwrap();
            // A record that came late has got its number only then.
            let owner = owner.map(|id| if id == 0 { result.entry.id } else { id });

            assert_eq!(result.history_warning, None, "{case}");
            assert_eq!(with_file(&records), Vec::from_iter(owner), "{case}");
            assert_eq!(
                (&records[0].link, &records[0].delete_url),
                (&older.link, &older.delete_url),
                "{case}"
            );

            let is_original = |record: &&HistoryEntry| record.id == result.entry.id;
            let stored = records.iter().find(is_original);

            if answer.is_some_and(|(status, _)| status == "200 OK") {
                let stored = stored.unwrap();

                assert_eq!(stored, &result.entry, "{case}");
                assert_eq!(stored.link, "https://public.example/original", "{case}");
                assert_eq!(
                    stored.delete_url, "https://public.example/delete/original",
                    "{case}"
                );
            } else if answer.is_none() {
                assert_eq!(stored, Some(&result.entry), "{case}");
                assert!(result.entry.is_unanswered(), "{case}");
            } else {
                // A refusal brings no removed record back, and says what is left of the other ones.
                // The next record can get the number, so the result does not keep it either.
                assert_eq!(
                    stored,
                    (result.entry.id != 0).then_some(&result.entry),
                    "{case}"
                );
            }

            // However late it was recorded, its date tells when it was made.
            assert_eq!(result.entry.created_at, original.created_at, "{case}");
            assert_eq!(
                result.local_copy.is_some(),
                !result.entry.local_path.is_empty(),
                "{case}"
            );

            // Nobody reads that it is on this computer if its record does not have the file.
            // Only a look at the disk can tell that it is gone.
            let has_file = result.local_copy.is_some();
            let has_link = !result.entry.link.is_empty();

            assert_eq!(has_file, owner == Some(result.entry.id), "{case}");
            finish_upload(&mut fixture.desktop, result);
            let Status {
                headline, detail, ..
            } = Status::clone(&fixture.desktop.state.status);

            assert_eq!(
                headline.contains(SAVED) || detail.contains(SAVED),
                has_file,
                "{case}: {headline}, {detail}"
            );
            assert!(!detail.contains(LOCAL_FILE_GONE), "{case}: {detail}");

            // Whoever tries it again must not send the file of another capture.
            fixture.desktop.upload(CaptureTarget::Latest);
            assert_eq!(
                fixture.jobs.try_recv().is_ok(),
                has_file && !has_link,
                "{case}"
            );
        }
    }
}

/// Its links are still true, but the file may be another capture by now.
#[test]
fn a_refused_second_upload_keeps_the_first_links_and_the_file_only_with_its_record() {
    for meanwhile in Meanwhile::ALL {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let ended = capture_with_ended_link(&fixture);
        let (result, records) = travelling(
            &fixture,
            JobSource::History(ended.clone()),
            ANSWERS[1],
            false,
            |_| {
                meanwhile.happen(&storage, &ended);
            },
        );

        finish_upload(&mut fixture.desktop, result);
        let receipt = fixture.desktop.state.latest.receipt.clone();
        let has_file = meanwhile == Meanwhile::Nothing;
        let is_recorded = records.iter().any(|record| record.link == ended.link);

        assert_eq!(receipt.link, ended.link, "{meanwhile:?}");
        assert_eq!(receipt.delete_url, ended.delete_url, "{meanwhile:?}");
        assert_eq!(receipt.local_path.is_empty(), !has_file, "{meanwhile:?}");
        assert_eq!(receipt.history_saved, is_recorded, "{meanwhile:?}");
        assert_eq!(receipt.entry_id != 0, is_recorded, "{meanwhile:?}");
        assert_eq!(
            fixture.desktop.state.failed_uploads.contains_key(&ended.id),
            is_recorded,
            "{meanwhile:?}"
        );
        assert!(fixture.desktop.state.latest.unrecorded.is_none());

        fixture.desktop.upload(CaptureTarget::Latest);
        assert_eq!(fixture.jobs.try_recv().is_ok(), has_file, "{meanwhile:?}");
    }
}

/// The worker opens the file by its path, and that leads to another capture by now.
#[test]
fn nobody_is_asked_about_the_file_of_another_capture() {
    for (meanwhile, has_dialog) in Meanwhile::ALL
        .into_iter()
        .flat_map(|meanwhile| [(meanwhile, false), (meanwhile, true)])
    {
        let case = format!("{meanwhile:?}, another dialog: {has_dialog}");
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let original = local_history_capture(fixture.directory.path(), &storage);

        meanwhile.happen(&storage, &original);
        // Neither content is a picture, so nobody knows what it would tell.
        let job = Job {
            remove_exif: true,
            ..history_upload_job(
                original.clone(),
                "http://127.0.0.1:9/".to_owned(),
                Arc::new(UploadCancellation::new()),
            )
        };
        let result = worked_off(&fixture, job);
        let has_file = meanwhile == Meanwhile::Nothing;

        assert_eq!(
            result.upload_failure.as_ref().unwrap().stage,
            FailureStage::Metadata
        );
        assert_eq!(result.local_copy.is_some(), has_file, "{case}");

        if has_dialog {
            fixture.desktop.state.work = Work::Uploading(UploadWork::default());
            fixture.desktop.quit_requested();
        }

        finish_upload(&mut fixture.desktop, result);
        let state = &fixture.desktop.state;

        assert_eq!(
            state.confirmation.is_some(),
            has_file && !has_dialog,
            "{case}"
        );
        // Without the file there is nothing to upload again.
        assert_eq!(
            state.status.detail.contains("Upload the file again"),
            has_file && has_dialog,
            "{case}: {}",
            state.status.detail
        );
        assert_eq!(state.latest.receipt.is_empty(), !has_file, "{case}");
        assert!(!state.status.headline.contains(SAVED) || has_file);

        fixture.desktop.answer_confirmation(false);
        fixture.desktop.upload(CaptureTarget::Latest);
        assert_eq!(fixture.jobs.try_recv().is_ok(), has_file, "{case}");
    }
}

/// The new link is for the same file, so both records may offer it, but no other one.
#[test]
fn a_second_link_shares_the_file_only_as_long_as_the_first_record_has_it() {
    for meanwhile in Meanwhile::ALL {
        for answer in [ANSWERS[0], ANSWERS[2]] {
            let case = format!("{meanwhile:?}, {answer:?}");
            let fixture = Fixture::new();
            let storage = fixture.open_storage();
            let ended = capture_with_ended_link(&fixture);
            let mut owner = None;
            let (result, records) = travelling(
                &fixture,
                JobSource::History(ended.clone()),
                answer,
                false,
                |_| owner = meanwhile.happen(&storage, &ended),
            );
            let mut owners = Vec::from_iter(owner);

            if meanwhile == Meanwhile::Nothing {
                owners.push(result.entry.id);
            }

            assert_eq!(with_file(&records), owners, "{case}");
            assert!(records.contains(&result.entry), "{case}");
            assert_eq!(result.entry.link.is_empty(), answer.is_none(), "{case}");
            assert_eq!(result.entry.is_unanswered(), answer.is_none(), "{case}");

            // It is a second link to the same capture, and the date tells that.
            assert_eq!(result.entry.created_at, ended.created_at, "{case}");

            // Without the first record the new one can have its number, but not its link.
            let is_first = |record: &&HistoryEntry| record.link == ended.link;

            let first = records.iter().find(is_first);

            assert_eq!(
                first.map(|first| (first.id, &first.delete_url)),
                (!matches!(
                    meanwhile,
                    Meanwhile::Removed
                        | Meanwhile::NewerWithoutOriginal
                        | Meanwhile::NewerWithoutBoth
                ))
                .then_some((ended.id, &ended.delete_url)),
                "{case}"
            );
        }
    }
}

/// The database took nothing while that was made, and only the capture page has it.
#[test]
fn what_only_the_page_has_is_recorded_without_the_file_of_a_newer_capture() {
    for (link, has_newer) in ["none", "works", "has ended"]
        .into_iter()
        .flat_map(|link| [(link, false), (link, true)])
    {
        let has_link = link != "none";
        let case = format!("link: {link}, newer: {has_newer}");
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let recorded = local_history_capture(fixture.directory.path(), &storage);

        storage.remove_history(recorded.id).unwrap();
        let path = PathBuf::from(&recorded.local_path);
        let original = HistoryEntry { id: 0, ..recorded };
        let older = older_record(&storage, &path);
        let shown = if has_link {
            HistoryEntry {
                // The upload was over some time after the capture.
                created_at: original.created_at + 60,
                uploaded_at: original.created_at + 60,
                link: "https://public.example/original".to_owned(),
                delete_url: "https://public.example/delete/original".to_owned(),
                ..original.clone()
            }
        } else {
            original.clone()
        };

        fixture.finish_job(ProcessedUpload {
            history_warning: Some(UNSAVED.to_owned()),
            original: has_link.then(|| original.clone()),
            ..processed(shown)
        });
        let newer = has_newer.then(|| {
            let newer = HistoryEntry {
                // The upload was not over yet.
                created_at: original.created_at + 30,
                ..HistoryEntry::local("capture.png".to_owned(), 3, &path)
            };

            storage.insert_new_capture(&newer).unwrap()
        });

        if link == "works" {
            fixture.desktop.record_latest().unwrap();
        } else {
            let (endpoint, server) = fake_upload_server("200 OK", LINK_TO_ORIGINAL);

            fixture.desktop.state.latest.receipt.link_ends_at = has_link.then_some(1);
            use_custom_uploader(&mut fixture.desktop.config, endpoint);
            fixture.desktop.upload(CaptureTarget::Latest);
            work_off(&mut fixture);
            server.join().unwrap();
        }

        let receipt = &fixture.desktop.state.latest.receipt;
        let records = storage.history_page(0, 25).unwrap();
        let stored = storage.history_entry(receipt.entry_id).unwrap().unwrap();

        assert!(receipt.history_saved, "{case}");
        assert!(receipt.problems.is_empty(), "{case}");
        assert_eq!(receipt.local_path, stored.local_path, "{case}");
        assert_eq!(receipt.created_at, stored.created_at, "{case}");
        assert_eq!(stored.created_at, original.created_at, "{case}");
        assert_eq!(stored.link, "https://public.example/original", "{case}");
        assert_eq!(
            stored.delete_url, "https://public.example/delete/original",
            "{case}"
        );
        let of_file = |record: &&HistoryEntry| {
            newer.map_or(record.id != older.id, |newer| record.id == newer)
        };
        let of_file = records.iter().filter(of_file).map(|record| record.id);
        // The first link has an entry of its own once the second one is on the page.
        let count = 2 + usize::from(has_newer) + usize::from(link == "has ended");

        assert_eq!(with_file(&records), of_file.collect::<Vec<_>>(), "{case}");
        assert_eq!(records.len(), count, "{case}");
        assert_eq!(
            storage.history_entry(older.id).unwrap(),
            Some(HistoryEntry {
                local_path: String::new(),
                ..older
            }),
            "{case}"
        );
    }
}

/// The user has removed the row without a link, while the history could not take the link.
#[test]
fn a_link_without_its_first_record_does_not_say_that_the_file_is_gone() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let original = local_history_capture(fixture.directory.path(), &storage);

    show_history(&mut fixture.desktop);
    fixture.finish_job(ProcessedUpload {
        history_warning: Some(UNSAVED.to_owned()),
        original: Some(original.clone()),
        ..processed(HistoryEntry {
            id: 0,
            uploaded_at: 1,
            link: "https://public.example/original".to_owned(),
            ..original.clone()
        })
    });
    let token = row(&fixture.desktop, &original).token;

    fixture.desktop.ask_remove_history_entry(token);
    fixture.desktop.answer_confirmation(true);
    fixture.desktop.record_latest().unwrap();

    let latest = &fixture.desktop.state.latest;
    let stored = storage.history_page(0, 25).unwrap();

    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].link, "https://public.example/original");
    assert_eq!(
        (&*stored[0].local_path, &*latest.receipt.local_path),
        ("", "")
    );
    assert!(Path::new(&original.local_path).is_file());
    assert!(!latest.has_lost_its_file());
    assert!(!latest.outcome.detail.contains(LOCAL_FILE_GONE));
}

/// Something else is about to take the place of a result whose links only the page has.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Next {
    /// The file of the next capture is safe, and its upload begins.
    Saved,
    Result,
    Entry,
    /// The entry that the links belong to. The history shows it without them.
    ItsEntry,
    /// It looks as if it could be uploaded.
    ItsUpload,
    End,
}

impl Next {
    fn happen(self, fixture: &mut Fixture, its: &HistoryEntry) {
        let other = HistoryEntry {
            link: PREVIOUS_LINK.to_owned(),
            ..HistoryEntry::default()
        };
        let desktop = &mut fixture.desktop;

        match self {
            Self::Saved => fixture.begin_sending("new.png", Some(other)),

            Self::Result => fixture.finish_job(processed(other)),

            Self::Entry | Self::ItsEntry | Self::ItsUpload => {
                let is_its = |row: &&HistoryRow| row.token.entry_id == its.id;
                let mut rows = desktop.state.history.rows.iter();
                let row = rows.find(|row| is_its(row) == (self != Self::Entry));
                let token = row.unwrap().token;

                if self == Self::ItsUpload {
                    desktop.upload(CaptureTarget::Row(token));
                } else {
                    desktop.open_recent(token);
                }

                fixture.wait_for_drives();
            }

            Self::End => {
                desktop.quit_requested();
                assert!(desktop.state.confirmation.is_none());
                assert!(matches!(fixture.effects()[..], [Effect::Quit]));
                // The system calls this at the end of a session as well.
                fixture.desktop.finish_before_the_end();
            }
        }
    }
}

#[test]
fn links_that_only_the_page_has_are_recorded_before_something_else_takes_their_place() {
    for (next, is_locked) in [
        Next::Saved,
        Next::Result,
        Next::Entry,
        Next::ItsEntry,
        Next::ItsUpload,
        Next::End,
    ]
    .into_iter()
    .flat_map(|next| [(next, false), (next, true)])
    {
        let case = format!("{next:?}, locked: {is_locked}");
        let mut fixture = Fixture::with_config(|config| {
            use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
        });
        let storage = fixture.open_storage();
        let original = local_history_capture(fixture.directory.path(), &storage);

        older_record(&storage, Path::new("older.png"));
        show_history(&mut fixture.desktop);
        fixture.finish_job(ProcessedUpload {
            history_warning: Some(UNSAVED.to_owned()),
            original: Some(original.clone()),
            ..processed(HistoryEntry {
                id: 0,
                uploaded_at: 1,
                link: "https://public.example/original".to_owned(),
                delete_url: "https://public.example/delete/original".to_owned(),
                ..original.clone()
            })
        });

        // Nothing waits for a database that stays locked. The page has told to copy the links.
        let other = rusqlite::Connection::open(fixture.directory.path().join("sharer.sqlite3"));
        let other = other.unwrap();

        if is_locked {
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
        }

        next.happen(&mut fixture, &original);

        if is_locked {
            other.execute_batch("COMMIT").unwrap();
        }

        let stored = storage.history_entry(original.id).unwrap().unwrap();
        let receipt = &fixture.desktop.state.latest.receipt;
        let links = |link: &str, delete_url: &str| (link.to_owned(), delete_url.to_owned());
        let expected = if is_locked {
            links("", "")
        } else {
            links(
                "https://public.example/original",
                "https://public.example/delete/original",
            )
        };

        assert_eq!((stored.link, stored.delete_url), expected, "{case}");
        assert_eq!(stored.local_path, original.local_path, "{case}");

        // Nothing gets a second link while the first one works.
        assert_eq!(
            fixture.jobs.try_recv().is_ok(),
            next == Next::ItsUpload && is_locked,
            "{case}"
        );

        // Its own entry shows what the history has now.
        if matches!(next, Next::ItsEntry | Next::ItsUpload) {
            assert_eq!(receipt.entry_id, original.id, "{case}");
            assert_eq!(
                links(&receipt.link, &receipt.delete_url),
                expected,
                "{case}"
            );
        } else if next != Next::End {
            assert_eq!(receipt.link, PREVIOUS_LINK, "{case}");
        }
    }
}

/// It is a new entry, which none of the rows can show that are there already.
#[test]
fn links_that_are_recorded_late_appear_in_the_open_history() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let older = older_record(&storage, Path::new("older.png"));

    show_history(&mut fixture.desktop);
    fixture.finish_job(ProcessedUpload {
        history_warning: Some(UNSAVED.to_owned()),
        ..processed(HistoryEntry {
            uploaded_at: 1,
            link: "https://public.example/original".to_owned(),
            ..HistoryEntry::default()
        })
    });
    let token = row(&fixture.desktop, &older).token;

    fixture.desktop.open_recent(token);
    fixture.wait_for_drives();
    fixture.desktop.wait_for_history();

    let history = &fixture.desktop.state.history;

    for rows in [&history.rows, &history.recent] {
        let is_listed = |row: &HistoryRow| row.link == "https://public.example/original";

        assert!(rows.iter().any(is_listed));
    }
}

/// Another capture has got the name of its file, so there is nothing left to upload again.
#[test]
fn a_failed_upload_without_a_file_is_told_like_one_without_a_result() {
    let mut fixture = Fixture::new();
    let storage = fixture.open_storage();
    let original = local_history_capture(fixture.directory.path(), &storage);
    let result = travelling(
        &fixture,
        JobSource::History(original.clone()),
        ANSWERS[1],
        false,
        |_| {
            Meanwhile::Newer.happen(&storage, &original);
        },
    )
    .0;

    finish_upload(&mut fixture.desktop, result);
    let state = &fixture.desktop.state;

    assert!(state.latest.receipt.is_empty());
    assert_eq!(state.status.headline, "Upload failed");
    assert_eq!(state.latest.outcome, *state.status);
    assert_eq!(
        state.latest.ended.as_ref().map(|failure| failure.stage),
        Some(FailureStage::Upload)
    );
    assert_eq!(state.latest.unfinished(), None);
    assert!(state.failed_uploads.contains_key(&original.id));
}

#[test]
fn a_new_capture_can_be_used_while_it_travels() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
        config.behavior.auto_upload_captures = true;
    });

    show_previous_result(&mut fixture.desktop);
    queued_capture(&mut fixture, false);
    assert_eq!(fixture.desktop.state.work, Work::Saving);
    assert_eq!(fixture.desktop.state.latest.receipt.link, PREVIOUS_LINK);

    let saved = saved_capture(&fixture);

    finish_job(&mut fixture.desktop, saved);
    let state = &fixture.desktop.state;

    assert!(state.work.is_uploading());
    assert_eq!(state.job_file.as_ref().unwrap().name, "capture.png");
    assert!(state.latest.is_source && state.latest.ended.is_none());
    assert_eq!(state.latest.receipt.link, "");
    assert!(state.latest.receipt.history_saved);

    fixture.desktop.opener = |_| Ok(());
    fixture
        .desktop
        .run_file_action(CaptureTarget::Latest, LocalFileAction::Open);
    fixture.wait_for_opening();
    assert!(!fixture.desktop.state.notice.take().unwrap().failed);

    // The upload fails, and the capture stays with the reason.
    let entry = fixture.open_storage().history_page(0, 1).unwrap().remove(0);
    let failure = Failure::new(FailureStage::Upload, "no answer");

    finish_upload(
        &mut fixture.desktop,
        ProcessedUpload {
            upload_failure: Some(failure.clone()),
            ..processed(entry.clone())
        },
    );
    let state = &fixture.desktop.state;

    assert_eq!(state.latest.receipt.local_path, entry.local_path);
    assert_eq!(state.latest.receipt.upload_failure, Some(failure));
    assert_eq!(state.job_file, None);
}

#[test]
fn a_file_that_disappears_while_it_travels_is_not_offered_afterwards() {
    for is_deleted in [false, true] {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let original = local_history_capture(fixture.directory.path(), &storage);

        finish_job(
            &mut fixture.desktop,
            JobResult::FileReady {
                file: JobFile::default(),
                saved: Some(Box::new(original.clone())),
            },
        );
        take_away(&original.local_path);

        // It was deleted with another record of the same file.
        if is_deleted {
            storage.forget_deleted_file(&original.local_path).unwrap();
        }

        let mut uploaded = HistoryEntry {
            id: 0,
            link: PREVIOUS_LINK.to_owned(),
            ..original.clone()
        };

        storage
            .complete_history_upload(&original, &mut uploaded)
            .unwrap();
        finish_upload(&mut fixture.desktop, without_lost_copy(processed(uploaded)));
        let state = &fixture.desktop.state;
        let record = storage.history_page(0, 2).unwrap();

        assert_eq!(state.latest.receipt.link, PREVIOUS_LINK);
        assert_eq!(state.latest.receipt.local_path, "");
        assert_eq!(*state.status, state.latest.outcome);
        assert_eq!(record.len(), 1);
        assert_eq!(record[0].link, PREVIOUS_LINK);

        // Only the disk tells about the first one, and a drive can come back.
        let (detail, path) = if is_deleted {
            ("Link ready to copy", "")
        } else {
            let detail = "Link ready to copy. The file no longer exists";

            (detail, original.local_path.as_str())
        };

        assert_eq!(state.status.detail, detail);
        assert_eq!(record[0].local_path, path);
    }
}

/// The list says nothing about it, because pictures behind a link are not shown.
#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_capture_gives_away_no_other_file() {
    // Nobody listens there, so an attempt would end in another way.
    let nowhere = "http://127.0.0.1:9/".to_owned();

    for is_recorded in [true, false] {
        let mut fixture =
            Fixture::with_config(|config| use_custom_uploader(config, nowhere.clone()));
        let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());
        let secret = fixture.directory.path().join("secret.png");
        let link = entry.local_path.clone();

        fixture.finish_job(ProcessedUpload {
            history_warning: (!is_recorded).then(|| UNSAVED.to_owned()),
            ..processed(entry)
        });
        std::fs::write(&secret, "secret").unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        fixture.desktop.upload(CaptureTarget::Latest);
        work_off(&mut fixture);
        let receipt = &fixture.desktop.state.latest.receipt;

        assert_eq!(
            receipt.upload_failure,
            Some(Failure::new(
                FailureStage::Source,
                format!("{link} is a link that leads out of its folder")
            ))
        );
    }
}

#[test]
fn an_upload_has_a_name_as_soon_as_somebody_knows_it() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
    });
    let name = |fixture: &Fixture| {
        let file = fixture.desktop.state.job_file.as_ref();

        file.map(|file| (file.name.clone(), file.size_bytes))
    };

    fixture.desktop.upload_file(PathBuf::from("notes.txt"));
    assert_eq!(name(&fixture), Some(("notes.txt".to_owned(), 0)));
    finish_job(&mut fixture.desktop, cancelled_upload());
    assert_eq!(name(&fixture), None);

    show_previous_result(&mut fixture.desktop);
    fixture.desktop.upload_clipboard();
    assert_eq!(name(&fixture), None);
    finish_job(
        &mut fixture.desktop,
        JobResult::FileReady {
            file: JobFile {
                name: "clipboard.png".to_owned(),
                size_bytes: 7,
                ..JobFile::default()
            },
            saved: None,
        },
    );
    assert_eq!(name(&fixture), Some(("clipboard.png".to_owned(), 7)));
    assert_eq!(
        fixture.desktop.state.latest.receipt.link, PREVIOUS_LINK,
        "a file that stays where it is replaces no result"
    );
}

#[test]
fn a_result_leaves_the_answer_of_another_page_alone() {
    let mut fixture = Fixture::new();

    fixture
        .desktop
        .notify(NoticeArea::History, "Could not open the file", true);
    let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());

    fixture.finish_job(processed(entry));

    assert!(fixture.desktop.state.notice.is_some());
}
