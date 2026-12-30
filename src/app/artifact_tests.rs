//! Actions for the latest capture, and what has to survive when something goes wrong.

use std::{
    cell::Cell,
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use sharer::{
    history::HistoryEntry,
    upload::{UploadCancellation, UploaderKind},
};

use super::{
    artifact::CaptureTarget,
    history::LocalFileAction,
    job::{
        FailureStage, Job, JobCallbacks, JobSource, ProcessedUpload, UploadProgress,
        process_job_with_history,
    },
    result::{LOCAL_FILE_GONE, SAVED, result_status},
    state::{Failure, NoticeArea, RecordingWork, Work},
    tests::support::{
        Fixture, UNSAVED, change_record, custom_upload, entry_count, local_history_file, png,
        processed, take_away, thumbnail, upload_source_of_latest,
    },
};

const PREVIOUS_LINK: &str = "https://public.example/previous";
const PREVIOUS_DELETION: &str = "https://delete.example/previous-private-capability";

/// The latest capture was saved on this computer and is listed in the history.
fn local_capture(bytes: &[u8]) -> (Fixture, HistoryEntry) {
    let mut fixture = Fixture::with_config(|config| config.uploader_kind = UploaderKind::Litterbox);
    let entry = local_history_file(
        fixture.directory.path(),
        &fixture.open_storage(),
        "capture.png",
        bytes,
    );

    fixture.finish_job(processed(entry.clone()));
    (fixture, entry)
}

/// Like [`local_capture`], with its picture on screen.
fn visible_capture() -> (Fixture, HistoryEntry) {
    let (mut fixture, entry) = local_capture(&png(4, 3, [40, 180, 200, 255]));

    fixture.desktop.window_shown();
    fixture.wait_for_preview();
    (fixture, entry)
}

/// `entry` was uploaded, but its links exist nowhere except on screen.
fn show_unsaved_upload(fixture: &mut Fixture, entry: &HistoryEntry) {
    fixture.finish_job(ProcessedUpload {
        history_warning: Some(UNSAVED.to_owned()),
        ..processed(HistoryEntry {
            id: 0,
            link: PREVIOUS_LINK.to_owned(),
            delete_url: PREVIOUS_DELETION.to_owned(),
            ..entry.clone()
        })
    });
    fixture.wait_for_preview();
}

/// A newer attempt is running or has failed, and the links are still there.
fn assert_unsaved_upload_is_previous(fixture: &Fixture, entry: &HistoryEntry) {
    let state = &fixture.desktop.state;

    assert!(state.work.is_busy() || state.latest.ended.is_some());
    assert_unsaved_upload_is_kept(fixture, entry);
}

fn assert_unsaved_upload_is_kept(fixture: &Fixture, entry: &HistoryEntry) {
    let latest = &fixture.desktop.state.latest;

    assert_eq!(latest.outcome.headline, "Uploaded");
    assert_eq!(
        latest.outcome.detail,
        format!("Link ready to copy. {SAVED}. {UNSAVED}")
    );
    assert_eq!(latest.receipt.link, PREVIOUS_LINK);
    assert_eq!(latest.receipt.delete_url, PREVIOUS_DELETION);
    assert_eq!(latest.receipt.local_path, entry.local_path);
    assert!(!latest.receipt.history_saved);
}

fn upload_failure(message: &'static str) -> Failure {
    Failure::new(FailureStage::Upload, message)
}

/// The refusal that is shown next to the latest result.
fn refusal(fixture: &Fixture) -> &str {
    let notice = fixture.desktop.state.notice.as_ref().unwrap();

    assert_eq!(notice.area, NoticeArea::Latest);
    assert!(notice.failed);
    &notice.text
}

fn choose_uploader(fixture: &mut Fixture, kind: UploaderKind) {
    fixture.desktop.edit_settings(|draft| {
        draft.uploader_kind = kind;
        draft.uploader_url.clear();
    });
    fixture.desktop.save_settings();
    assert_eq!(fixture.desktop.config().uploader_kind, kind);
}

#[test]
fn latest_upload_reuses_history_and_honors_busy_onboarding_and_invalid_settings() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);
    let refuses = |fixture: &mut Fixture, gate: &str| {
        fixture.desktop.upload(CaptureTarget::Latest);
        assert!(fixture.jobs.try_recv().is_err(), "{gate}");
        assert_eq!(
            fixture.desktop.state.latest.receipt.local_path, entry.local_path,
            "{gate}"
        );
    };

    fixture.desktop.upload_clipboard();
    fixture.jobs.try_recv().unwrap();
    refuses(&mut fixture, "busy");
    fixture.fail_job(FailureStage::UploadCancelled, "The upload was canceled");

    fixture.desktop.restart_setup();
    refuses(&mut fixture, "onboarding");
    fixture.desktop.skip_setup();

    choose_uploader(&mut fixture, UploaderKind::Custom);
    refuses(&mut fixture, "invalid settings");
    assert!(refusal(&fixture).contains("Finish setting up the upload host in Settings"));
    assert_eq!(fixture.desktop.state.latest.outcome.headline, SAVED);

    choose_uploader(&mut fixture, UploaderKind::Litterbox);
    fixture.desktop.upload(CaptureTarget::Latest);
    let job = fixture.jobs.try_recv().unwrap();
    let JobSource::History(uploading) = job.source else {
        panic!("latest saved artifact should update its existing history entry");
    };

    assert_eq!(uploading, entry);
    assert_eq!(job.upload.unwrap().uploader.kind, UploaderKind::Litterbox);
    assert!(fixture.desktop.state.work.is_uploading());
    assert_eq!(fixture.desktop.state.notice, None);
    assert_eq!(entry_count(&fixture.desktop.storage), 1);
}

#[test]
fn a_host_that_is_not_ready_is_told_alike_for_the_latest_capture_and_for_its_row() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);

    choose_uploader(&mut fixture, UploaderKind::Custom);
    fixture.desktop.window_shown();
    fixture.desktop.wait_for_history();
    let status = fixture.desktop.state.status.clone();
    let row = fixture
        .desktop
        .state
        .history
        .rows
        .iter()
        .find(|row| row.token.entry_id == entry.id)
        .unwrap();

    for target in [CaptureTarget::Row(row.token), CaptureTarget::Latest] {
        fixture.desktop.dismiss_notice();
        fixture.desktop.upload(target);
        let notice = fixture.desktop.state.notice.as_ref().unwrap();

        assert!(
            notice
                .text
                .starts_with("Could not upload the file: Finish setting up"),
            "{target:?}: {}",
            notice.text
        );
        assert_eq!(fixture.desktop.state.status, status, "{target:?}");
        assert!(fixture.jobs.try_recv().is_err(), "{target:?}");
    }
}

#[test]
fn latest_upload_rejects_changed_history_and_missing_files_without_losing_receipt() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);
    let refused_because = |fixture: &mut Fixture, reason: &str| {
        fixture.desktop.upload(CaptureTarget::Latest);
        assert!(fixture.jobs.try_recv().is_err(), "{reason}");
        assert!(!fixture.desktop.state.work.is_busy(), "{reason}");
        assert!(refusal(fixture).contains(reason), "{}", refusal(fixture));
        assert_eq!(
            fixture.desktop.state.latest.receipt.local_path, entry.local_path,
            "{reason}"
        );
    };

    change_record(fixture.directory.path(), entry.id);
    refused_because(&mut fixture, "Your history has changed");

    fixture.desktop.storage.remove_history(entry.id).unwrap();
    refused_because(&mut fixture, "Your history has changed");

    // The next capture can get the number of a removed record, and the free name as well.
    for newer in [
        HistoryEntry {
            created_at: entry.created_at + 1,
            ..entry.clone()
        },
        HistoryEntry {
            size_bytes: 5,
            ..entry.clone()
        },
    ] {
        let id = fixture.desktop.storage.insert_new_capture(&newer).unwrap();

        assert_eq!(id, entry.id);
        refused_because(&mut fixture, "Your history has changed");
        fixture.desktop.storage.remove_history(id).unwrap();
    }

    fixture.finish_job(processed(HistoryEntry {
        link: "https://public.example/already-uploaded".to_owned(),
        ..entry.clone()
    }));
    refused_because(&mut fixture, "already has a public link");
    assert_eq!(
        fixture.desktop.state.latest.receipt.link,
        "https://public.example/already-uploaded"
    );
}

#[test]
fn a_file_action_on_the_latest_capture_withdraws_the_file_that_is_gone() {
    let actions = [
        LocalFileAction::Open,
        LocalFileAction::Reveal,
        LocalFileAction::CopyFile,
    ];

    // The last one is the upload.
    for action in actions.map(Some).into_iter().chain([None]) {
        let (mut fixture, entry) = local_capture(&[1, 2, 3]);

        take_away(&entry.local_path);

        match action {
            Some(action) => {
                fixture
                    .desktop
                    .run_file_action(CaptureTarget::Latest, action);
            }

            None => fixture.desktop.upload(CaptureTarget::Latest),
        }

        assert!(refusal(&fixture).contains("no longer exists"));
        assert_eq!(fixture.desktop.state.latest.receipt.local_path, "");
        assert!(
            fixture
                .desktop
                .state
                .latest
                .outcome
                .detail
                .contains(LOCAL_FILE_GONE)
        );
        assert!(fixture.jobs.try_recv().is_err());

        // The file can come back, for example from the trash. The record still names it.
        let stored = fixture.desktop.storage.history_entry(entry.id).unwrap();

        assert_eq!(stored, Some(entry));
    }
}

#[test]
fn a_file_that_is_gone_is_named_if_its_result_leaves_with_it() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);

    take_away(&entry.local_path);
    fixture
        .desktop
        .run_file_action(CaptureTarget::Latest, LocalFileAction::Open);
    assert_eq!(
        refusal(&fixture),
        "Could not open the file: \u{201c}capture.png\u{201d} no longer exists"
    );
    assert!(!fixture.desktop.state.latest.has_lost_its_file());

    // With a link there is still something to show.
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);

    fixture.finish_job(processed(HistoryEntry {
        link: "https://files.example/capture.png".to_owned(),
        ..entry.clone()
    }));
    take_away(&entry.local_path);
    fixture
        .desktop
        .run_file_action(CaptureTarget::Latest, LocalFileAction::Open);
    assert_eq!(refusal(&fixture), LOCAL_FILE_GONE);
    assert!(fixture.desktop.state.latest.has_lost_its_file());
}

#[test]
fn unpersisted_artifact_keeps_its_original_file_and_history_after_upload_cancellation() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);

    fixture.desktop.storage.remove_history(entry.id).unwrap();
    fixture.desktop.history_entry_removed(entry.id);
    fixture.desktop.upload(CaptureTarget::Latest);
    let mut job = fixture.jobs.try_recv().unwrap();

    assert!(
        matches!(&job.source, JobSource::ExistingLocal(source) if source.local_path == entry.local_path)
    );
    job.upload = Some(custom_upload("http://127.0.0.1:1/upload".to_owned()));
    job.remove_exif = false;
    fixture.desktop.cancel_upload();
    let result = process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        JobCallbacks {
            refuges: &[],
            persist_history: |entry: &mut HistoryEntry, original: Option<&HistoryEntry>| {
                let original = original.unwrap();

                assert_eq!(original.id, 0);
                fixture
                    .desktop
                    .storage
                    .complete_history_upload(original, entry)
                    .unwrap();
                None
            },
            capture_complete: || {},
            file_ready: |_, _| {},
        },
    )
    .unwrap();

    assert_eq!(result.entry.local_path, entry.local_path);
    assert_eq!(
        result.local_copy.as_deref(),
        Some(Path::new(&entry.local_path))
    );
    assert_eq!(
        result.upload_failure.as_ref().unwrap().stage,
        FailureStage::UploadCancelled
    );
    assert_eq!(entry_count(&fixture.desktop.storage), 1);
    assert_eq!(std::fs::read(&entry.local_path).unwrap(), [1, 2, 3]);

    fixture.finish_job(result);
    let latest = &fixture.desktop.state.latest;

    assert_eq!(
        latest.outcome.headline,
        result_status(false, Some(FailureStage::UploadCancelled))
    );
    assert_eq!(latest.receipt.local_path, entry.local_path);
    assert!(latest.receipt.history_saved);
    assert_eq!(latest.receipt.link, "");
}

#[test]
fn artifact_feedback_and_preview_release_preserve_the_capture_outcome() {
    let (mut fixture, entry) = visible_capture();

    fixture.fail_job(
        FailureStage::Upload,
        "Network unavailable. Saved on this PC.",
    );
    let status = fixture.desktop.state.status.clone();

    assert_eq!(status.headline, "Upload failed");
    assert_eq!(status.detail, "Network unavailable. Saved on this PC.");
    fixture.desktop.opener = |_| Ok(());
    fixture
        .desktop
        .run_file_action(CaptureTarget::Latest, LocalFileAction::Open);
    fixture.wait_for_opening();
    let notice = fixture.desktop.state.notice.clone().unwrap();

    assert_eq!(notice.area, NoticeArea::Latest);
    assert_eq!(notice.text, "File opened");
    assert!(!notice.failed);
    fixture.desktop.opener = |_| Err(std::io::Error::other("test local action failure"));
    fixture
        .desktop
        .run_file_action(CaptureTarget::Latest, LocalFileAction::Open);
    fixture.wait_for_opening();
    assert!(
        refusal(&fixture).starts_with("Could not open the file: no app on this "),
        "{}",
        refusal(&fixture)
    );
    assert_eq!(fixture.desktop.state.status, status);

    let pixels = Arc::downgrade(thumbnail(&fixture.desktop));

    assert!(pixels.upgrade().is_some());
    fixture
        .desktop
        .local_file_removed(Path::new(&entry.local_path));
    drop(fixture.desktop.take_retired_images());
    let latest = &fixture.desktop.state.latest;

    // Neither the interface nor the preview worker holds on to the picture.
    assert!(pixels.upgrade().is_none());
    assert!(latest.preview.is_empty());
    assert!(latest.receipt.is_empty());
    assert_eq!(latest.outcome.headline, SAVED);
    assert_eq!(latest.outcome.detail, "The file no longer exists");
    assert_eq!(fixture.desktop.state.status.headline, "Upload failed");
    assert_eq!(fixture.desktop.state.notice, None);

    fixture
        .desktop
        .notify(NoticeArea::Latest, "old action feedback", true);
    fixture.desktop.clear_receipt();
    assert_eq!(fixture.desktop.state.notice, None);
}

#[test]
fn malformed_existing_artifact_preserves_local_receipt_when_metadata_cleanup_fails() {
    let (_fixture, entry) = local_capture(&[1, 2, 3]);

    for source in [
        JobSource::History(entry.clone()),
        JobSource::ExistingLocal(HistoryEntry {
            id: 0,
            ..entry.clone()
        }),
    ] {
        let persisted = matches!(source, JobSource::History(_));
        let callbacks_run = Cell::new(0);
        let result = process_job_with_history(
            Job {
                source,
                upload: None,
                shown: None,
                remove_exif: true,
                copy_image: false,
                cancellation: Arc::new(UploadCancellation::new()),
            },
            &Arc::new(UploadProgress::new()),
            JobCallbacks {
                refuges: &[],
                persist_history: |entry: &mut HistoryEntry, original: Option<&HistoryEntry>| {
                    assert_eq!(original.unwrap().id != 0, persisted);
                    callbacks_run.set(callbacks_run.get() + 1);

                    if !persisted {
                        entry.id = 42;
                    }

                    None
                },
                capture_complete: || {},
                file_ready: |_, _| {},
            },
        )
        .unwrap();

        assert_eq!(result.entry.local_path, entry.local_path);
        assert_eq!(result.entry.id, if persisted { entry.id } else { 42 });
        assert_eq!(callbacks_run.get(), 1);
        assert_eq!(result.upload_failure.unwrap().stage, FailureStage::Metadata);
        assert_eq!(std::fs::read(&entry.local_path).unwrap(), [1, 2, 3]);
    }
}

#[test]
fn disconnected_upload_worker_preserves_latest_receipt_and_preview() {
    let (mut fixture, entry) = visible_capture();
    let receipt = fixture.desktop.state.latest.receipt.clone();
    let pixels = Arc::downgrade(thumbnail(&fixture.desktop));
    let (jobs, stopped) = mpsc::channel();

    drop(stopped);
    fixture.desktop.jobs = jobs;
    fixture.desktop.upload(CaptureTarget::Latest);

    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert_eq!(
        refusal(&fixture),
        "The background worker has stopped. Restart ShareR."
    );
    assert_eq!(fixture.desktop.state.status.headline, "Upload failed");
    assert_eq!(fixture.desktop.state.latest.receipt, receipt);
    assert_eq!(receipt.local_path, entry.local_path);
    assert_eq!(receipt.display_name(), "capture.png");
    assert_eq!(fixture.desktop.state.latest.ended, None);
    assert_eq!(
        Arc::as_ptr(thumbnail(&fixture.desktop)),
        pixels.as_ptr(),
        "the picture on screen must stay"
    );
    assert_eq!(entry_count(&fixture.desktop.storage), 1);
}

#[test]
fn saving_and_discarding_settings_preserve_failed_artifact_outcome_and_retry_source() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);

    // As if the application had been started with a proxy requirement.
    fixture.desktop.require_proxy = true;
    fixture.finish_job(ProcessedUpload {
        upload_failure: Some(upload_failure("Network unavailable. Local file retained")),
        ..processed(entry.clone())
    });
    let outcome = fixture.desktop.state.latest.outcome.clone();

    assert_eq!(
        outcome.headline,
        result_status(false, Some(FailureStage::Upload))
    );
    assert_eq!(outcome.detail, "Network unavailable. Local file retained");

    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = true);
    fixture.desktop.save_settings();
    assert_eq!(fixture.desktop.state.status.headline, "Ready");
    assert_eq!(fixture.desktop.state.status.detail, "Settings saved");
    assert!(fixture.saved_config().behavior.completion_sound);
    assert_eq!(fixture.desktop.state.latest.outcome, outcome);
    assert_eq!(
        fixture.desktop.state.latest.receipt.local_path,
        entry.local_path
    );

    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = false);
    fixture.desktop.discard_settings();
    assert_eq!(fixture.desktop.state.status.headline, "Changes discarded");
    assert!(fixture.saved_config().behavior.completion_sound);
    assert_eq!(fixture.desktop.state.latest.outcome, outcome);
    assert!(fixture.desktop.proxy_is_forced());
    assert!(!fixture.desktop.config().privacy.require_tor);
    assert!(!fixture.saved_config().privacy.require_tor);
    assert!(
        matches!(upload_source_of_latest(&fixture.desktop).unwrap(), JobSource::History(source) if source.id == entry.id)
    );

    fixture.desktop.clear_receipt();
    assert!(fixture.desktop.state.latest.outcome.is_empty());
    assert_eq!(fixture.desktop.state.latest.outcome.detail, "");
}

#[test]
fn failed_new_attempt_preserves_unsaved_previous_receipt() {
    let (mut fixture, entry) = visible_capture();

    show_unsaved_upload(&mut fixture, &entry);
    let pixels = Arc::downgrade(thumbnail(&fixture.desktop));

    fixture
        .desktop
        .upload_file(fixture.directory.path().join("missing-new-file.png"));
    assert!(fixture.desktop.state.work.is_uploading());
    assert_unsaved_upload_is_previous(&fixture, &entry);
    let failure = process_job_with_history(
        fixture.jobs.try_recv().unwrap(),
        &fixture.desktop.progress,
        JobCallbacks {
            refuges: &[],
            persist_history: |_: &mut HistoryEntry, _: Option<&HistoryEntry>| {
                panic!("a failed preparation cannot replace existing history");
            },
            capture_complete: || {},
            file_ready: |_, _| {},
        },
    )
    .unwrap_err();

    fixture.fail_job(failure.failure.stage, &failure.failure.reason);
    assert_eq!(fixture.desktop.state.status.headline, "Upload failed");
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert_unsaved_upload_is_previous(&fixture, &entry);
    assert_eq!(Arc::as_ptr(thumbnail(&fixture.desktop)), pixels.as_ptr());

    // The next attempt does not even start.
    choose_uploader(&mut fixture, UploaderKind::Custom);
    fixture.desktop.upload_clipboard();
    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(fixture.desktop.state.status.headline, "Settings incomplete");
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert_unsaved_upload_is_previous(&fixture, &entry);

    choose_uploader(&mut fixture, UploaderKind::Litterbox);
    fixture.desktop.upload_clipboard();
    fixture.fail_job(FailureStage::UploadCancelled, "New upload canceled");
    assert_eq!(fixture.desktop.state.status.headline, "Upload canceled");
    assert_unsaved_upload_is_previous(&fixture, &entry);
    assert_eq!(Arc::as_ptr(thumbnail(&fixture.desktop)), pixels.as_ptr());

    // Closing to the tray releases the picture, but not the only copy of the links.
    fixture.desktop.window_closed();
    assert!(pixels.upgrade().is_none());
    fixture.desktop.window_shown();
    assert_unsaved_upload_is_kept(&fixture, &entry);

    // The next window only knows the result, not the attempts that failed after it.
    assert_eq!(fixture.desktop.state.latest.ended, None);
    assert_eq!(
        *fixture.desktop.state.status,
        fixture.desktop.state.latest.outcome
    );
}

#[test]
fn actual_new_artifact_replaces_previous_unsaved_receipt_and_invalidates_its_preview() {
    let (mut fixture, entry) = visible_capture();

    show_unsaved_upload(&mut fixture, &entry);
    let pixels = Arc::downgrade(thumbnail(&fixture.desktop));

    fixture.desktop.upload_clipboard();
    assert_unsaved_upload_is_previous(&fixture, &entry);
    fixture.finish_job(ProcessedUpload {
        upload_failure: Some(upload_failure("new upload failed")),
        ..processed(entry.clone())
    });
    drop(fixture.desktop.take_retired_images());
    let latest = &fixture.desktop.state.latest;

    assert_eq!(
        latest.outcome.headline,
        result_status(false, Some(FailureStage::Upload))
    );
    assert_eq!(latest.ended, None);
    assert_eq!(latest.receipt.link, "");
    assert_eq!(latest.receipt.delete_url, "");
    assert_eq!(latest.receipt.local_path, entry.local_path);
    assert_eq!(
        latest.receipt.upload_failure,
        Some(upload_failure("new upload failed"))
    );
    assert_eq!(latest.receipt.problems, [] as [&str; 0]);
    // The old picture is released before the new one is decoded.
    assert!(latest.preview.is_loading());
    assert!(pixels.upgrade().is_none());
}

#[test]
fn failure_without_a_previous_artifact_remains_a_visible_terminal_error() {
    let (mut fixture, _entry) = local_capture(&[1, 2, 3]);
    let assert_visible = |fixture: &Fixture| {
        let state = &fixture.desktop.state;

        assert_eq!(state.status.headline, "Upload failed");
        assert_eq!(state.status.detail, "No clipboard image or file");
        assert_eq!(state.work, Work::Idle);
        assert!(state.latest.ended.is_some());
        assert!(state.latest.receipt.is_empty());
        assert_eq!(state.latest.outcome, *state.status);
    };

    fixture.desktop.clear_receipt();
    fixture.upload_clipboard();
    assert!(fixture.desktop.state.work.is_uploading());
    fixture.fail_job(FailureStage::Upload, "No clipboard image or file");
    assert_visible(&fixture);

    // A recording that ends this way must not leave its stop button behind.
    fixture.desktop.recording_stop = Some(mpsc::channel().0);
    fixture.desktop.state.work = Work::Recording(RecordingWork {
        started: Instant::now(),
        limit: Duration::from_secs(60),
        size: None,
        uploads: false,
    });
    fixture.fail_job(FailureStage::Upload, "No clipboard image or file");
    assert_visible(&fixture);
    assert!(fixture.desktop.recording_stop.is_none());

    // Whoever opens the window later still learns about it.
    fixture.desktop.window_shown();
    fixture.desktop.window_closed();
    assert_visible(&fixture);
}

#[test]
fn delayed_history_deletion_never_clears_a_new_artifact_with_a_reused_row_id() {
    let (mut fixture, entry) = visible_capture();
    let pixels = Arc::downgrade(thumbnail(&fixture.desktop));
    let receipt = fixture.desktop.state.latest.receipt.clone();
    let previous = fixture.directory.path().join("previous-capture.png");

    // Its record had the same identifier, but the path tells the captures apart.
    fixture.desktop.local_file_removed(&previous);
    assert_eq!(fixture.desktop.state.latest.receipt, receipt);
    assert_eq!(receipt.entry_id, entry.id);
    assert_eq!(receipt.local_path, entry.local_path);
    assert_eq!(Arc::as_ptr(thumbnail(&fixture.desktop)), pixels.as_ptr());
    assert_eq!(fixture.desktop.state.latest.outcome.headline, SAVED);
    assert_eq!(
        fixture.desktop.state.latest.outcome.detail, "",
        "the headline says it already"
    );

    // The identifier may be outdated as well: the file itself is gone.
    fixture.desktop.state.latest.receipt.entry_id = entry.id + 1;
    fixture
        .desktop
        .local_file_removed(Path::new(&entry.local_path));
    drop(fixture.desktop.take_retired_images());
    assert_eq!(fixture.desktop.state.latest.receipt.local_path, "");
    assert!(fixture.desktop.state.latest.preview.is_empty());
    assert!(pixels.upgrade().is_none());
}

#[test]
fn latest_upload_never_touches_the_record_that_inherited_its_identifier() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);
    let successor = HistoryEntry::local(
        "successor.png".to_owned(),
        3,
        &fixture.directory.path().join("successor.png"),
    );

    fixture.desktop.storage.remove_history(entry.id).unwrap();
    fixture.desktop.history_entry_removed(entry.id);
    assert!(!fixture.desktop.state.latest.receipt.history_saved);
    assert_eq!(
        fixture.desktop.storage.insert_history(&successor).unwrap(),
        entry.id
    );

    fixture.desktop.upload(CaptureTarget::Latest);
    let job = fixture.jobs.try_recv().unwrap();

    assert!(
        matches!(&job.source, JobSource::ExistingLocal(source) if source.local_path == entry.local_path && source.id == 0)
    );
}

#[test]
fn deletion_page_confirmation_rejects_a_replaced_capture_receipt() {
    let (mut fixture, entry) = local_capture(&[1, 2, 3]);
    let uploaded = |link: &str| {
        processed(HistoryEntry {
            link: link.to_owned(),
            delete_url: "https://delete.example/private-token".to_owned(),
            local_path: String::new(),
            filename: "first.png".to_owned(),
            ..entry.clone()
        })
    };

    fixture.finish_job(uploaded("https://public.example/first.png"));
    fixture.desktop.ask_deletion_page(CaptureTarget::Latest);
    let confirmation = fixture.desktop.state.confirmation.as_ref().unwrap();

    assert_eq!(confirmation.target, "first.png");
    assert!(!confirmation.title.contains("private-token"));
    assert!(!confirmation.description.contains("private-token"));

    // Everything else about the next result looks the same.
    fixture.finish_job(uploaded("https://public.example/second.png"));
    fixture.desktop.answer_confirmation(true);
    assert!(fixture.desktop.state.confirmation.is_none());
    assert_eq!(
        refusal(&fixture),
        "The latest capture has changed. Choose the action again."
    );
}
