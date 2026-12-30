//! A copied text goes out only after somebody has seen it, because it can be a password.

use super::*;
use crate::app::{
    job::unseen,
    state::{ConfirmedAction, StatusKind, WindowPresence},
};

const TEXT: &str = "Meeting notes\n\n1. Costs\n2. Dates";
const LINK: &str = r#"{"data":{"originalName":"clipboard.txt","size":32,"link":"https://public.example/text","deleteLink":"","expiresAt":""}}"#;

/// The worker has read a text from the clipboard.
fn copied_text(endpoint: String) -> Fixture {
    let mut fixture = Fixture::with_config(|config| use_custom_uploader(config, endpoint));

    fixture.desktop.window_shown();
    read_text(&mut fixture);
    fixture
}

fn read_text(fixture: &mut Fixture) {
    fixture.desktop.upload_clipboard();
    assert_eq!(fixture.desktop.state.work, Work::ReadingClipboard);
    let job = fixture.jobs.try_recv().unwrap();

    assert!(matches!(job.source, JobSource::Clipboard));

    let text = UploadPayload::from_bytes(
        TEXT.into(),
        "clipboard.txt".to_owned(),
        "text/plain; charset=utf-8".to_owned(),
    );
    let failure = unseen(text, job.upload.as_ref());

    finish_job(
        &mut fixture.desktop,
        JobResult::Error {
            failure: failure.failure,
            payload: failure.payload,
        },
    );
}

#[test]
fn a_copied_text_is_shown_before_it_is_sent_and_stays_with_its_link() {
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let mut fixture = copied_text(endpoint);
    let desktop = &mut fixture.desktop;
    let question = desktop.state.confirmation.as_ref().unwrap();

    assert!(matches!(
        question.action,
        ConfirmedAction::UploadText { .. }
    ));
    assert!(!desktop.state.work.is_busy());
    assert!(fixture.jobs.try_recv().is_err());

    desktop.answer_confirmation(true);
    let file = desktop.state.job_file.as_ref().unwrap();

    assert_eq!(file.excerpt.as_ref().unwrap().text(), TEXT);
    work_off(&mut fixture);
    let request = server.join().unwrap();

    assert!(
        request
            .windows(TEXT.len())
            .any(|part| part == TEXT.as_bytes())
    );
    let latest = &fixture.desktop.state.latest;

    assert_eq!(latest.receipt.link, "https://public.example/text");
    assert_eq!(latest.excerpt.as_ref().unwrap().text(), TEXT);
}

/// The text is still on the clipboard, so another host is all that is missing.
#[test]
fn a_host_that_takes_no_text_refuses_it_without_a_question() {
    let mut fixture = Fixture::with_config(|config| config.uploader_kind = UploaderKind::ImgFish);

    read_text(&mut fixture);
    let desktop = &mut fixture.desktop;

    assert!(desktop.state.confirmation.is_none());
    assert!(!desktop.state.work.is_busy());
    assert_eq!(desktop.state.status.headline, "Upload failed");
    assert_eq!(
        desktop.state.status.detail,
        "only images, videos, and sound in common formats can go to img.fish; choose another host \
         for this file format"
    );

    let mut next = desktop.config().clone();

    use_custom_uploader(&mut next, "http://127.0.0.1:9/".to_owned());
    desktop.apply_settings(next).unwrap();
    read_text(&mut fixture);
    let question = fixture.desktop.state.confirmation.as_ref().unwrap();

    assert!(matches!(
        question.action,
        ConfirmedAction::UploadText { .. }
    ));
}

/// Settings that waited for a slow drive can be saved while the question is on screen.
#[test]
fn a_yes_is_only_about_the_upload_that_was_shown() {
    let changes: [fn(&mut AppConfig); 3] = [
        // The question names the host, and that is still the same.
        |config| config.uploader_url = "https://files.example/public".to_owned(),
        |config| config.lifetime_seconds = 0,
        |config| config.privacy.require_tor = true,
    ];

    for change in changes {
        let mut fixture = copied_text("https://files.example/private".to_owned());
        let desktop = &mut fixture.desktop;

        desktop.edit_settings(change);
        desktop.save_settings();

        while desktop.is_asking_a_drive() {
            desktop.hear_drives();
            std::thread::yield_now();
        }

        assert!(!desktop.state.settings.dirty);
        desktop.answer_confirmation(true);
        assert!(fixture.jobs.try_recv().is_err());
        assert!(!desktop.state.work.is_busy());
        assert_eq!(
            desktop.state.notice.as_ref().unwrap().text,
            "The upload settings have changed. Start the upload again."
        );
    }
}

#[test]
fn after_a_no_everything_is_as_it_was() {
    let mut fixture = copied_text("http://127.0.0.1:9/".to_owned());
    let desktop = &mut fixture.desktop;

    desktop.answer_confirmation(false);
    assert_eq!(desktop.state.status.kind, StatusKind::Ready);
    assert_eq!(desktop.state.latest.ended, None);
    assert_eq!(desktop.state.notice, None);
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn the_question_after_a_shortcut_opens_the_window() {
    let mut fixture = copied_text("http://127.0.0.1:9/".to_owned());

    fixture.desktop.answer_confirmation(false);
    fixture.desktop.state.window = WindowPresence::Closed;
    fixture.effects();
    read_text(&mut fixture);
    assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));
}
