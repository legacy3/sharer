//! Pending actions never outlive cancellation or silently change their target.

use std::path::PathBuf;

use sharer::{
    history::HistoryEntry,
    upload::{UploadPayload, UploaderKind},
};

use crate::app::{
    artifact::CaptureTarget,
    desktop::Effect,
    history::RowToken,
    state::{EncoderPhase, Page, WizardStep, Work},
    tests::support::{Fixture, entry_count},
};

/// An open history page that lists one local file per name.
fn listed_files(filenames: &[&str]) -> Fixture {
    let fixture = Fixture::new();
    let entries = filenames
        .iter()
        .map(|filename| {
            let path = file(&fixture, filename);

            std::fs::write(&path, "synthetic capture").unwrap();
            HistoryEntry::local((*filename).to_owned(), 17, &path)
        })
        .collect::<Vec<_>>();

    with_history(fixture, &entries)
}

fn with_history(mut fixture: Fixture, entries: &[HistoryEntry]) -> Fixture {
    let storage = fixture.open_storage();

    for entry in entries {
        storage.insert_history(entry).unwrap();
    }

    fixture.desktop.window_shown();
    fixture.desktop.wait_for_history();
    fixture
}

fn file(fixture: &Fixture, filename: &str) -> PathBuf {
    fixture.directory.path().join(filename)
}

fn row(fixture: &Fixture, filename: &str) -> RowToken {
    fixture
        .desktop
        .state
        .history
        .rows
        .iter()
        .find(|row| row.filename.as_ref() == filename)
        .expect("the file must be listed")
        .token
}

/// The object that the open question names.
fn target(fixture: &Fixture) -> &str {
    &fixture
        .desktop
        .state
        .confirmation
        .as_ref()
        .expect("a question must be open")
        .target
}

#[test]
fn cancel_drops_pending_action_and_later_accept_does_nothing() {
    let mut fixture = listed_files(&["capture.png"]);
    let token = row(&fixture, "capture.png");

    fixture.desktop.ask_delete_local_file(token);
    assert!(fixture.desktop.state.confirmation.is_some());
    fixture.desktop.answer_confirmation(false);
    fixture.desktop.answer_confirmation(true);
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(file(&fixture, "capture.png").is_file());
    assert!(fixture.desktop.history_row(token).is_some());
    assert!(fixture.desktop.state.notice.is_none());
    assert!(fixture.effects().is_empty());
}

#[test]
fn accept_runs_once_after_modal_is_closed() {
    let mut fixture = Fixture::new();

    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = true);
    fixture.desktop.quit_requested();
    assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));
    assert_eq!(target(&fixture), "Unsaved settings");

    // The platform layer sees the accepted action only when the question is gone.
    fixture.desktop.answer_confirmation(true);
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));
    fixture.desktop.answer_confirmation(true);
    assert!(fixture.effects().is_empty());
}

#[test]
fn accepted_deletion_does_not_reach_a_later_file_of_the_same_name() {
    let mut fixture = listed_files(&["capture.png"]);
    let token = row(&fixture, "capture.png");
    let path = file(&fixture, "capture.png");

    fixture.desktop.ask_delete_local_file(token);
    fixture.desktop.answer_confirmation(true);
    assert!(!path.exists());
    let deleted = fixture.desktop.state.notice.clone();

    assert_eq!(deleted.as_ref().unwrap().text, "File deleted");
    std::fs::write(&path, "a newer capture").unwrap();
    fixture.desktop.answer_confirmation(true);
    assert_eq!(std::fs::read(&path).unwrap(), b"a newer capture");
    // Not even a refused second attempt took place.
    assert_eq!(fixture.desktop.state.notice, deleted);
}

#[test]
fn another_request_cannot_replace_visible_target_or_pending_action() {
    let mut fixture = listed_files(&["first.png", "second.png"]);
    let first = row(&fixture, "first.png");
    let second = row(&fixture, "second.png");

    fixture.desktop.ask_delete_local_file(first);
    fixture.desktop.ask_delete_local_file(second);
    fixture.desktop.ask_remove_history_entry(second);
    assert_eq!(
        target(&fixture),
        file(&fixture, "first.png").to_string_lossy()
    );
    fixture.desktop.answer_confirmation(true);
    assert!(!file(&fixture, "first.png").exists());
    assert!(file(&fixture, "second.png").is_file());

    // The ignored requests were not queued behind the first one either.
    assert!(fixture.desktop.state.confirmation.is_none());
    fixture.desktop.answer_confirmation(true);
    assert!(file(&fixture, "second.png").is_file());
    assert_eq!(entry_count(&fixture.open_storage()), 1);
}

#[test]
fn encoder_setup_is_never_covered_by_a_question() {
    let mut fixture = listed_files(&["capture.png"]);
    let token = row(&fixture, "capture.png");

    fixture.desktop.offer_encoder_from(None);

    for phase in [
        EncoderPhase::Offered,
        EncoderPhase::Downloading { progress: None },
        EncoderPhase::Cancelling { progress: None },
        EncoderPhase::Failed,
    ] {
        fixture.desktop.state.encoder.as_mut().unwrap().phase = phase;
        fixture.desktop.ask_delete_local_file(token);
        assert!(fixture.desktop.state.confirmation.is_none(), "{phase:?}");
        assert!(fixture.desktop.state.encoder.is_some(), "{phase:?}");
        fixture.desktop.answer_confirmation(true);
        assert!(file(&fixture, "capture.png").is_file());
    }

    fixture.desktop.cancel_encoder_setup();
    fixture.desktop.ask_delete_local_file(token);
    assert!(fixture.desktop.state.confirmation.is_some());
}

/// Its answer would be lost as well, and nobody has to agree to a dialog that only tells.
#[test]
fn copied_text_is_shown_although_the_encoder_is_ready() {
    let mut fixture = Fixture::with_config(|config| {
        config.uploader_kind = UploaderKind::Litterbox;
    });

    fixture.desktop.offer_encoder_from(None);
    fixture.desktop.state.work = Work::Idle;
    fixture.desktop.state.encoder.as_mut().unwrap().phase = EncoderPhase::Ready;
    fixture
        .desktop
        .ask_about_text(Box::new(UploadPayload::from_bytes(
            b"copied".to_vec(),
            "clipboard.txt".to_owned(),
            "text/plain".to_owned(),
        )));
    assert_eq!(target(&fixture), "clipboard.txt");
    assert!(fixture.desktop.state.encoder.is_none());
    assert!(fixture.jobs.try_recv().is_err(), "nobody has agreed yet");
    fixture.desktop.answer_confirmation(true);
    assert!(fixture.jobs.try_recv().is_ok());
}

#[test]
fn closing_or_quitting_answers_the_open_question_with_no() {
    let mut fixture = listed_files(&["capture.png"]);
    let token = row(&fixture, "capture.png");

    // Without a tray icon, closing the window quits the application.
    fixture.desktop.ask_delete_local_file(token);
    fixture.desktop.close_requested();
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));
    fixture.desktop.answer_confirmation(true);
    assert!(file(&fixture, "capture.png").is_file());

    // With an unsaved draft the quit question takes the place of the open one.
    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = true);
    fixture.desktop.ask_delete_local_file(token);
    fixture.desktop.quit_requested();
    assert_eq!(target(&fixture), "Unsaved settings");
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::ShowWindow, Effect::Quit]
    ));
    assert!(file(&fixture, "capture.png").is_file());
    assert_eq!(entry_count(&fixture.open_storage()), 1);
}

#[test]
fn untrusted_target_is_sanitized_and_bounded_without_capability_url() {
    let uploaded = |filename: String| HistoryEntry {
        id: 0,
        created_at: 123,
        uploaded_at: 0,
        link: "https://files.example.test/capture.png".to_owned(),
        delete_url: "https://files.example.test/delete/fake".to_owned(),
        local_path: String::new(),
        filename,
        size_bytes: 3,
        expires_at: String::new(),
    };
    let hostile = format!("capture\n\u{202e}{}", "é".repeat(5_000));

    for (filename, expected) in [
        ("**capture** <b>.png".to_owned(), "**capture** <b>.png"),
        (hostile, "capture\\n\\u{202e}é"),
    ] {
        let mut fixture = with_history(Fixture::new(), &[uploaded(filename.clone())]);
        let token = fixture.desktop.state.history.rows[0].token;

        fixture.desktop.ask_deletion_page(CaptureTarget::Row(token));
        let question = fixture.desktop.state.confirmation.as_ref().unwrap();

        assert!(question.target.starts_with(expected));
        assert_eq!(question.target.ends_with('…'), question.target != filename);
        assert!(question.target.chars().count() < 4_200);
        assert!(!question.target.contains('\n'));
        assert!(!question.target.contains('\u{202e}'));

        for text in [
            question.title,
            &question.description,
            question.action_label,
            &question.target,
        ] {
            assert!(!text.contains("https://"));
        }
    }
}

#[test]
fn wizard_state_survives_a_cancelled_quit_confirmation() {
    let mut fixture = Fixture::new();

    fixture.desktop.restart_setup();
    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = Some(sharer::upload::UploaderKind::Custom);
    });
    fixture
        .desktop
        .edit_wizard_endpoint("https://draft.example/upload".to_owned());
    fixture.desktop.continue_setup();
    // A folder dialog that was still open answers after the setup has started.
    let folder = file(&fixture, "chosen");

    fixture.desktop.capture_folder_chosen(&folder);
    fixture.desktop.quit_requested();
    assert_eq!(target(&fixture), "Unsaved settings");
    fixture.desktop.answer_confirmation(false);
    let state = &fixture.desktop.state;

    assert!(state.confirmation.is_none());
    assert!(state.wizard.visible);
    assert_eq!(state.wizard.step, WizardStep::Review);
    assert_eq!(
        state.wizard.draft.uploader_url,
        "https://draft.example/upload"
    );
    assert_eq!(state.page, Page::Settings);
    assert!(state.settings.dirty);
    assert_eq!(
        state.settings.draft.capture_directory,
        folder.to_string_lossy()
    );
    assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));
}
