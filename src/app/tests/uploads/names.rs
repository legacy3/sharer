//! What captures are called here, and what hosts get to know of it.

use sharer::config::{CaptureNameMode, CaptureNamingConfig};

use super::*;
use crate::app::{capture::upload_options, job::UploadOptions};

const TITLE: &str = "Inbox-Mail.png";
const CONTENT: [u8; 3] = [1, 2, 3];
/// The answer of a host that repeats the name it was given, and counts the size in its own way.
const LINK: &str = r#"{"data":{"originalName":"screenshot.png","size":4096,"link":"https://public.example/capture","deleteLink":"","expiresAt":""}}"#;

fn upload(source: JobSource, options: UploadOptions) -> ProcessedUpload {
    let job = Job {
        source,
        upload: Some(options),
        shown: None,
        remove_exif: false,
        copy_image: false,
        cancellation: Arc::new(UploadCancellation::new()),
    };

    process_job_with_history(
        job,
        &Arc::new(UploadProgress::new()),
        callbacks(|_: &mut HistoryEntry, _: Option<&HistoryEntry>| None),
    )
    .unwrap()
}

fn prepared(folder: &Path) -> JobSource {
    JobSource::Prepared {
        payload: UploadPayload::from_bytes(CONTENT.to_vec(), TITLE.into(), "image/png".into()),
        warning: None,
        save_directory: Some(folder.to_owned()),
        is_unanswered: false,
    }
}

/// What the host got to read, and the record of it here.
fn sent(source: JobSource, hides_window_title: bool) -> (String, ProcessedUpload) {
    sent_under_name(
        source,
        CaptureNamingConfig {
            send_window_title: !hides_window_title,
            ..CaptureNamingConfig::default()
        },
    )
}

fn sent_under_name(source: JobSource, naming: CaptureNamingConfig) -> (String, ProcessedUpload) {
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let result = upload(
        source,
        UploadOptions {
            naming,
            ..custom_upload(endpoint)
        },
    );
    let request = server.join().unwrap();

    (String::from_utf8_lossy(&request).into_owned(), result)
}

#[test]
fn a_host_does_not_learn_the_window_title_of_a_new_capture() {
    let directory = tempfile::tempdir().unwrap();
    let (request, result) = sent(prepared(directory.path()), true);

    assert!(request.contains(r#"filename="screenshot.png""#));
    assert!(!request.contains("Inbox"));
    // Here it stays easy to find.
    assert_eq!(result.entry.filename, TITLE);
    assert!(result.entry.local_path.ends_with(TITLE));
}

#[test]
fn a_host_learns_the_window_title_only_if_that_is_wanted() {
    let directory = tempfile::tempdir().unwrap();
    let (request, _) = sent(prepared(directory.path()), false);

    assert!(request.contains(r#"filename="Inbox-Mail.png""#));
}

#[test]
fn a_capture_from_the_history_does_not_tell_its_window_title_either() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let entry = local_history_file(directory.path(), &storage, TITLE, &CONTENT);
    let (request, result) = sent(JobSource::History(entry), true);

    assert!(request.contains(r#"filename="screenshot.png""#));
    assert!(!request.contains("Inbox"));
    assert_eq!(result.entry.filename, TITLE);
}

#[test]
fn a_host_does_not_learn_a_window_title_from_the_time_before_another_naming() {
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let record = local_history_file(directory.path(), &storage, TITLE, &CONTENT);
    let unrecorded = HistoryEntry {
        id: 0,
        ..record.clone()
    };

    for mode in [
        CaptureNameMode::Random,
        CaptureNameMode::Friendly,
        CaptureNameMode::Custom,
    ] {
        let mut config = AppConfig::default();

        config.capture_naming.mode = mode;
        config.capture_naming.custom_name = "Project".to_owned();

        for source in [
            JobSource::History(record.clone()),
            JobSource::ExistingLocal(unrecorded.clone()),
            // No folder had taken it, and somebody tries it again.
            prepared(directory.path()),
        ] {
            let naming = upload_options(&config).unwrap().naming;
            let (request, _) = sent_under_name(source, naming);

            assert!(request.contains(r#"filename="screenshot.png""#), "{mode:?}");
            assert!(!request.contains("Inbox"), "{mode:?}");
        }
    }
}

#[test]
fn a_file_of_the_user_keeps_its_name() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Offer.png");

    std::fs::write(&path, CONTENT).unwrap();
    let (request, _) = sent(JobSource::File(path), true);

    assert!(request.contains(r#"filename="Offer.png""#));
}

#[test]
fn a_record_keeps_name_and_size_whatever_the_host_answers() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Offer.png");

    std::fs::write(&path, CONTENT).unwrap();
    let capture = sent(prepared(directory.path()), false).1.entry;
    let picked = sent(JobSource::File(path), false).1.entry;

    // The host has answered "screenshot.png" and another size to both of them.
    assert_eq!(capture.filename, TITLE);
    assert_eq!(picked.filename, "Offer.png");
    assert_eq!([capture.size_bytes, picked.size_bytes], [3, 3]);
}
