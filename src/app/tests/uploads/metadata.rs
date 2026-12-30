//! Photos and videos whose metadata `ShareR` cannot remove. Only the user can let them go.

use super::*;
use crate::app::{
    state::{ConfirmedAction, EncoderPhase, Unfinished},
    tests::support::UNSAVED,
};

const PHOTO: &[u8] = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic taken at home";
/// A recording of `ShareR`, with nothing but numbers and pictures.
const RECORDING: &[u8] = include_bytes!("../../../../tests/fixtures/recording.mp4");
const LINK: &str = r#"{"data":{"originalName":"IMG_0001.HEIC","size":38,"link":"https://public.example/photo","deleteLink":"","expiresAt":""}}"#;

fn cleaned(source: JobSource, endpoint: &str) -> Job {
    Job {
        source,
        upload: Some(custom_upload(endpoint.to_owned())),
        shown: None,
        remove_exif: true,
        copy_image: false,
        cancellation: Arc::new(UploadCancellation::new()),
    }
}

/// Upload the file of a capture for somebody who wants no metadata in uploads.
fn upload_capture(entry: HistoryEntry, endpoint: &str) -> ProcessedUpload {
    process_job_with_history(
        cleaned(JobSource::History(entry), endpoint),
        &Arc::new(UploadProgress::new()),
        callbacks(|_: &mut HistoryEntry, _: Option<&HistoryEntry>| None),
    )
    .unwrap()
}

/// Somebody who wants no metadata in uploads picks a photo of a phone.
fn picked_photo(endpoint: String) -> (Fixture, tempfile::TempDir) {
    picked("IMG_0001.HEIC", PHOTO, endpoint)
}

fn picked(name: &str, photo: &[u8], endpoint: String) -> (Fixture, tempfile::TempDir) {
    let (mut fixture, directory) = on_its_way(name, photo, endpoint);

    work_off(&mut fixture);

    (fixture, directory)
}

/// The same before the worker has looked at the file.
fn on_its_way(name: &str, photo: &[u8], endpoint: String) -> (Fixture, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(name);
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, endpoint);
        config.privacy.remove_exif = true;
    });

    std::fs::write(&path, photo).unwrap();
    fixture.desktop.upload_file(path);

    (fixture, directory)
}

#[test]
fn a_photo_goes_out_with_its_metadata_only_after_a_yes() {
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let (mut fixture, directory) = picked_photo(endpoint);
    let desktop = &mut fixture.desktop;
    let question = desktop.state.confirmation.as_ref().unwrap();

    assert_eq!(question.target, "IMG_0001.HEIC");
    assert!(question.description.contains("metadata from HEIC files."));
    assert!(!desktop.state.work.is_busy());

    // It is this photo that the user has agreed to, whatever lies there meanwhile.
    std::fs::rename(
        directory.path().join("IMG_0001.HEIC"),
        directory.path().join("old"),
    )
    .unwrap();
    desktop.answer_confirmation(true);
    work_off(&mut fixture);
    let request = server.join().unwrap();

    assert!(request.windows(PHOTO.len()).any(|part| part == PHOTO));
    assert_eq!(
        fixture.desktop.state.latest.receipt.link,
        "https://public.example/photo"
    );
}

#[test]
fn a_photo_does_not_go_to_another_address_than_at_the_question() {
    let (mut fixture, _directory) = picked_photo("http://127.0.0.1:9/private".to_owned());
    let desktop = &mut fixture.desktop;
    let mut next = desktop.config().clone();

    next.uploader_url = "http://127.0.0.1:9/public".to_owned();
    desktop.apply_settings(next).unwrap();
    desktop.answer_confirmation(true);

    assert!(fixture.jobs.try_recv().is_err());
    assert_eq!(
        desktop.state.notice.as_ref().unwrap().text,
        "The upload settings have changed. Start the upload again."
    );
}

#[test]
fn a_photo_stays_here_after_a_no_and_the_reason_is_told() {
    let (mut fixture, _directory) = picked_photo("http://127.0.0.1:9/".to_owned());
    let desktop = &mut fixture.desktop;

    desktop.answer_confirmation(false);
    assert_eq!(desktop.state.status.headline, "Not uploaded");
    assert_eq!(
        desktop.state.status.detail,
        "ShareR cannot remove metadata from HEIC files"
    );
    assert!(desktop.held.is_empty(), "the file is where it was");
    assert!(fixture.jobs.try_recv().is_err());
}

/// The dialog that tells of a finished encoder is open while the file is on its way.
fn finish_encoder(desktop: &mut Desktop) {
    desktop.offer_encoder_from(None);
    desktop.state.encoder.as_mut().unwrap().phase = EncoderPhase::Ready;
    desktop.state.work = Work::Uploading(UploadWork::default());
}

/// A click that was meant for the other dialog would let the file go.
#[test]
fn nobody_is_asked_about_metadata_in_the_place_of_another_dialog() {
    let quit: fn(&mut Desktop) = |desktop| {
        desktop.quit_requested();
        assert!(matches!(
            desktop.state.confirmation.as_ref().unwrap().action,
            ConfirmedAction::QuitDuringUpload
        ));
    };
    let choose_file: fn(&mut Fixture) = |fixture| {
        let path = fixture.directory.path().join("IMG_0001.HEIC");

        std::fs::write(&path, PHOTO).unwrap();
        fixture.desktop.upload_file(path);
    };
    let upload_row: fn(&mut Fixture) = |fixture| {
        show_history(&mut fixture.desktop);
        let token = fixture.desktop.state.history.rows[0].token;

        fixture.desktop.upload(CaptureTarget::Row(token));
    };

    for (open_dialog, upload) in [
        (quit, choose_file),
        (quit, upload_row),
        (finish_encoder, choose_file),
        (finish_encoder, upload_row),
    ] {
        let mut fixture = Fixture::with_config(|config| {
            use_custom_uploader(config, "http://127.0.0.1:9/".to_owned());
            config.privacy.remove_exif = true;
        });
        let entry = local_history_file(
            fixture.directory.path(),
            &fixture.open_storage(),
            "recording.mp4",
            RECORDING,
        );

        std::fs::write(entry.local_path, [RECORDING, b" taken at home"].concat()).unwrap();
        fixture.desktop.window_shown();
        upload(&mut fixture);
        open_dialog(&mut fixture.desktop);
        fixture.effects();
        work_off(&mut fixture);
        assert!(fixture.desktop.state.confirmation.is_none());

        // The click arrives now, and there is nothing that it could agree to.
        fixture.desktop.answer_confirmation(true);
        assert!(fixture.jobs.try_recv().is_err(), "nobody has agreed");
        assert!(fixture.effects().is_empty());

        // The page tells what has become of the upload, and how to be asked.
        let detail = &fixture.desktop.state.status.detail;

        assert!(
            detail.ends_with(
                " files. Nothing was sent. Upload the file again to decide about its metadata."
            ),
            "{detail}"
        );

        // Whoever does that is asked, and still nothing leaves before the answer.
        fixture.desktop.cancel_encoder_setup();
        upload(&mut fixture);
        work_off(&mut fixture);
        let state = &fixture.desktop.state;
        let question = state.confirmation.as_ref().unwrap();

        assert_eq!(question.title, "Upload with metadata?");
        assert!(!question.description.contains("Nothing was sent"));
        assert!(!state.status.detail.contains("Nothing was sent"));
        assert!(fixture.jobs.try_recv().is_err(), "nobody has agreed yet");
        fixture.desktop.answer_confirmation(true);
        assert!(fixture.jobs.try_recv().is_ok());
    }
}

/// Nothing else says that the file has stayed here.
#[test]
fn a_refusal_without_a_question_is_told_again_after_the_recordings_of_the_last_session() {
    for open_dialog in [Desktop::quit_requested, finish_encoder] {
        let (mut fixture, _directory) =
            on_its_way("IMG_0001.HEIC", PHOTO, "http://127.0.0.1:9/".to_owned());
        let path = fixture.directory.path().join("a.recording.webp");

        std::fs::write(&path, "frames").unwrap();
        let recording = UploadPayload::from_recording(&path, "recording.webp".to_owned()).unwrap();

        fixture.desktop.take_up(vec![recording]);
        open_dialog(&mut fixture.desktop);
        work_off(&mut fixture);
        fixture.desktop.cancel_encoder_setup();
        assert_eq!(fixture.desktop.state.work, Work::Saving);
        work_off(&mut fixture);
        let state = &fixture.desktop.state;
        let failure = state.latest.ended.as_ref().unwrap();

        assert!(state.latest.receipt.filename.contains("recording"));
        assert_eq!(state.status.headline, "Not uploaded");
        assert_eq!(state.status.detail, failure.reason);
        assert!(failure.reason.ends_with(
            " files. Nothing was sent. Upload the file again to decide about its metadata."
        ));
    }
}

#[test]
fn a_question_that_is_still_about_something_stays_open() {
    let (mut fixture, _directory) =
        on_its_way("IMG_0001.HEIC", PHOTO, "http://127.0.0.1:9/".to_owned());
    let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());

    show_history(&mut fixture.desktop);
    let token = row(&fixture.desktop, &entry).token;

    fixture.desktop.ask_remove_history_entry(token);
    work_off(&mut fixture);
    let state = &fixture.desktop.state;

    assert!(matches!(
        state.confirmation.as_ref().unwrap().action,
        ConfirmedAction::RemoveHistoryEntry(_)
    ));
    assert_eq!(state.status.headline, "Not uploaded");
    assert_eq!(
        state.status.detail,
        "ShareR cannot remove metadata from HEIC files. Nothing was sent. Upload the file again \
         to decide about its metadata."
    );
}

#[test]
fn whoever_quits_without_the_upload_is_not_asked_about_its_metadata() {
    let (mut fixture, _directory) =
        on_its_way("IMG_0001.HEIC", PHOTO, "http://127.0.0.1:9/".to_owned());
    let desktop = &mut fixture.desktop;

    desktop.edit_settings(|draft| draft.behavior.completion_sound = true);
    desktop.quit_requested();
    desktop.answer_confirmation(true);
    work_off(&mut fixture);
    assert!(matches!(
        fixture.desktop.state.confirmation.as_ref().unwrap().action,
        ConfirmedAction::DiscardDraftAndQuit
    ));
}

#[test]
fn a_photo_that_is_built_in_an_unusual_way_leads_to_the_same_question() {
    // The last segment claims more than there is.
    let photo = b"\xff\xd8\xff\xe1\x40\0Exif\0\0taken at home";
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let (mut fixture, _directory) = picked("IMG_0001.jpg", photo, endpoint);
    let state = &fixture.desktop.state;
    let question = state.confirmation.as_ref().unwrap();

    assert!(
        question
            .description
            .contains("metadata from this JPEG file."),
        "{}",
        question.description
    );
    assert_eq!(
        state.status.detail,
        "ShareR cannot remove metadata from this JPEG file"
    );
    fixture.desktop.answer_confirmation(true);
    work_off(&mut fixture);

    let request = server.join().unwrap();

    assert!(request.windows(photo.len()).any(|part| part == photo));
}

#[test]
fn a_video_of_a_camcorder_leads_to_the_same_question() {
    let packet = [&b"\x0e\xbf\x46\x22G\x40\x11\x10"[..], &[0xff; 184]].concat();
    let video = [packet.repeat(3), b"taken at home".to_vec()].concat();
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let (mut fixture, _directory) = picked("00001.MTS", &video, endpoint);
    let question = fixture.desktop.state.confirmation.as_ref().unwrap();

    assert_eq!(question.target, "00001.MTS");
    assert!(question.description.contains("metadata from MPEG files."));
    fixture.desktop.answer_confirmation(true);
    work_off(&mut fixture);

    let request = server.join().unwrap();

    assert!(request.windows(video.len()).any(|part| part == video));
}

/// A yes would only lead to the refusal of the host.
#[test]
fn a_file_that_the_host_never_takes_is_refused_without_a_question() {
    let mut fixture = Fixture::with_config(|config| {
        config.uploader_kind = UploaderKind::ImgFish;
        config.privacy.remove_exif = true;
    });

    for (name, video, is_taken) in [
        (
            "film.mov",
            &b"\0\0\0\x14ftypqt  \0\0\0\0qt  taken at home"[..],
            true,
        ),
        ("film.avi", b"RIFF\0\0\0\0AVI taken at home", false),
    ] {
        let path = fixture.directory.path().join(name);

        std::fs::write(&path, video).unwrap();
        fixture.desktop.upload_file(path);
        work_off(&mut fixture);
        assert_eq!(fixture.desktop.state.confirmation.is_some(), is_taken);
        fixture.desktop.answer_confirmation(false);
    }

    let desktop = &mut fixture.desktop;

    assert_eq!(desktop.state.status.headline, "Upload failed");
    assert_eq!(
        desktop.state.status.detail,
        "only images, videos, and sound in common formats can go to img.fish; choose another host \
         for this file format"
    );

    // Another host may take it, and that is worth the question.
    let mut next = desktop.config().clone();

    use_custom_uploader(&mut next, "http://127.0.0.1:9/".to_owned());
    desktop.apply_settings(next).unwrap();
    desktop.retry_unsent();
    work_off(&mut fixture);
    let question = fixture.desktop.state.confirmation.as_ref().unwrap();

    assert_eq!(question.target, "film.avi");
}

#[test]
fn a_recording_of_sharer_needs_no_question() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let entry = local_history_file(directory.path(), &storage, "recording.mp4", RECORDING);
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let result = upload_capture(entry, &endpoint);

    server.join().unwrap();
    assert!(result.upload_failure.is_none());
}

#[test]
fn another_file_in_the_place_of_a_capture_does_not_take_its_metadata_along() {
    let video = [RECORDING, b"\0\0\0\x15udtataken at home"].concat();

    for (name, capture, file, reason) in [
        ("capture.png", &[1, 2, 3][..], PHOTO, "HEIC"),
        ("recording.mp4", RECORDING, &video, "MP4"),
        // Something else in the place of a capture, and as large as that.
        ("recording.mp4", &[0; PHOTO.len()], PHOTO, "HEIC"),
        ("recording.mp4", &vec![0; video.len()], &video, "MP4"),
        ("capture.png", &vec![0; video.len()], &video, "MP4"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let entry = local_history_file(directory.path(), &storage, name, capture);

        std::fs::write(&entry.local_path, file).unwrap();
        // Nobody listens there, so an attempt would end in another way.
        let result = upload_capture(entry, "http://127.0.0.1:9/");
        let failure = result.upload_failure.unwrap();

        assert_eq!(failure.stage, FailureStage::Metadata, "{name}");
        assert_eq!(
            failure.reason,
            format!(
                "The file seems to have changed since ShareR saved it. ShareR cannot remove \
                 metadata from {reason} files"
            )
        );
    }
}

#[test]
fn a_changed_recording_goes_out_only_after_a_yes_and_still_as_that_recording() {
    let video = [RECORDING, b" taken at home"].concat();

    for is_recorded in [true, false] {
        let (endpoint, server) = fake_upload_server("200 OK", LINK);
        let mut fixture = Fixture::with_config(|config| {
            use_custom_uploader(config, endpoint);
            config.privacy.remove_exif = true;
        });
        let entry = local_history_file(
            fixture.directory.path(),
            &fixture.open_storage(),
            "Inbox-Mail.mp4",
            RECORDING,
        );
        // Without a number the history does not know it.
        let record = HistoryEntry {
            id: if is_recorded { entry.id } else { 0 },
            ..entry
        };
        let path = record.local_path.clone();

        std::fs::write(&path, &video).unwrap();
        fixture.finish_job(ProcessedUpload {
            history_warning: (!is_recorded).then(|| UNSAVED.to_owned()),
            ..processed(record.clone())
        });

        // Whoever says no can try it again, and gets the same question.
        for is_wanted in [false, true] {
            fixture.desktop.upload(CaptureTarget::Latest);
            work_off(&mut fixture);
            let state = &fixture.desktop.state;
            let question = state.confirmation.as_ref().unwrap();

            assert_eq!(question.target, "Inbox-Mail.mp4");
            assert_eq!(
                question.description,
                "The file seems to have changed since ShareR saved it. ShareR cannot remove \
                 metadata from MP4 files. This file may reveal where, when, and with which device \
                 it was made."
            );
            assert_eq!(state.latest.unfinished(), Some(Unfinished::Upload));
            fixture.desktop.answer_confirmation(is_wanted);
            assert_eq!(fixture.desktop.state.is_uploading_latest(), is_wanted);
        }

        let mut completed = None;
        let result = process_job_with_history(
            fixture.jobs.try_recv().unwrap(),
            &Arc::new(UploadProgress::new()),
            callbacks(|_: &mut HistoryEntry, original: Option<&HistoryEntry>| {
                completed = original.cloned();
                None
            }),
        )
        .unwrap();
        let request = server.join().unwrap();

        assert!(request.windows(video.len()).any(|part| part == video));
        assert!(String::from_utf8_lossy(&request).contains(r#"filename="recording.mp4""#));
        assert_eq!(completed, Some(record));
        assert_eq!(result.entry.local_path, path);
        assert_eq!(result.entry.link, "https://public.example/photo");
    }
}

#[test]
fn a_recording_without_a_record_is_known_by_its_content_as_well() {
    let video = [RECORDING, b" taken at home"].concat();

    for (file, stage) in [
        // It may leave, but nobody listens there.
        (RECORDING, FailureStage::Upload),
        (&video, FailureStage::Metadata),
    ] {
        let mut fixture = Fixture::with_config(|config| {
            use_custom_uploader(config, "http://127.0.0.1:9/".to_owned());
            config.privacy.remove_exif = true;
        });
        let path = fixture.directory.path().join("recording.mp4");
        // The size tells nothing, so it is the one of the capture in both cases.
        let size = file.len().try_into().unwrap();

        std::fs::write(&path, file).unwrap();
        fixture.finish_job(ProcessedUpload {
            history_warning: Some(UNSAVED.to_owned()),
            ..processed(HistoryEntry::local("recording.mp4".to_owned(), size, &path))
        });
        fixture.desktop.upload(CaptureTarget::Latest);
        work_off(&mut fixture);

        let receipt = &fixture.desktop.state.latest.receipt;

        assert_eq!(receipt.upload_failure.as_ref().unwrap().stage, stage);
    }
}
