//! What is known about the file of an upload while it travels.

use super::*;
#[cfg(unix)]
use crate::app::tests::support::UNSAVED;
use crate::app::{
    history::LocalFileAction,
    state::{Failure, JobFile, Latest, Receipt},
    tests::support::{entry_count, processed},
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
    let persist_history = history_writer(&job.source, || Ok(fixture.open_storage()));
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
    for travels in [false, true] {
        let mut fixture = Fixture::new();
        let storage = fixture.open_storage();
        let folder = fixture.directory.path().join("captures");
        let capture = || Job {
            upload: None,
            ..prepared_capture(
                &folder,
                custom_upload(String::new()),
                Arc::new(UploadCancellation::new()),
            )
        };
        let first = worked_off(&fixture, capture()).entry;
        let mut old = HistoryEntry {
            link: PREVIOUS_LINK.to_owned(),
            delete_url: "https://public.example/delete/previous".to_owned(),
            uploaded_at: 1,
            ..first.clone()
        };

        storage.complete_history_upload(&first, &mut old).unwrap();
        show_history(&mut fixture.desktop);
        take_away(&old.local_path);
        let result = worked_off(&fixture, capture());
        let new = result.entry.clone();

        assert_eq!(new.local_path, old.local_path);
        finish_job(
            &mut fixture.desktop,
            if travels {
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

        for moment in ["before the page is loaded again", "after that"] {
            let row = row(desktop, &old);

            assert!(!row.has_local_file(), "{moment}");
            assert_eq!(row.link, old.link);
            assert_eq!(row.delete_link, old.delete_url);
            desktop.ask_delete_local_file(row.token);
            assert!(desktop.state.confirmation.is_none(), "{moment}");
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

/// The database refuses the first record. During the upload somebody takes the file away, and
/// another capture gets its name.
#[test]
fn a_record_that_comes_late_takes_no_file_from_a_newer_capture() {
    let fixture = Fixture::new();
    let storage = fixture.open_storage();
    let job = prepared_capture(
        fixture.directory.path(),
        custom_upload(String::new()),
        Arc::new(UploadCancellation::new()),
    );
    let mut is_locked = true;
    let mut persist_history = history_writer(&job.source, || {
        anyhow::ensure!(!std::mem::take(&mut is_locked), "locked");

        Ok(fixture.open_storage())
    });
    let mut entry = HistoryEntry::local("capture.png".to_owned(), 3, Path::new("/x/capture.png"));

    assert_eq!(
        persist_history(&mut entry, None).as_deref(),
        Some("History entry could not be saved: locked")
    );
    let newer = storage.insert_new_capture(&entry).unwrap();

    entry.link = PREVIOUS_LINK.to_owned();
    assert_eq!(persist_history(&mut entry, None), None);
    assert_eq!(
        storage.history_entry(newer).unwrap().unwrap().local_path,
        entry.local_path
    );
    assert_eq!(storage.history_entry(entry.id).unwrap(), Some(entry));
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
        assert_eq!(
            state.status.detail,
            "Link ready to copy. The file no longer exists"
        );
        assert_eq!(record.len(), 1, "it is still the same record");
        assert_eq!(record[0].link, PREVIOUS_LINK);
        assert_eq!(record[0].local_path, original.local_path);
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
