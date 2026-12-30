//! Captures that cannot be saved or sent as asked. None of them may be lost.

use std::path::{Path, PathBuf};

use sharer::{presentation::by_system, storage::monthly_capture_directory};

use super::*;
use crate::{
    app::{
        held::LINK_COMES_FIRST,
        job::JobFailure,
        state::{RefusedFolder, Tone},
    },
    ui::words::from_home,
};

const CAPTURE: [u8; 3] = [1, 2, 3];
const LINK: &str = r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/capture","deleteLink":"https://public.example/delete","expiresAt":""}}"#;

/// A capture that is only uploaded, or saved as well.
fn capture(folder: Option<&Path>, upload: Option<&str>) -> Job {
    Job {
        source: JobSource::Prepared {
            payload: UploadPayload::from_bytes(
                CAPTURE.to_vec(),
                "capture.png".to_owned(),
                "image/png".to_owned(),
            ),
            warning: None,
            save_directory: folder.map(Path::to_owned),
            is_unanswered: false,
        },
        upload: upload.map(|endpoint| custom_upload(endpoint.to_owned())),
        shown: None,
        remove_exif: false,
        copy_image: false,
        cancellation: Arc::new(UploadCancellation::new()),
    }
}

/// What the worker makes of it, with the folders that it may fall back to.
fn work(job: Job, refuges: &[PathBuf]) -> std::result::Result<ProcessedUpload, JobFailure> {
    process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        JobCallbacks {
            refuges,
            ..callbacks(|_: &mut HistoryEntry, _: Option<&HistoryEntry>| None)
        },
    )
}

/// A path that no folder can have, because a file is there already.
fn unusable(directory: &Path) -> PathBuf {
    let path = directory.join("a file");

    std::fs::write(&path, b"").unwrap();
    path
}

fn assert_kept_in(result: &ProcessedUpload, folder: &Path) {
    let path = result.local_copy.as_deref().unwrap();

    assert!(path.starts_with(folder), "{}", path.display());
    assert_eq!(std::fs::read(path).unwrap(), CAPTURE);
    assert_eq!(Path::new(&result.entry.local_path), path);
}

#[test]
fn a_capture_that_does_not_reach_its_host_is_kept_on_this_computer() {
    let directory = tempfile::tempdir().unwrap();
    let refuge = directory.path().join("captures");
    let (endpoint, server) = fake_upload_server("500 Internal Server Error", "sorry");
    let result = work(
        capture(None, Some(&endpoint)),
        std::slice::from_ref(&refuge),
    )
    .unwrap();

    server.join().unwrap();
    assert_kept_in(&result, &refuge);
    assert!(result.was_rescued);

    let mut fixture = Fixture::new();

    finish_upload(&mut fixture.desktop, result);
    let latest = &fixture.desktop.state.latest;

    assert_eq!(
        latest.outcome.headline,
        by_system(
            "Saved on this Mac, upload failed",
            "Saved on this PC, upload failed"
        )
    );
    let failure = latest.receipt.upload_failure.as_ref().unwrap();

    assert!(failure.details.as_ref().unwrap().contains("500"));
    assert!(latest.receipt.is_rescued);
}

/// Until then it lies in the profile, so that the next start would find it.
#[test]
fn a_recording_that_is_only_uploaded_stays_on_this_computer_until_the_host_has_it() {
    for (status, body, names) in [
        ("200 OK", LINK, &[][..]),
        ("500 Internal Server Error", "sorry", &["recording.webp"]),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a1b2c3.recording.webp");
        let refuge = directory.path().join("captures");
        let (endpoint, server) = fake_upload_server(status, body);
        let mut job = capture(None, Some(&endpoint));

        std::fs::write(&path, CAPTURE).unwrap();
        job.source = JobSource::Prepared {
            payload: UploadPayload::from_recording(&path, "recording.webp".to_owned()).unwrap(),
            warning: None,
            save_directory: None,
            is_unanswered: false,
        };
        let result = work(job, std::slice::from_ref(&refuge)).unwrap();

        server.join().unwrap();
        assert!(!path.exists());
        assert_eq!(
            result.local_copy.as_deref().and_then(Path::file_name),
            names.first().map(std::ffi::OsStr::new)
        );
    }
}

/// Save and upload a finished recording with this name in the profile.
fn recorded(draft: &Path, folder: &Path, endpoint: &str) -> Job {
    let mut job = capture(None, Some(endpoint));

    std::fs::write(draft, CAPTURE).unwrap();
    job.source = JobSource::Prepared {
        payload: UploadPayload::from_recording(draft, "recording.webp".to_owned()).unwrap(),
        warning: None,
        save_directory: Some(folder.to_owned()),
        is_unanswered: false,
    };

    job
}

#[test]
fn a_recording_is_uploaded_as_it_was_recorded_whatever_becomes_of_its_file() {
    let directory = tempfile::tempdir().unwrap();
    let draft = directory.path().join("a1b2c3.recording.webp");
    let folder = directory.path().join("captures");
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let result = process_job_with_history(
        recorded(&draft, &folder, &endpoint),
        &Arc::new(UploadProgress::new()),
        JobCallbacks {
            // Another program works with the file as soon as it is there.
            file_ready: |_, saved: Option<HistoryEntry>| {
                std::fs::write(saved.unwrap().local_path, [7, 8, 9]).unwrap();
            },
            refuges: &[],
            capture_complete: || {},
            persist_history: |_: &mut HistoryEntry, _: Option<&HistoryEntry>| None,
        },
    )
    .unwrap();
    let request = server.join().unwrap();
    let sent = |content: [u8; 3]| request.windows(3).any(|part| part == content);

    assert!(sent(CAPTURE));
    assert!(!sent([7, 8, 9]));
    assert_eq!(
        std::fs::read(result.local_copy.unwrap()).unwrap(),
        [7, 8, 9]
    );
    // Nothing is left that the next start would save once more.
    assert!(!draft.exists());
}

/// A drive can have no room for a second file while the first one is being sent.
#[test]
fn a_recording_that_cannot_be_copied_is_moved_once_its_upload_is_over() {
    // The name of the copy would be too long, so it fails like one on a full drive.
    let name = format!("{}.recording.webp", "a".repeat(235));

    for (status, body, link) in [
        ("200 OK", LINK, "https://public.example/capture"),
        ("500 Internal Server Error", "sorry", ""),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let draft = directory.path().join(&name);
        let folder = directory.path().join("captures");
        let refuge = directory.path().join("refuge");
        let (endpoint, server) = fake_upload_server(status, body);
        let result = work(recorded(&draft, &folder, &endpoint), &[refuge]).unwrap();

        server.join().unwrap();
        assert_kept_in(&result, &folder);
        assert_eq!(result.entry.link, link);
        assert_eq!(result.refused_folder, None);
        assert!(!result.was_rescued, "it was to be saved in any case");
        assert!(!draft.exists());
    }
}

/// The earlier file was taken away outside of `ShareR`, so its name was free again.
#[test]
fn a_new_capture_is_the_only_one_with_its_path_however_late_it_is_saved() {
    const REFUSED: (&str, &str) = ("500 Internal Server Error", "sorry");

    // A recording with such a name is only moved once its upload is over, see above.
    let draft = format!("{}.recording.webp", "a".repeat(235));

    for (name, is_saved, answer) in [
        ("capture.png", true, None),
        ("capture.png", true, Some(("200 OK", LINK))),
        ("capture.png", false, Some(REFUSED)),
        ("recording.webp", true, Some(("200 OK", LINK))),
        ("recording.webp", true, Some(REFUSED)),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let folder = directory.path().join("captures");
        let path = monthly_capture_directory(&folder).join(name);
        let mut earlier = HistoryEntry {
            uploaded_at: 1,
            link: "https://public.example/earlier".to_owned(),
            delete_url: "https://public.example/delete/earlier".to_owned(),
            ..HistoryEntry::local(name.to_owned(), 7, &path)
        };

        earlier.id = storage.insert_history(&earlier).unwrap();
        let (endpoint, server) = answer
            .map(|(status, body)| fake_upload_server(status, body))
            .unzip();
        let job = if name == "recording.webp" {
            recorded(
                &directory.path().join(&draft),
                &folder,
                endpoint.as_deref().unwrap(),
            )
        } else {
            capture(is_saved.then_some(folder.as_path()), endpoint.as_deref())
        };
        let persist_history =
            history_writer(&job.source, || PlatformStorage::open_in(directory.path()));
        let result = process_job_with_history(
            job,
            &Arc::new(UploadProgress::new()),
            JobCallbacks {
                refuges: std::slice::from_ref(&folder),
                ..callbacks(persist_history)
            },
        )
        .unwrap();

        if let Some(server) = server {
            server.join().unwrap();
        }

        assert_eq!(result.history_warning, None);
        assert_eq!(result.local_copy, Some(path));
        assert_eq!(
            storage.history_entry(result.entry.id).unwrap(),
            Some(result.entry)
        );
        assert_eq!(
            storage.history_entry(earlier.id).unwrap(),
            Some(HistoryEntry {
                local_path: String::new(),
                ..earlier
            })
        );
    }
}

/// A copy in another folder could fill the same drive once more, or lie on the wrong one.
#[test]
fn a_recording_goes_into_no_other_folder_while_its_own_can_still_take_it() {
    for (status, body) in [("200 OK", LINK), ("500 Internal Server Error", "sorry")] {
        let directory = tempfile::tempdir().unwrap();
        let draft = directory.path().join("a1b2c3.recording.webp");
        let folder = unusable(directory.path());
        let refuge = directory.path().join("refuge");
        let (endpoint, server) = fake_upload_server(status, body);
        let result = process_job_with_history(
            recorded(&draft, &folder, &endpoint),
            &Arc::new(UploadProgress::new()),
            JobCallbacks {
                // The folder takes no copy, but the file itself after that.
                file_ready: |_, saved: Option<HistoryEntry>| {
                    assert_eq!(saved, None);
                    assert!(draft.exists());
                    std::fs::remove_file(&folder).unwrap();
                },
                refuges: std::slice::from_ref(&refuge),
                capture_complete: || {},
                persist_history: |_: &mut HistoryEntry, _: Option<&HistoryEntry>| None,
            },
        )
        .unwrap();

        server.join().unwrap();
        assert_kept_in(&result, &folder);
        assert_eq!(result.refused_folder, None);
        assert!(!refuge.exists());
        assert!(!draft.exists());
    }
}

#[test]
fn a_recording_that_its_folder_never_takes_is_in_another_one_after_its_upload() {
    for (status, body) in [("200 OK", LINK), ("500 Internal Server Error", "sorry")] {
        let directory = tempfile::tempdir().unwrap();
        let draft = directory.path().join("a1b2c3.recording.webp");
        let folder = unusable(directory.path());
        let refuge = directory.path().join("refuge");
        let (endpoint, server) = fake_upload_server(status, body);
        let result = work(
            recorded(&draft, &folder, &endpoint),
            std::slice::from_ref(&refuge),
        )
        .unwrap();

        server.join().unwrap();
        assert_kept_in(&result, &refuge);
        assert_eq!(
            result.refused_folder.unwrap().path,
            folder.display().to_string()
        );
        assert!(!result.was_rescued, "it was to be saved in any case");
        assert!(!draft.exists());
    }
}

#[test]
fn a_canceled_upload_keeps_the_capture_as_well() {
    let directory = tempfile::tempdir().unwrap();
    let refuge = directory.path().join("captures");
    let job = capture(None, Some("http://127.0.0.1:9/"));

    job.cancellation.cancel();
    let result = work(job, std::slice::from_ref(&refuge)).unwrap();

    assert_kept_in(&result, &refuge);
    assert_eq!(
        result.upload_failure.unwrap().stage,
        FailureStage::UploadCancelled
    );
}

#[test]
fn a_capture_that_reaches_its_host_is_not_saved_against_the_will_of_the_user() {
    let directory = tempfile::tempdir().unwrap();
    let refuge = directory.path().join("captures");
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let result = work(
        capture(None, Some(&endpoint)),
        std::slice::from_ref(&refuge),
    )
    .unwrap();

    server.join().unwrap();
    assert_eq!(result.entry.link, "https://public.example/capture");
    assert_eq!(result.local_copy, None);
    assert!(result.unsaved.is_none());
    assert!(!refuge.exists());
}

/// It was to be saved as well, and a link can end any day.
///
/// A full drive often refuses the entry of that link together with the file.
#[test]
fn a_capture_that_only_its_host_has_is_saved_once_there_is_a_folder() {
    for (is_recording, is_recorded) in [(false, true), (true, true), (false, false)] {
        let directory = tempfile::tempdir().unwrap();
        let draft = directory.path().join("a1b2c3.recording.webp");
        let folder = unusable(directory.path());
        // Another request would find nobody.
        let (endpoint, server) = fake_upload_server("200 OK", LINK);
        let mut fixture = Fixture::with_config(|config| {
            config.capture_directory = folder.display().to_string();
            // It would go there once more if somebody asked for all of it.
            config.behavior.auto_upload_captures = true;
            use_custom_uploader(config, endpoint.clone());
        });
        let storage = fixture.open_storage();
        let profile = fixture.directory.path().to_owned();
        let has_room = Cell::new(is_recorded);
        let work = |job: Job| {
            let persist_history = history_writer(&job.source, || {
                anyhow::ensure!(has_room.replace(true), "this drive is full");

                PlatformStorage::open_in(&profile)
            });

            process_job_with_history(
                job,
                &Arc::new(UploadProgress::new()),
                callbacks(persist_history),
            )
            .unwrap()
        };
        let uploaded = work(if is_recording {
            recorded(&draft, &folder, &endpoint)
        } else {
            capture(Some(&folder), Some(&endpoint))
        });
        let shared = uploaded.entry.clone();

        server.join().unwrap();
        assert_eq!(shared.link, "https://public.example/capture");
        assert_eq!(draft.exists(), is_recording, "the next start would find it");
        fixture.finish_job(uploaded);
        let state = &fixture.desktop.state;

        assert_eq!(state.latest.receipt.link, shared.link);
        assert_eq!(state.latest.receipt.history_saved, is_recorded);
        assert_eq!(state.status.headline, "Uploaded");
        assert_eq!(state.held.len(), 1);
        assert!(fixture.jobs.try_recv().is_err(), "the folder is as before");

        // Quitting would only lose the one that is in no file.
        fixture.effects();
        fixture.desktop.quit_requested();
        assert_eq!(fixture.desktop.state.confirmation.is_none(), is_recording);
        assert_eq!(
            matches!(fixture.effects()[..], [Effect::Quit]),
            is_recording
        );
        fixture.desktop.answer_confirmation(false);

        std::fs::remove_file(&folder).unwrap();

        // Until the history has the link, no other result takes its place on the page.
        if !is_recorded {
            let other = rusqlite::Connection::open(profile.join("sharer.sqlite3")).unwrap();

            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            fixture.desktop.retry_held();
            let latest = &fixture.desktop.state.latest;

            assert!(fixture.jobs.try_recv().is_err());
            assert_eq!(latest.receipt.delete_url, shared.delete_url);
            assert!(!latest.receipt.history_saved);
            assert!(
                latest
                    .ended
                    .as_ref()
                    .unwrap()
                    .reason
                    .starts_with(LINK_COMES_FIRST)
            );
            assert_eq!(fixture.desktop.state.held.len(), 1);
        }

        fixture.desktop.retry_held();
        let job = fixture.jobs.try_recv().unwrap();
        let state = &fixture.desktop.state;
        let shared = HistoryEntry {
            id: state.latest.receipt.entry_id,
            ..shared
        };

        assert_eq!(job.upload, None);
        assert_eq!(
            state.status.detail,
            "ShareR only saves this capture. The host may have it already."
        );
        assert!(state.latest.receipt.history_saved);
        assert_eq!(
            state.latest.receipt.problems, [""; 0],
            "the history has it now"
        );
        let saved = work(job);

        assert_kept_in(&saved, &folder);
        assert_eq!(saved.entry.link, "");
        assert!(saved.entry.is_unanswered(), "it is not only on this PC");
        assert!(!draft.exists());
        fixture.finish_job(saved);
        assert_eq!(fixture.desktop.state.held, []);
        assert_eq!(storage.history_entry(shared.id).unwrap(), Some(shared));
        assert_eq!(entry_count(&storage), 2);
    }
}

#[test]
fn a_folder_that_takes_no_file_is_replaced_by_the_next_one() {
    let directory = tempfile::tempdir().unwrap();
    let chosen = unusable(directory.path());
    let refuge = directory.path().join("captures");
    let result = work(
        capture(Some(&chosen), None),
        &[chosen.clone(), refuge.clone()],
    )
    .unwrap();

    assert_kept_in(&result, &refuge);
    assert_eq!(
        result.refused_folder,
        Some(RefusedFolder {
            path: chosen.display().to_string(),
            reason: "this path leads to a file".to_owned(),
        })
    );
    assert!(result.upload_failure.is_none());

    // Both places are named, so that nobody has to look for the file.
    let mut fixture = Fixture::new();
    let month = result.local_copy.clone().unwrap();

    fixture.finish_job(result);
    let status = &fixture.desktop.state.status;

    assert_eq!(status.tone, Tone::Caution);
    assert!(
        status.detail.ends_with(&format!(
            "Not saved in {}: this path leads to a file. Saved in {} instead",
            from_home(&chosen),
            from_home(month.parent().unwrap())
        )),
        "{}",
        status.detail
    );
}

#[test]
fn a_capture_that_no_folder_takes_comes_back() {
    let directory = tempfile::tempdir().unwrap();
    let chosen = unusable(directory.path());
    let (endpoint, server) = fake_upload_server("500 Internal Server Error", "sorry");

    for (job, stage) in [
        (capture(Some(&chosen), None), FailureStage::Save),
        (
            capture(Some(&chosen), Some(&endpoint)),
            FailureStage::Upload,
        ),
    ] {
        let failure = work(job, std::slice::from_ref(&chosen)).unwrap_err();

        assert_eq!(failure.failure.stage, stage);
        assert!(failure.failure.reason.contains("this path leads to a file"));

        // It can be saved as if nothing had happened.
        let mut capture = *failure.payload.unwrap();
        let path = capture.save_generated_copy(directory.path()).unwrap();

        assert_eq!(std::fs::read(path).unwrap(), CAPTURE);
    }

    server.join().unwrap();
}

/// The second attempt says nothing about what became of the first one.
#[test]
fn a_capture_that_the_host_may_have_stays_perhaps_public_until_there_is_a_link() {
    let directory = tempfile::tempdir().unwrap();
    let refuge = directory.path().join("captures");

    for folder in [Some(refuge.as_path()), None] {
        for (status, body, may_be_public) in [
            ("500 Internal Server Error", "sorry", true),
            ("200 OK", LINK, false),
        ] {
            let (endpoint, server) = fake_upload_server(status, body);
            let mut job = capture(folder, Some(&endpoint));
            let JobSource::Prepared { is_unanswered, .. } = &mut job.source else {
                panic!("it was captured before");
            };

            *is_unanswered = true;
            let result = work(job, std::slice::from_ref(&refuge)).unwrap();

            server.join().unwrap();
            assert_eq!(result.entry.is_unanswered(), may_be_public, "{folder:?}");
            assert_eq!(result.entry.link.is_empty(), may_be_public, "{folder:?}");
        }
    }
}

#[test]
fn files_that_exist_already_are_not_copied() {
    let directory = tempfile::tempdir().unwrap();
    let refuge = directory.path().join("captures");
    let file = directory.path().join("notes.txt");

    std::fs::write(&file, b"notes").unwrap();
    let (endpoint, server) = fake_upload_server("500 Internal Server Error", "sorry");
    let failure = work(
        Job {
            source: JobSource::File(file),
            ..capture(None, Some(&endpoint))
        },
        std::slice::from_ref(&refuge),
    )
    .unwrap_err();

    server.join().unwrap();
    assert!(failure.payload.is_none());
    assert!(!refuge.exists());
}

#[cfg(feature = "driver")]
#[test]
fn a_new_capture_is_on_the_clipboard_until_its_link_is() {
    use sharer::clipboard::stand_in;

    use crate::app::state::Copied;

    stand_in::install();
    let directory = tempfile::tempdir().unwrap();
    let copied = |upload: Option<&str>, copy_link| {
        let mut job = capture(Some(directory.path()), upload);

        job.copy_image = true;

        if let Some(upload) = &mut job.upload {
            upload.copy_link = copy_link;
        }

        work(job, &[]).unwrap()
    };
    let saved = copied(None, false);

    assert_eq!(saved.copied, Some(Copied::Image));
    assert_eq!(stand_in::read().as_deref(), Some(stand_in::IMAGE));

    let mut fixture = Fixture::new();

    finish_upload(&mut fixture.desktop, saved);
    let status = &fixture.desktop.state.status;

    assert_eq!(status.detail, "Image copied to clipboard");
    assert_eq!(status.tone, Tone::Success);

    for (copy_link, expected) in [(true, Copied::Link), (false, Copied::Image)] {
        let (endpoint, server) = fake_upload_server("200 OK", LINK);

        assert_eq!(copied(Some(&endpoint), copy_link).copied, Some(expected));
        server.join().unwrap();
    }
}

/// The user already has such a file, and may have something else on the clipboard.
#[cfg(feature = "driver")]
#[test]
fn a_file_that_is_uploaded_leaves_the_clipboard_alone() {
    use sharer::clipboard::stand_in;

    stand_in::install();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("invoice.png");

    std::fs::write(&path, CAPTURE).unwrap();
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let result = work(
        Job {
            source: JobSource::File(path),
            copy_image: true,
            ..capture(None, Some(&endpoint))
        },
        &[],
    )
    .unwrap();

    server.join().unwrap();
    assert_eq!(result.copied, None);
    assert_eq!(stand_in::read(), None);
}
