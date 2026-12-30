//! Uploads and saved captures: what the worker does, and what the user gets to see of it.

mod changed;
mod copied;
mod files;
mod kept;
mod metadata;
mod names;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use sharer::{
    config::AppConfig,
    history::HistoryEntry,
    storage::PlatformStorage,
    upload::{UploadCancellation, UploadPayload, UploaderKind},
};

use super::support::{
    Fixture, change_record, custom_upload, entry_count, fake_upload_server, history_upload_job,
    local_history_capture, local_history_file, prepared_capture, processed, take_away,
};
use crate::app::{
    artifact::CaptureTarget,
    desktop::{Desktop, DesktopEvent, Effect},
    disk::Found,
    history::{HistoryRow, RowToken},
    job::{
        FailureStage, Job, JobCallbacks, JobResult, JobSource, ProcessedUpload, UploadProgress,
        history_writer, process_job_with_history, receive_job, without_lost_copy,
    },
    result::{SAVED, result_status},
    state::{Failure, JobFile, Notice, NoticeArea, Page, Tone, UploadWork, Work},
};

/// Upload to a server of the test and leave the clipboard alone.
fn use_custom_uploader(config: &mut AppConfig, endpoint: String) {
    config.uploader_kind = UploaderKind::Custom;
    config.uploader_url = endpoint;
    config.behavior.copy_link_after_upload = false;
}

/// Let the worker do the next job, and give its result to the controller.
fn work_off(fixture: &mut Fixture) {
    let job = fixture.jobs.try_recv().expect("there must be a job");
    let result = process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        callbacks(|_: &mut HistoryEntry, _: Option<&HistoryEntry>| None),
    );

    finish_job(
        &mut fixture.desktop,
        match result {
            Ok(upload) => JobResult::Success(Box::new(upload)),

            Err(failure) => JobResult::Error {
                failure: failure.failure,
                payload: failure.payload,
            },
        },
    );
}

/// Open the window on its history page.
fn show_history(desktop: &mut Desktop) {
    desktop.window_shown();
    desktop.show_page(Page::History);
    desktop.wait_for_history();
}

/// Load the visible page again, which gives every row a new token.
fn reload_history(desktop: &mut Desktop) {
    desktop.retry_history();
    desktop.wait_for_history();
}

fn row(desktop: &Desktop, entry: &HistoryEntry) -> HistoryRow {
    desktop
        .state
        .history
        .rows
        .iter()
        .find(|row| row.token.entry_id == entry.id)
        .cloned()
        .expect("the entry must be listed")
}

/// Ask for a history upload that must not start, and return the answer the user gets.
fn refused_upload(fixture: &mut Fixture, token: RowToken) -> Option<Notice> {
    let desktop = &mut fixture.desktop;
    let work = desktop.state.work.clone();
    let record = desktop.storage.history_entry(token.entry_id).unwrap();

    desktop.dismiss_notice();
    desktop.upload(CaptureTarget::Row(token));
    assert!(
        fixture.jobs.try_recv().is_err(),
        "a refused upload must not reach the worker"
    );
    assert_eq!(desktop.state.work, work);
    assert_eq!(
        desktop.storage.history_entry(token.entry_id).unwrap(),
        record,
        "a refused upload must not change the history"
    );

    desktop.state.notice.as_deref().cloned()
}

/// Like [`refused_upload`], for refusals that are explained on the history page.
fn refused_upload_reason(fixture: &mut Fixture, token: RowToken) -> String {
    let notice = refused_upload(fixture, token).expect("the user must learn the reason");

    assert!(notice.failed);
    assert_eq!(notice.area, NoticeArea::History);

    notice.text
}

fn finish_job(desktop: &mut Desktop, result: JobResult) {
    desktop.handle(DesktopEvent::Job(result), Instant::now());
}

/// Give the worker's result to the controller, which owns the rest of the story.
fn finish_upload(desktop: &mut Desktop, result: ProcessedUpload) {
    finish_job(desktop, JobResult::Success(Box::new(result)));
}

/// The picture inside a complete upload request.
fn sent_jpeg(request: &[u8]) -> &[u8] {
    let start = request
        .windows(2)
        .position(|part| part == b"\xff\xd8")
        .unwrap();
    let end = request
        .windows(2)
        .rposition(|part| part == b"\xff\xd9")
        .unwrap()
        + 2;

    &request[start..end]
}

type FileReady = fn(JobFile, Option<HistoryEntry>);

/// Callbacks of a worker that only the history listens to.
fn callbacks<P>(persist_history: P) -> JobCallbacks<'static, P, fn(), FileReady>
where
    P: FnMut(&mut HistoryEntry, Option<&HistoryEntry>) -> Option<String>,
{
    JobCallbacks {
        refuges: &[],
        persist_history,
        capture_complete: || {},
        file_ready: |_, _| {},
    }
}

fn cancelled_upload() -> JobResult {
    JobResult::Error {
        failure: Failure::new(FailureStage::UploadCancelled, "cancelled by the test"),
        payload: None,
    }
}

/// Take a picture of the whole screen without a screen, and return what the worker receives.
fn queued_capture(fixture: &mut Fixture, session_requirement: bool) -> Job {
    fixture.desktop.capture_screen();
    let Some(Effect::CaptureScreen(capture)) = fixture.effects().pop() else {
        panic!("a capture needs the screen");
    };
    let payload =
        UploadPayload::from_bytes(vec![1, 2, 3], "capture.png".into(), "image/png".into());

    fixture
        .desktop
        .screen_captured(*capture, Ok((payload, None)));

    receive_job(&fixture.jobs, session_requirement).unwrap()
}

/// Save a proxy preference, upload a file with it, and return what the worker receives.
fn queued_upload(fixture: &mut Fixture, saved_requirement: bool, session_requirement: bool) -> Job {
    fixture
        .desktop
        .edit_settings(|draft| draft.privacy.require_tor = saved_requirement);
    fixture.desktop.save_settings();
    assert_eq!(
        fixture.saved_config().privacy.require_tor,
        saved_requirement
    );
    fixture.desktop.upload_file(PathBuf::from("capture.png"));
    let job = receive_job(&fixture.jobs, session_requirement).unwrap();

    finish_job(&mut fixture.desktop, cancelled_upload());

    job
}

/// The record that an upload of the row would complete.
fn upload_entry(desktop: &Desktop, token: RowToken) -> HistoryEntry {
    let row = desktop.history_row(token).unwrap();
    let found = Found::at(Path::new(&row.local_path));

    match desktop.row_upload_source(row, found).unwrap() {
        JobSource::History(entry) => entry,
        _ => panic!("expected the record of the row itself"),
    }
}

#[test]
fn history_upload_uses_saved_settings_and_updates_original_without_changing_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let bytes = include_bytes!("../../../tests/fixtures/images/minnie_sdr_with_exif.jpg");
    let (endpoint, server) = fake_upload_server(
        "200 OK",
        r#"{"data":{"originalName":"capture.jpg","size":3,"link":"https://public.example/retry","deleteLink":"https://delete.example/retry-token","expiresAt":"soon"}}"#,
    );
    let capture_directory = directory.path().join("must-not-be-created");
    let mut saved = AppConfig {
        lifetime_seconds: 90,
        capture_directory: capture_directory.display().to_string(),
        ..AppConfig::default()
    };

    use_custom_uploader(&mut saved, endpoint);
    saved.behavior.onboarding_complete = true;
    saved.behavior.auto_upload_captures = false;
    saved.behavior.completion_sound = false;
    saved.privacy.remove_exif = true;
    let mut fixture = Fixture::in_directory(directory, saved, false);
    let storage = fixture.open_storage();
    let original = local_history_file(fixture.directory.path(), &storage, "capture.jpg", bytes);
    let path = Path::new(&original.local_path);
    let captures = path.parent().unwrap();

    show_history(&mut fixture.desktop);
    let local_row = row(&fixture.desktop, &original);

    fixture.desktop.upload(CaptureTarget::Row(local_row.token));
    assert!(fixture.desktop.state.work.is_uploading());
    assert_eq!(
        fixture.desktop.state.page,
        Page::Capture,
        "show progress and cancellation"
    );
    let job = receive_job(&fixture.jobs, false).unwrap();
    let result = process_job_with_history(
        job,
        &fixture.desktop.progress,
        callbacks(
            |entry: &mut HistoryEntry, original: Option<&HistoryEntry>| {
                storage
                    .complete_history_upload(original.unwrap(), entry)
                    .unwrap();
                None
            },
        ),
    )
    .unwrap();
    let request = server.join().unwrap();

    assert!(request.starts_with(b"POST /upload?time=90 HTTP/1.1\r\n"));
    assert!(
        metastrip::extract_metadata(sent_jpeg(&request))
            .unwrap()
            .exif
            .is_none()
    );
    let uploaded = result.entry.clone();

    assert_eq!(entry_count(&storage), 1);
    assert_eq!(
        storage.history_entry(original.id).unwrap().unwrap(),
        uploaded
    );
    assert_eq!(uploaded.id, original.id);
    assert_eq!(uploaded.created_at, original.created_at);
    assert_eq!(uploaded.local_path, original.local_path);
    assert_eq!(uploaded.link, "https://public.example/retry");
    assert_eq!(uploaded.delete_url, "https://delete.example/retry-token");
    assert_eq!(result.local_copy.as_deref(), Some(path));
    assert_eq!(result.copied, None);
    assert!(
        result.clipboard_warning.is_none(),
        "the saved settings leave the clipboard alone"
    );
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(captures).unwrap().count(), 1);
    assert!(!capture_directory.exists());

    fixture.desktop.tick(Instant::now());
    assert!(
        matches!(
            fixture.desktop.state.work,
            Work::Uploading(UploadWork {
                transferred: Some(_),
                cancelling: false,
                ..
            })
        ),
        "the upload is only over when the worker says so"
    );
    finish_upload(&mut fixture.desktop, result);
    assert!(!fixture.desktop.state.work.is_busy());
    assert_eq!(fixture.desktop.state.status.headline, "Uploaded");
    assert_eq!(fixture.desktop.state.latest.receipt.link, uploaded.link);
    fixture.desktop.wait_for_history();
    let uploaded_row = row(&fixture.desktop, &original);

    assert!(uploaded_row.is_uploaded());
    assert_eq!(uploaded_row.link, uploaded.link);
    assert!(refused_upload_reason(&mut fixture, uploaded_row.token).contains("already has"));
    assert!(
        refused_upload_reason(&mut fixture, local_row.token).contains("Your history has changed"),
        "a row from before the upload must not re-upload a saved link"
    );
}

#[test]
fn failed_and_cancelled_history_uploads_preserve_original_rows_files_and_local_actions() {
    for cancelled in [false, true] {
        let (endpoint, server) = if cancelled {
            ("http://127.0.0.1:1/upload".to_owned(), None)
        } else {
            let (endpoint, server) = fake_upload_server("503 Service Unavailable", "try later");

            (endpoint, Some(server))
        };
        let mut fixture = Fixture::with_config(|config| use_custom_uploader(config, endpoint));
        let storage = fixture.open_storage();
        let original = local_history_capture(fixture.directory.path(), &storage);

        show_history(&mut fixture.desktop);
        let token = row(&fixture.desktop, &original).token;

        fixture.desktop.upload(CaptureTarget::Row(token));

        if cancelled {
            fixture.desktop.cancel_upload();
            assert!(
                fixture.desktop.state.work.is_uploading(),
                "wait until the worker has stopped"
            );
        }

        let result = process_job_with_history(
            receive_job(&fixture.jobs, false).unwrap(),
            &Arc::new(UploadProgress::new()),
            callbacks(history_writer(|| Ok(fixture.open_storage()))),
        )
        .unwrap();

        if let Some(server) = server {
            server.join().unwrap();
        }

        assert_eq!(
            result.upload_failure.as_ref().unwrap().stage,
            if cancelled {
                FailureStage::UploadCancelled
            } else {
                FailureStage::Upload
            }
        );
        assert_eq!(result.entry, original);
        assert_eq!(
            result.local_copy.as_deref(),
            Some(Path::new(&original.local_path))
        );
        assert_eq!(result.copied, None);
        assert_eq!(storage.history_page(0, 25).unwrap(), vec![original.clone()]);
        assert_eq!(std::fs::read(&original.local_path).unwrap(), [1, 2, 3]);
        assert_eq!(
            std::fs::read_dir(fixture.directory.path().join("captures"))
                .unwrap()
                .count(),
            1
        );
        assert_eq!(upload_entry(&fixture.desktop, token), original);

        finish_upload(&mut fixture.desktop, result);
        assert!(!fixture.desktop.state.work.is_busy());
        let status = fixture.desktop.state.status.clone();

        if cancelled {
            assert_eq!(
                status.headline,
                result_status(false, Some(FailureStage::UploadCancelled))
            );
            assert_eq!(
                status.tone,
                Tone::Neutral,
                "a cancellation is neither a success nor a failure"
            );
        } else {
            assert_eq!(
                status.headline,
                result_status(false, Some(FailureStage::Upload))
            );
            assert_eq!(status.tone, Tone::Caution);
            assert!(status.detail.contains("try again later"), "{status:?}");
        }

        let failure = fixture.desktop.state.latest.receipt.upload_failure.as_ref();

        assert_eq!(
            failure.map(|failure| failure.details.as_deref()),
            (!cancelled).then_some(Some("HTTP 503: try later")),
            "only a failure is a problem of the result"
        );

        assert_eq!(fixture.desktop.state.latest.outcome, *status);
        fixture.desktop.wait_for_history();
        let retained = row(&fixture.desktop, &original);

        assert_eq!(retained.local_path, original.local_path);
        assert_eq!(
            upload_entry(&fixture.desktop, retained.token),
            original,
            "the same file can be uploaded again"
        );
    }
}

/// `SQLite` gives the number of a removed record to the next one. Only its name, size, and date
/// tell them apart, so a record that has all of them in common would get the links.
#[test]
fn history_upload_preserves_new_links_when_original_changes_during_upload() {
    for change in [
        "removed",
        "file gone",
        "uploaded",
        "id reused for another name",
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let concurrent = PlatformStorage::open_in(directory.path()).unwrap();
        let original = local_history_capture(directory.path(), &storage);
        let changed = RefCell::new(None);
        let (endpoint, server) = fake_upload_server(
            "200 OK",
            r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/new","deleteLink":"https://delete.example/new-token","expiresAt":"soon"}}"#,
        );
        let result = process_job_with_history(
            history_upload_job(
                original.clone(),
                endpoint,
                Arc::new(UploadCancellation::new()),
            ),
            &Arc::new(UploadProgress::new()),
            JobCallbacks {
                refuges: &[],
                persist_history: |entry: &mut HistoryEntry, original: Option<&HistoryEntry>| {
                    storage
                        .complete_history_upload(original.unwrap(), entry)
                        .unwrap();
                    None
                },
                capture_complete: || {
                    match change {
                        "removed" => concurrent.remove_history(original.id).unwrap(),

                        "file gone" => change_record(directory.path(), original.id),

                        "uploaded" => {
                            let mut other = original.clone();

                            other.link = "https://public.example/other".into();
                            other.delete_url = "https://delete.example/other-token".into();
                            concurrent
                                .complete_history_upload(&original, &mut other)
                                .unwrap();
                        }

                        "id reused for another name" => {
                            concurrent.remove_history(original.id).unwrap();
                            let mut other = original.clone();

                            other.filename = "different-capture.png".into();
                            assert_eq!(concurrent.insert_history(&other).unwrap(), original.id);
                        }

                        _ => unreachable!(),
                    }

                    *changed.borrow_mut() = concurrent.history_entry(original.id).unwrap();
                },
                file_ready: |_, _| {},
            },
        )
        .unwrap();

        server.join().unwrap();
        assert_eq!(result.entry.link, "https://public.example/new");
        assert_eq!(result.entry.delete_url, "https://delete.example/new-token");
        assert_eq!(
            storage.history_entry(result.entry.id).unwrap().unwrap(),
            result.entry
        );

        // Only the record that was uploaded meanwhile still has the file.
        assert_eq!(result.entry.local_path.is_empty(), change != "uploaded");

        if change == "file gone" {
            assert_eq!(result.entry.id, original.id, "it is still the same record");
            assert_eq!(entry_count(&storage), 1);
        } else if let Some(changed) = changed.borrow().as_ref() {
            assert_ne!(result.entry.id, changed.id);
            assert_eq!(
                storage.history_entry(changed.id).unwrap().as_ref(),
                Some(changed)
            );
            assert_eq!(entry_count(&storage), 2);
        } else {
            assert_eq!(entry_count(&storage), 1);
        }

        assert_eq!(std::fs::read(&original.local_path).unwrap(), [1, 2, 3]);
        assert_eq!(
            std::fs::read_dir(directory.path().join("captures"))
                .unwrap()
                .count(),
            1
        );
    }
}

/// A key that was typed but not saved must not stop the next capture either.
#[test]
fn an_unsaved_draft_neither_stops_an_upload_nor_changes_it() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "http://127.0.0.1:1/upload".to_owned());
        config.privacy.remove_exif = true;
    });
    let storage = fixture.open_storage();
    let original = local_history_capture(fixture.directory.path(), &storage);

    show_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &original).token;

    fixture.desktop.edit_settings(|draft| {
        draft.privacy.remove_exif = false;
        draft.uploader_url = "http://127.0.0.1:2/other".to_owned();
    });
    let draft = fixture.desktop.state.settings.draft.clone();

    fixture.desktop.upload(CaptureTarget::Row(token));
    let job = fixture.jobs.try_recv().expect("the draft is no obstacle");

    let uploader = job.upload.expect("it is an upload").uploader;

    assert_eq!(uploader.custom_url, "http://127.0.0.1:1/upload");
    assert!(job.remove_exif);

    let settings = &fixture.desktop.state.settings;

    assert!(settings.dirty);
    assert_eq!(settings.draft, draft);
    assert_eq!(settings.refusal(), "");
}

#[test]
fn history_upload_gates_reject_busy_setup_and_unanswered_questions() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "http://127.0.0.1:1/upload".to_owned());
    });
    let storage = fixture.open_storage();
    let original = local_history_capture(fixture.directory.path(), &storage);

    show_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &original).token;

    fixture.desktop.capture_screen();
    assert!(fixture.desktop.state.work.is_busy());
    assert_eq!(refused_upload(&mut fixture, token), None);
    assert_eq!(fixture.desktop.state.page, Page::History);
    let Some(Effect::CaptureScreen(capture)) = fixture.effects().pop() else {
        panic!("the running capture must have asked for the screen");
    };

    fixture
        .desktop
        .screen_captured(*capture, Err(anyhow::anyhow!("no screen in this test")));
    assert!(!fixture.desktop.state.work.is_busy());

    fixture.desktop.restart_setup();
    assert!(fixture.desktop.state.wizard.visible);
    assert_eq!(refused_upload(&mut fixture, token), None);
    fixture.desktop.skip_setup();
    assert!(!fixture.desktop.state.wizard.visible);

    fixture.desktop.ask_remove_history_entry(token);
    assert!(fixture.desktop.state.confirmation.is_some());
    assert_eq!(refused_upload(&mut fixture, token), None);
    fixture.desktop.answer_confirmation(false);

    assert_eq!(
        storage.history_entry(original.id).unwrap().as_ref(),
        Some(&original)
    );
    fixture.desktop.upload(CaptureTarget::Row(token));
    assert!(
        fixture.jobs.try_recv().is_ok(),
        "nothing else may have kept the upload from starting"
    );
}

#[test]
fn history_upload_gates_reject_stale_and_missing_sources() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "http://127.0.0.1:1/upload".to_owned());
    });
    let storage = fixture.open_storage();
    let original = local_history_capture(fixture.directory.path(), &storage);

    show_history(&mut fixture.desktop);
    let stale = row(&fixture.desktop, &original).token;

    reload_history(&mut fixture.desktop);
    assert!(
        refused_upload_reason(&mut fixture, stale).contains("Your history has changed"),
        "stale generation must not upload"
    );
    let token = row(&fixture.desktop, &original).token;

    take_away(&original.local_path);
    std::fs::create_dir(&original.local_path).unwrap();
    assert!(
        refused_upload_reason(&mut fixture, token).contains("no longer exists"),
        "directories must not upload"
    );
    std::fs::remove_dir(&original.local_path).unwrap();
    std::fs::write(&original.local_path, [1, 2, 3]).unwrap();
    reload_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &original).token;

    change_record(fixture.directory.path(), original.id);
    assert!(
        refused_upload_reason(&mut fixture, token).contains("Your history has changed"),
        "changed local path must not upload"
    );
    reload_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &original).token;

    assert!(
        refused_upload_reason(&mut fixture, token).contains("no local file"),
        "entries without local paths must not upload"
    );
    let mut removed = original.clone();

    removed.id = storage.insert_history(&removed).unwrap();
    reload_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &removed).token;

    storage.remove_history(removed.id).unwrap();
    assert!(
        refused_upload_reason(&mut fixture, token).contains("Your history has changed"),
        "removed entries must not upload"
    );
    let newer = HistoryEntry {
        created_at: removed.created_at + 1,
        ..removed.clone()
    };

    assert_eq!(storage.insert_new_capture(&newer).unwrap(), removed.id);
    assert!(
        refused_upload_reason(&mut fixture, token).contains("Your history has changed"),
        "the next capture can have the number and the path of a removed one"
    );
    storage.remove_history(removed.id).unwrap();
    let mut uploaded = original.clone();

    uploaded.id = storage.insert_history(&uploaded).unwrap();
    reload_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &uploaded).token;
    let local = uploaded.clone();

    uploaded.link = "https://public.example/already-uploaded".into();
    storage
        .complete_history_upload(&local, &mut uploaded)
        .unwrap();
    assert!(!row(&fixture.desktop, &uploaded).is_uploaded());
    assert!(
        refused_upload_reason(&mut fixture, token).contains("Your history has changed"),
        "a cached local row must not re-upload a saved link"
    );
    reload_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &uploaded).token;

    assert!(
        refused_upload_reason(&mut fixture, token).contains("already has a public link"),
        "uploaded entries must not upload"
    );
}

#[test]
fn an_upload_after_a_cancelled_one_starts_from_the_beginning() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
    });

    fixture.desktop.upload_file(PathBuf::from("capture.png"));
    let cancelled = fixture.jobs.try_recv().unwrap();

    assert!(!cancelled.cancellation.is_cancelled());
    fixture.desktop.progress.update(3, 4);
    fixture.desktop.tick(Instant::now());
    fixture.desktop.cancel_upload();
    assert!(cancelled.cancellation.is_cancelled());

    // The rest was on its way already. The user still waits for the cancellation, not for a link.
    fixture.desktop.progress.update(4, 4);
    fixture.desktop.tick(Instant::now());
    assert_eq!(fixture.desktop.state.status.headline, "Canceling upload…");
    assert!(!fixture.desktop.state.status.detail.contains("server"));
    finish_job(&mut fixture.desktop, cancelled_upload());

    fixture.desktop.upload_file(PathBuf::from("capture.png"));
    let retry = fixture.jobs.try_recv().unwrap();

    assert!(
        !retry.cancellation.is_cancelled(),
        "an old cancellation must not stop the next upload"
    );
    fixture.desktop.tick(Instant::now());
    assert_eq!(
        fixture.desktop.state.work,
        Work::Uploading(UploadWork::default()),
        "the progress of the last upload must not be shown again"
    );
}

#[test]
fn a_saved_capture_shows_its_upload_and_can_be_cancelled_then() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
        config.behavior.auto_upload_captures = true;
        config.behavior.save_captures = true;
    });
    let job = queued_capture(&mut fixture, false);

    assert_eq!(fixture.desktop.state.work, Work::Saving);
    fixture.desktop.tick(Instant::now());
    assert_eq!(
        fixture.desktop.state.work,
        Work::Saving,
        "nothing is sent before the local copy is safe"
    );

    fixture.desktop.progress.start();
    fixture.desktop.tick(Instant::now());
    assert_eq!(
        fixture.desktop.state.work,
        Work::Uploading(UploadWork::default())
    );
    assert_eq!(fixture.desktop.state.status.headline, "Uploading…");

    fixture.desktop.progress.update(3, 3);
    fixture.desktop.tick(Instant::now());
    assert!(
        fixture
            .desktop
            .state
            .status
            .detail
            .contains("Waiting for the host")
    );

    fixture.desktop.cancel_upload();
    assert!(job.cancellation.is_cancelled());
}

#[test]
fn a_second_request_opens_no_second_file_dialog() {
    let asks = |fixture: &mut Fixture| {
        fixture.desktop.choose_file();
        fixture
            .effects()
            .iter()
            .filter(|effect| matches!(effect, Effect::PickUploadFile(_)))
            .count()
    };
    let mut fixture = Fixture::with_config(|config| {
        config.uploader_kind = UploaderKind::Litterbox;
    });
    let host = fixture.desktop.config().upload_target();
    let answers = [
        Ok(Some(PathBuf::from("notes.txt"))),
        Ok(None),
        Err(anyhow::anyhow!("there is no portal")),
    ];

    for answer in answers {
        assert_eq!(asks(&mut fixture), 1);
        assert_eq!(asks(&mut fixture), 0);
        fixture.desktop.file_chosen(answer, &host);

        if fixture.jobs.try_recv().is_ok() {
            finish_job(&mut fixture.desktop, cancelled_upload());
        }

        fixture.effects();
    }

    // The tray opens one that belongs to no window, so it is still waited for. One of the window
    // itself counts as closed without a choice, see `while_open`.
    assert_eq!(asks(&mut fixture), 1);
    fixture.desktop.window_shown();
    fixture.desktop.window_closed();
    fixture.effects();
    fixture.desktop.choose_file();
    assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));
    assert_eq!(
        fixture.desktop.state.notice.as_ref().unwrap().text,
        "The file dialog is already open. It may be behind another window."
    );
    fixture.desktop.file_chosen(Ok(None), &host);
    assert_eq!(fixture.desktop.state.notice, None);
    assert_eq!(asks(&mut fixture), 1);
}

#[test]
fn a_desktop_without_a_file_dialog_is_named_as_the_reason() {
    let mut fixture = Fixture::new();

    let host = fixture.desktop.config().upload_target();

    fixture.desktop.choose_file();
    fixture.effects();
    fixture
        .desktop
        .file_chosen(Err(anyhow::anyhow!("there is no portal")), &host);

    let notice = fixture.desktop.state.notice.clone().unwrap();

    assert!(notice.failed);
    assert!(notice.text.contains("xdg-desktop-portal"), "{notice:?}");
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn a_file_chosen_after_something_else_started_is_refused_with_a_reason() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
    });

    fixture.desktop.choose_file();
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::PickUploadFile(_)]
    ));

    // The dialog does not block the application, so a global shortcut still works.
    fixture.desktop.upload_clipboard();
    let running = fixture.jobs.try_recv().unwrap();

    assert!(matches!(running.source, JobSource::Clipboard));
    let work = fixture.desktop.state.work.clone();
    let status = fixture.desktop.state.status.clone();

    fixture.desktop.upload_file(PathBuf::from("capture.png"));
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(fixture.desktop.state.work, work);
    assert_eq!(fixture.desktop.state.status, status);
    let notice = fixture
        .desktop
        .state
        .notice
        .clone()
        .expect("a chosen file must not disappear silently");

    assert!(notice.failed);
    assert_eq!(notice.area, NoticeArea::Application);
    assert!(notice.text.contains("was not uploaded"));

    finish_job(&mut fixture.desktop, cancelled_upload());
    fixture.desktop.upload_file(PathBuf::from("capture.png"));
    assert!(matches!(
        fixture.jobs.try_recv().unwrap().source,
        JobSource::File(_)
    ));
    assert_eq!(fixture.desktop.state.notice, None);
}

/// Ask for an upload that still waits for its drive afterwards.
fn upload_slowly(fixture: &mut Fixture, target: CaptureTarget) {
    fixture.desktop.patience = Duration::ZERO;
    fixture.desktop.upload(target);

    // Now and then the drive is quick enough even for that.
    while !fixture.desktop.is_asking_a_drive() {
        fixture.jobs.try_recv().unwrap();
        finish_job(&mut fixture.desktop, cancelled_upload());
        fixture.desktop.upload(target);
    }
}

#[test]
fn a_slow_upload_goes_only_to_the_host_that_was_there_when_it_was_asked_for() {
    for (host, is_uploaded) in [
        (UploaderKind::Litterbox, true),
        (UploaderKind::Catbox, false),
    ] {
        for is_latest in [true, false] {
            let mut fixture =
                Fixture::with_config(|config| config.uploader_kind = UploaderKind::Litterbox);
            let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());

            fixture.finish_job(processed(entry.clone()));
            show_history(&mut fixture.desktop);
            let target = if is_latest {
                CaptureTarget::Latest
            } else {
                CaptureTarget::Row(row(&fixture.desktop, &entry).token)
            };

            upload_slowly(&mut fixture, target);
            let desktop = &mut fixture.desktop;

            let mut config = desktop.config().clone();

            config.uploader_kind = host;
            desktop.apply_settings(config).unwrap();

            while desktop.is_asking_a_drive() {
                desktop.hear_drives();
                std::thread::yield_now();
            }

            let notice = desktop.state.notice.as_ref();

            assert_eq!(fixture.jobs.try_recv().is_ok(), is_uploaded);
            assert_eq!(
                notice.map(|notice| notice.text.as_str()),
                (!is_uploaded).then_some(
                    "Could not upload the file: The upload host has changed. Start the upload \
                     again."
                )
            );
        }
    }
}

#[test]
fn a_chosen_file_goes_only_to_the_host_that_was_there_when_the_dialog_opened() {
    let private = "https://private.example/upload";
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, private.to_owned());
    });
    let path = PathBuf::from("notes.txt");

    fixture.desktop.choose_file();
    let effects = fixture.effects();
    let [Effect::PickUploadFile(host)] = effects.as_slice() else {
        panic!("a file comes from a dialog, and not from {effects:?}");
    };
    let desktop = &mut fixture.desktop;

    use_custom_uploader(
        &mut desktop.config,
        "https://public.example/upload".to_owned(),
    );
    desktop.file_chosen(Ok(Some(path.clone())), host);
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(
        desktop.state.notice.as_ref().unwrap().text,
        "The upload host has changed. Start the upload again."
    );

    // Everything else is as it is now.
    use_custom_uploader(&mut desktop.config, private.to_owned());
    desktop.config.privacy.remove_exif = true;
    desktop.file_chosen(Ok(Some(path)), host);
    let job = fixture.jobs.try_recv().unwrap();

    assert!(job.remove_exif);
    assert_eq!(job.upload.unwrap().uploader.custom_url, private);
}

#[test]
fn history_upload_rechecks_missing_files_in_worker_and_enforces_session_proxy() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "http://127.0.0.1:1/upload".to_owned());
    });
    let storage = fixture.open_storage();
    let original = local_history_capture(fixture.directory.path(), &storage);

    show_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &original).token;

    fixture.desktop.upload(CaptureTarget::Row(token));
    let job = receive_job(&fixture.jobs, true).unwrap();

    assert!(job.upload.as_ref().unwrap().require_tor);
    take_away(&original.local_path);
    let error = process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        callbacks(|_: &mut HistoryEntry, _: Option<&HistoryEntry>| {
            panic!("missing local files must not change history")
        }),
    )
    .unwrap_err();

    assert_eq!(error.failure.stage, FailureStage::Source);
    assert_eq!(
        storage.history_entry(original.id).unwrap().as_ref(),
        Some(&original)
    );
    assert_eq!(entry_count(&storage), 1);
}

#[test]
fn worker_enforces_the_session_requirement_for_every_queued_upload() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
        config.behavior.auto_upload_captures = true;
    });

    // Both initial settings and later edits can produce jobs without the saved Tor preference.
    for saved_requirement in [false, true, false] {
        assert!(
            queued_upload(&mut fixture, saved_requirement, true)
                .upload
                .unwrap()
                .require_tor
        );
    }

    assert!(!fixture.desktop.config().privacy.require_tor);
    assert!(
        queued_capture(&mut fixture, true)
            .upload
            .unwrap()
            .require_tor,
        "captures are uploaded without asking again, so they need the proxy as well"
    );
}

#[test]
fn normal_sessions_preserve_each_jobs_tor_preference_and_local_captures() {
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, "https://uploads.example.test/upload".to_owned());
    });

    for saved_requirement in [false, true] {
        assert_eq!(
            queued_upload(&mut fixture, saved_requirement, false)
                .upload
                .unwrap()
                .require_tor,
            saved_requirement
        );
    }

    assert!(
        queued_capture(&mut fixture, true).upload.is_none(),
        "a proxy requirement must not turn a local capture into an upload"
    );
}

#[test]
fn session_requirement_does_not_change_saved_settings() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = AppConfig {
        capture_directory: directory.path().join("captures").display().to_string(),
        ..AppConfig::default()
    };

    use_custom_uploader(
        &mut config,
        "https://uploads.example.test/upload".to_owned(),
    );
    config.behavior.onboarding_complete = true;
    config.behavior.completion_sound = false;
    let mut fixture = Fixture::in_directory(directory, config, true);

    assert!(fixture.desktop.proxy_is_forced());
    fixture.desktop.upload_file(PathBuf::from("capture.png"));
    assert!(
        receive_job(&fixture.jobs, true)
            .unwrap()
            .upload
            .unwrap()
            .require_tor
    );
    finish_job(&mut fixture.desktop, cancelled_upload());

    // An unrelated settings save must not persist the session-only override.
    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = true);
    fixture.desktop.save_settings();
    let saved = fixture.saved_config();

    assert!(saved.behavior.completion_sound, "the edit must be saved");
    assert!(!saved.privacy.require_tor);
    assert!(!fixture.desktop.config().privacy.require_tor);
    assert!(!fixture.desktop.state.settings.draft.privacy.require_tor);
}

#[test]
fn capture_completion_is_reported_before_local_persistence() {
    let directory = tempfile::tempdir().unwrap();
    let capture_complete = Cell::new(false);
    let job = Job {
        source: JobSource::Prepared {
            payload: UploadPayload::from_bytes(
                vec![1, 2, 3],
                "capture.png".to_owned(),
                "image/png".to_owned(),
            ),
            warning: None,
            save_directory: Some(directory.path().to_owned()),
            is_unanswered: false,
        },
        upload: None,
        shown: None,
        remove_exif: false,
        copy_image: false,
        cancellation: Arc::new(UploadCancellation::new()),
    };

    process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        JobCallbacks {
            refuges: &[],
            persist_history: |_entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| {
                assert!(capture_complete.get());
                None
            },
            capture_complete: || capture_complete.set(true),
            file_ready: |_, _| {},
        },
    )
    .unwrap();

    assert!(capture_complete.get());
}

#[test]
fn capture_completion_is_reported_when_preparation_fails() {
    let capture_complete = Cell::new(false);
    let job = Job {
        source: JobSource::File(PathBuf::from("missing-capture-source")),
        upload: None,
        shown: None,
        remove_exif: false,
        copy_image: false,
        cancellation: Arc::new(UploadCancellation::new()),
    };

    assert!(
        process_job_with_history(
            job,
            &Arc::new(UploadProgress::new()),
            JobCallbacks {
                refuges: &[],
                persist_history: |_entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| None,
                capture_complete: || capture_complete.set(true),
                file_ready: |_, _| {},
            },
        )
        .is_err()
    );
    assert!(capture_complete.get());
}

#[test]
fn completed_upload_and_local_copy_are_both_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let (endpoint, server) = fake_upload_server(
        "200 OK",
        r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/capture","deleteLink":"https://delete.example/SENSITIVE-CAPABILITY","expiresAt":"soon"}}"#,
    );
    let mut persisted = false;
    let result = process_job_with_history(
        prepared_capture(
            directory.path(),
            custom_upload(endpoint),
            Arc::new(UploadCancellation::new()),
        ),
        &Arc::new(UploadProgress::new()),
        callbacks(
            |entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| {
                persisted = true;
                entry.id = 7;
                None
            },
        ),
    )
    .unwrap();

    server.join().unwrap();
    assert!(persisted);
    assert_eq!(result.entry.id, 7);
    assert_eq!(result.entry.link, "https://public.example/capture");
    assert!(result.entry.local_path.ends_with("capture.png"));
    assert!(result.upload_failure.is_none());
}

#[test]
fn upload_without_clipboard_copy_retains_local_save_failure() {
    let directory = tempfile::tempdir().unwrap();
    let not_a_directory = directory.path().join("capture-root");

    std::fs::write(&not_a_directory, b"not a directory").unwrap();
    let (endpoint, server) = fake_upload_server(
        "200 OK",
        r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/capture","deleteLink":"https://public.example/delete/fake-token","expiresAt":"soon"}}"#,
    );
    let mut upload = custom_upload(endpoint);

    upload.copy_link = false;
    let result = process_job_with_history(
        prepared_capture(
            &not_a_directory,
            upload,
            Arc::new(UploadCancellation::new()),
        ),
        &Arc::new(UploadProgress::new()),
        callbacks(|_entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| None),
    )
    .unwrap();

    server.join().unwrap();
    assert_eq!(result.entry.link, "https://public.example/capture");
    assert_eq!(result.entry.local_path, "");
    assert!(result.local_copy.is_none());
    assert_eq!(result.capture_warnings, [""; 0]);
    assert_eq!(result.copied, None);
    assert!(result.clipboard_warning.is_none());
    assert!(result.upload_failure.is_none());
    let refused = result.refused_folder.clone().unwrap();

    let mut fixture = Fixture::new();

    finish_upload(&mut fixture.desktop, result);
    let status = &fixture.desktop.state.status;

    assert_eq!(status.headline, "Uploaded");
    assert!(
        status.detail.contains(&refused.to_string()),
        "a working link must not hide that the local copy is missing"
    );
    assert!(!status.detail.contains("instead"), "no folder has it");
    assert_eq!(fixture.desktop.state.held.len(), 1, "it can still get one");
}

#[test]
fn a_capture_that_is_lost_twice_names_both_reasons() {
    let directory = tempfile::tempdir().unwrap();
    let not_a_directory = directory.path().join("capture-root");

    std::fs::write(&not_a_directory, b"not a directory").unwrap();
    let (endpoint, server) = fake_upload_server("500 Internal Server Error", "server unavailable");
    let failure = process_job_with_history(
        prepared_capture(
            &not_a_directory,
            custom_upload(endpoint),
            Arc::new(UploadCancellation::new()),
        ),
        &Arc::new(UploadProgress::new()),
        callbacks(|_entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| None),
    )
    .unwrap_err();

    server.join().unwrap();
    let failure = failure.failure;

    assert_eq!(failure.stage, FailureStage::Upload);
    assert!(
        failure.reason.contains(". Not saved in "),
        "{}",
        failure.reason
    );
    assert!(failure.details.unwrap().contains("500"));
}

#[test]
fn failed_upload_after_local_save_keeps_a_local_history_result() {
    let directory = tempfile::tempdir().unwrap();
    let (endpoint, server) = fake_upload_server("503 Service Unavailable", "try later");
    let mut persisted = false;
    let result = process_job_with_history(
        prepared_capture(
            directory.path(),
            custom_upload(endpoint),
            Arc::new(UploadCancellation::new()),
        ),
        &Arc::new(UploadProgress::new()),
        callbacks(
            |entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| {
                persisted = true;
                entry.id = 8;
                None
            },
        ),
    )
    .unwrap();

    server.join().unwrap();
    assert!(persisted);
    assert_eq!(result.entry.id, 8);
    assert_eq!(result.entry.link, "");
    assert!(Path::new(&result.entry.local_path).is_file());
    assert_eq!(result.upload_failure.unwrap().stage, FailureStage::Upload);
}

#[test]
fn a_record_has_the_name_that_its_file_got() {
    let directory = tempfile::tempdir().unwrap();
    let save = || {
        let mut job = prepared_capture(
            directory.path(),
            custom_upload(String::new()),
            Arc::new(UploadCancellation::new()),
        );

        job.upload = None;

        process_job_with_history(
            job,
            &Arc::new(UploadProgress::new()),
            callbacks(|_entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| None),
        )
        .unwrap()
        .entry
    };

    for name in ["capture.png", "capture-1.png"] {
        let entry = save();

        assert_eq!(entry.filename, name);
        assert_eq!(
            Path::new(&entry.local_path).file_name(),
            Some(name.as_ref())
        );
    }
}

#[test]
fn cancelled_upload_after_local_save_keeps_a_local_history_result() {
    let directory = tempfile::tempdir().unwrap();
    let cancellation = Arc::new(UploadCancellation::new());

    cancellation.cancel();
    let result = process_job_with_history(
        prepared_capture(
            directory.path(),
            custom_upload("http://127.0.0.1:1/upload".to_owned()),
            cancellation,
        ),
        &Arc::new(UploadProgress::new()),
        callbacks(|_entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| None),
    )
    .unwrap();

    assert!(Path::new(&result.entry.local_path).is_file());
    assert_eq!(
        result.upload_failure.unwrap().stage,
        FailureStage::UploadCancelled
    );
}

/// A server that takes the complete request and hangs up without a word. Returns the request.
fn silent_upload_server() -> (String, std::thread::JoinHandle<Vec<u8>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || crate::command_tests::receive_upload(&listener).1);

    (endpoint, server)
}

/// Nobody may read "Not public" about a file that the host has.
#[test]
fn an_upload_without_an_answer_is_remembered_as_perhaps_public() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let original = local_history_capture(directory.path(), &storage);
    let run = |job: Job| {
        let persist_history = history_writer(|| PlatformStorage::open_in(directory.path()));

        process_job_with_history(
            job,
            &Arc::new(UploadProgress::new()),
            callbacks(persist_history),
        )
        .unwrap()
    };
    let idle = || Arc::new(UploadCancellation::new());

    assert!(!original.is_unanswered());

    // A record of the history, and a capture that was saved just before.
    let (endpoint, server) = silent_upload_server();
    let from_history = run(history_upload_job(original.clone(), endpoint, idle()));

    server.join().unwrap();
    let (endpoint, server) = silent_upload_server();
    let captured = run(prepared_capture(
        directory.path(),
        custom_upload(endpoint),
        idle(),
    ));

    server.join().unwrap();

    for result in [&from_history, &captured] {
        let failure = result.upload_failure.as_ref().unwrap();
        let stored = storage.history_entry(result.entry.id).unwrap().unwrap();

        assert_eq!(failure.stage, FailureStage::UploadUnanswered);
        assert!(stored.is_unanswered());
        assert_eq!(stored, result.entry);
    }

    assert_eq!(from_history.entry.id, original.id);
    assert_eq!(from_history.entry.created_at, original.created_at);

    // Another attempt that gets its link settles the matter.
    let (endpoint, server) = fake_upload_server(
        "200 OK",
        r#"{"data":{"originalName":"capture.png","size":3,"link":"https://files.example/a","deleteLink":"","expiresAt":""}}"#,
    );
    let answered = run(history_upload_job(from_history.entry, endpoint, idle()));

    server.join().unwrap();
    assert_eq!(answered.entry.id, original.id);
    assert_eq!(answered.entry.link, "https://files.example/a");
    assert!(!answered.was_unwanted);
}

/// The link is the only way to the file, so it is kept, but it is not on the clipboard.
#[test]
fn an_upload_that_was_canceled_too_late_keeps_its_links_and_says_so() {
    let mut fixture = Fixture::new();
    let entry = HistoryEntry {
        id: 7,
        link: "https://files.example/a".to_owned(),
        delete_url: "https://files.example/delete/a".to_owned(),
        ..HistoryEntry::default()
    };

    fixture.desktop.upload_clipboard();
    finish_upload(
        &mut fixture.desktop,
        ProcessedUpload {
            was_unwanted: true,
            ..processed(entry)
        },
    );
    let state = &fixture.desktop.state;

    assert_eq!(state.status.headline, "Uploaded");
    assert_eq!(state.status.tone, Tone::Caution);
    assert_eq!(
        state.status.detail,
        "The host had the whole file before you canceled"
    );
    assert_eq!(
        state.latest.receipt.delete_url,
        "https://files.example/delete/a"
    );
    assert_eq!(
        state.latest.receipt.problems,
        std::slice::from_ref(&state.status.detail)
    );
}

#[test]
fn a_canceled_upload_can_stop_waiting_for_a_host_that_has_everything() {
    let mut fixture = Fixture::new();

    fixture.upload_clipboard();
    let job = fixture.jobs.try_recv().unwrap();

    fixture.desktop.cancel_upload();
    assert!(job.cancellation.is_cancelled());

    // Nothing was sent yet, so the first press is enough.
    fixture.desktop.cancel_upload();
    assert!(!job.cancellation.is_abandoned());

    fixture.desktop.progress.start();
    fixture.desktop.progress.update(3, 3);
    fixture.desktop.tick(Instant::now());
    assert!(
        fixture
            .desktop
            .state
            .status
            .detail
            .starts_with("The host has the whole file")
    );
    fixture.desktop.cancel_upload();
    assert!(job.cancellation.is_abandoned());
}

#[test]
fn local_copy_failure_is_reported_as_a_save_failure() {
    let directory = tempfile::tempdir().unwrap();
    let not_a_directory = directory.path().join("capture-root");

    std::fs::write(&not_a_directory, b"not a directory").unwrap();
    let job = Job {
        source: JobSource::Prepared {
            payload: UploadPayload::from_bytes(
                vec![1, 2, 3],
                "capture.png".to_owned(),
                "image/png".to_owned(),
            ),
            warning: None,
            save_directory: Some(not_a_directory),
            is_unanswered: false,
        },
        upload: None,
        shown: None,
        remove_exif: false,
        copy_image: false,
        cancellation: Arc::new(UploadCancellation::new()),
    };
    let error = process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        callbacks(
            |_entry: &mut HistoryEntry, _original: Option<&HistoryEntry>| {
                panic!("failed saves must not be persisted")
            },
        ),
    )
    .unwrap_err();

    assert_eq!(error.failure.stage, FailureStage::Save);
}

#[test]
fn result_and_error_labels_match_the_completed_stage() {
    assert_eq!(FailureStage::Capture.status(), "Capture failed");
    assert_eq!(FailureStage::Save.status(), "Save failed");
    assert_eq!(FailureStage::Settings.status(), "Settings incomplete");
    assert_eq!(FailureStage::Upload.status(), "Upload failed");
    assert_eq!(
        result_status(false, Some(FailureStage::UploadCancelled)),
        format!("{SAVED}, upload canceled")
    );
    assert_eq!(
        result_status(false, Some(FailureStage::UploadTimedOut)),
        format!("{SAVED}, upload timed out")
    );
    assert_eq!(
        result_status(false, Some(FailureStage::Upload)),
        format!("{SAVED}, upload failed")
    );
}
