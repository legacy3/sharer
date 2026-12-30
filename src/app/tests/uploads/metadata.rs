//! Photos and videos whose metadata `ShareR` cannot remove. Only the user can let them go.

use super::*;
use crate::app::{state::Unfinished, tests::support::UNSAVED};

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
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(name);
    let mut fixture = Fixture::with_config(|config| {
        use_custom_uploader(config, endpoint);
        config.privacy.remove_exif = true;
    });

    std::fs::write(&path, photo).unwrap();
    fixture.desktop.upload_file(path);
    work_off(&mut fixture);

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
        let record = is_recorded.then(|| entry.clone());
        let path = entry.local_path.clone();

        std::fs::write(&path, &video).unwrap();
        fixture.finish_job(ProcessedUpload {
            history_warning: (!is_recorded).then(|| UNSAVED.to_owned()),
            ..processed(HistoryEntry {
                id: record.as_ref().map_or(0, |record| record.id),
                ..entry
            })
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
        assert_eq!(completed, record);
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
