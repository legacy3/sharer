//! First-run setup, its replay, and the settings reset.
//!
//! Nothing that is chosen here reaches the saved configuration before the user finishes.

use std::time::{Duration, Instant};

use sharer::{
    config::{AppConfig, HistoryView, ProviderCredentials, SettingsMode, ShortcutConfig},
    history::HistoryEntry,
    presentation::COMPUTER,
    storage::{PlatformStorage, Storage as _},
    upload::{LitterboxRetention, UploaderKind},
};

use super::support::{Fixture, entry_count, local_history_capture};
use crate::app::{
    desktop::{Desktop, DesktopEvent, Effect},
    job::JobSource,
    settings,
    state::{
        NoticeArea, Page, RefusedFolder, SelectionPurpose, SettingsSection, Status, StatusKind,
        Tone, WizardStep, Work,
    },
};
use crate::{cli::Task, tray::TrayAction};

const ENDPOINT: &str = "https://uploads.example.test/upload";
const OTHER_ENDPOINT: &str = "https://other.example.test/upload";

/// Somebody who finished the setup and has credentials for every provider.
fn connected_config() -> AppConfig {
    let mut config = AppConfig {
        uploader_kind: UploaderKind::Custom,
        uploader_url: ENDPOINT.to_owned(),
        upload_header_name: "X-Api-Key".to_owned(),
        upload_header_value: "fake-saved-key".to_owned(),
        upload_header_endpoint: Some(ENDPOINT.to_owned()),
        uploader_credentials: ProviderCredentials {
            imgur: "fake-imgur-id".to_owned(),
            vgy: "fake-vgy-key".to_owned(),
            pixeldrain: "fake-pixeldrain-key".to_owned(),
            sul: "fake-sul-key".to_owned(),
        },
        ..AppConfig::default()
    };

    config.behavior.onboarding_complete = true;
    config
}

/// Start with `config`, but keep its captures inside the profile of the test.
fn fixture(mut config: AppConfig) -> Fixture {
    let directory = tempfile::tempdir().unwrap();

    config.capture_directory = directory.path().join("captures").display().to_string();
    Fixture::in_directory(directory, config, false)
}

/// The stored settings exactly as they are in the database.
fn stored_settings(fixture: &Fixture) -> Vec<u8> {
    fixture
        .open_storage()
        .read("application")
        .unwrap()
        .expect("the profile must have stored settings")
}

/// What finishing the setup would save right now.
fn drafted_config(fixture: &Fixture) -> anyhow::Result<AppConfig> {
    settings::wizard_config(&fixture.desktop.state.wizard, fixture.desktop.config())
}

#[test]
fn setup_replay_cancel_preserves_saved_settings_and_invalid_drafts_are_recoverable() {
    let mut saved = AppConfig {
        shortcuts: ShortcutConfig {
            region: String::new(),
            recording: String::new(),
            screen: String::new(),
            clipboard: String::new(),
        },
        lifetime_seconds: 90,
        litterbox_retention: LitterboxRetention::TwelveHours,
        ..connected_config()
    };

    saved.behavior.completion_sound = false;
    let mut fixture = fixture(saved);
    let saved = fixture.desktop.config().clone();
    let stored = stored_settings(&fixture);

    fixture.desktop.restart_setup();
    assert!(fixture.desktop.state.wizard.visible);
    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = Some(UploaderKind::Litterbox);
        wizard.draft.litterbox_retention = LitterboxRetention::OneHour;
    });
    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = None;
        wizard.draft.behavior.start_at_login = true;
        wizard.draft.uploader_credentials.imgur = "unsaved-key".to_owned();
    });
    let abandoned = fixture.desktop.state.wizard.revision;

    fixture.desktop.skip_setup();
    assert!(!fixture.desktop.state.wizard.visible);
    assert_eq!(fixture.desktop.config(), &saved);
    assert_eq!(stored_settings(&fixture), stored);
    let draft = &fixture.desktop.state.settings.draft;

    assert_eq!(draft.uploader_credentials.imgur, "fake-imgur-id");
    assert!(!draft.behavior.start_at_login);
    assert_eq!(draft.litterbox_retention, LitterboxRetention::TwelveHours);
    assert_eq!(draft, &saved);
    assert!(!fixture.desktop.state.settings.dirty);

    // A second replay starts from the saved answers, not from the abandoned ones.
    fixture.desktop.restart_setup();
    let wizard = &fixture.desktop.state.wizard;

    assert_eq!(wizard.provider, Some(UploaderKind::Custom));
    assert_eq!(wizard.draft.uploader_credentials.imgur, "fake-imgur-id");
    assert!(!wizard.draft.behavior.start_at_login);
    // The text fields only drop what was typed when the revision changes.
    assert_ne!(wizard.revision, abandoned);
    fixture.desktop.edit_wizard_endpoint("not a URL".to_owned());
    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Destination);
    assert_ne!(fixture.desktop.state.wizard.error, "");
    assert_eq!(stored_settings(&fixture), stored);
    assert_eq!(
        fixture.desktop.state.settings.draft.upload_header_value,
        "fake-saved-key"
    );

    fixture
        .desktop
        .edit_wizard_endpoint(OTHER_ENDPOINT.to_owned());
    assert_eq!(fixture.desktop.state.wizard.error, "");
    assert_eq!(fixture.desktop.state.wizard.draft.upload_header_value, "");
    fixture.desktop.edit_wizard_header(|draft| {
        draft.upload_header_name = "X-Api-Key".to_owned();
        draft.upload_header_value = "fake-new-key".to_owned();
    });
    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Review);
    assert_eq!(stored_settings(&fixture), stored);
    let outdated = fixture.desktop.state.settings.revision;

    fixture.desktop.finish_setup();
    assert!(!fixture.desktop.state.wizard.visible);
    assert_ne!(fixture.desktop.state.settings.revision, outdated);
    assert_eq!(
        *fixture.desktop.state.status,
        Status::new(
            Tone::Success,
            "Setup saved",
            "New captures are uploaded to your server.",
        )
    );

    // Only the new endpoint and its own key changed.
    let committed = AppConfig {
        uploader_url: OTHER_ENDPOINT.to_owned(),
        upload_header_value: "fake-new-key".to_owned(),
        upload_header_endpoint: Some(OTHER_ENDPOINT.to_owned()),
        ..saved
    };

    assert_eq!(fixture.saved_config(), committed);
    assert_eq!(fixture.desktop.config(), &committed);
    assert_eq!(fixture.desktop.state.settings.draft, committed);
}

#[test]
fn reset_opens_review_without_mutation_and_cancel_preserves_config_files_and_history() {
    let directory = tempfile::tempdir().unwrap();
    let capture = local_history_capture(
        directory.path(),
        &PlatformStorage::open_in(directory.path()).unwrap(),
    );
    let mut saved = AppConfig {
        capture_directory: directory.path().join("captures").display().to_string(),
        ..AppConfig::default()
    };

    saved.behavior.onboarding_complete = true;
    saved.behavior.auto_upload_captures = false;
    saved.behavior.completion_sound = false;
    let mut fixture = Fixture::in_directory(directory, saved.clone(), false);
    let stored = stored_settings(&fixture);

    // The user is still asked about something else, so the reset has to wait.
    fixture.desktop.window_shown();
    fixture.desktop.wait_for_history();
    let token = fixture.desktop.state.history.rows[0].token;

    fixture.desktop.ask_remove_history_entry(token);
    fixture.desktop.reset_settings();
    assert!(!fixture.desktop.state.wizard.visible);
    assert!(fixture.desktop.state.confirmation.is_some());
    fixture.desktop.answer_confirmation(false);

    fixture.desktop.reset_settings();
    let wizard = &fixture.desktop.state.wizard;

    assert!(wizard.visible);
    assert!(wizard.reset);
    assert!(wizard.draft.behavior.completion_sound);
    // The defaults upload every capture, but nobody has agreed to that.
    assert_eq!(wizard.provider, None);
    assert!(!wizard.draft.behavior.auto_upload_captures);
    assert_nothing_was_reset(&fixture, &saved, &stored, &capture);

    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = None;
        wizard.draft.behavior.start_at_login = true;
    });
    fixture.desktop.skip_setup();
    assert!(!fixture.desktop.state.wizard.visible);
    assert_nothing_was_reset(&fixture, &saved, &stored, &capture);
}

/// Settings, history, and the captured file are what they were before the reset was opened.
fn assert_nothing_was_reset(
    fixture: &Fixture,
    saved: &AppConfig,
    stored: &[u8],
    capture: &HistoryEntry,
) {
    let storage = fixture.open_storage();

    assert_eq!(fixture.desktop.config(), saved);
    assert_eq!(&fixture.desktop.state.settings.draft, saved);
    assert!(!fixture.desktop.state.settings.dirty);
    assert_eq!(stored_settings(fixture), stored);
    assert_eq!(entry_count(&storage), 1);
    assert_eq!(
        storage.history_entry(capture.id).unwrap().as_ref(),
        Some(capture)
    );
    assert_eq!(std::fs::read(&capture.local_path).unwrap(), [1, 2, 3]);
}

#[test]
fn finished_reset_restores_the_defaults_and_keeps_connections() {
    let mut saved = AppConfig {
        settings_mode: SettingsMode::Advanced,
        lifetime_seconds: 90,
        litterbox_retention: LitterboxRetention::OneHour,
        recording_fps: 12,
        // It belongs to the page of the history, and no list of changes names it.
        history_view: HistoryView::Pictures,
        ..connected_config()
    };

    saved.capture_naming.custom_name = "holiday".to_owned();
    saved.behavior.auto_upload_captures = false;
    saved.behavior.completion_sound = false;
    saved.behavior.copy_link_after_upload = false;
    saved.privacy.require_tor = true;
    let mut fixture = fixture(saved);
    let saved = fixture.desktop.config().clone();

    fixture.desktop.reset_settings();
    fixture.desktop.continue_setup();
    fixture.desktop.finish_setup();
    let mut expected = AppConfig {
        uploader_kind: saved.uploader_kind,
        uploader_url: saved.uploader_url,
        uploader_credentials: saved.uploader_credentials,
        upload_header_name: saved.upload_header_name,
        upload_header_value: saved.upload_header_value,
        upload_header_endpoint: saved.upload_header_endpoint,
        capture_directory: saved.capture_directory,
        history_view: HistoryView::Pictures,
        ..AppConfig::default()
    };

    expected.behavior.onboarding_complete = true;
    expected.behavior.auto_upload_captures = false;
    assert_eq!(fixture.saved_config(), expected);
    assert_eq!(fixture.desktop.config(), &expected);
    assert_eq!(fixture.desktop.state.status.headline, "Settings reset");
    assert_eq!(fixture.desktop.state.status.tone, Tone::Success);
    assert_eq!(fixture.desktop.state.settings.draft, expected);

    // The next setup is an ordinary replay again.
    fixture.desktop.restart_setup();
    assert!(!fixture.desktop.state.wizard.reset);
}

#[test]
fn retired_provider_has_to_be_replaced_before_the_review() {
    for retired in [UploaderKind::Vgy, UploaderKind::Uguu] {
        let mut saved = AppConfig {
            uploader_kind: retired,
            ..connected_config()
        };

        saved.behavior.auto_upload_captures = false;
        let mut fixture = fixture(saved);

        // The saved destination no longer accepts any uploads.
        fixture.desktop.reset_settings();
        fixture.desktop.edit_wizard(|wizard| {
            wizard.provider = Some(retired);
            wizard.draft.behavior.auto_upload_captures = true;
        });
        fixture.desktop.continue_setup();
        assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Destination);
        assert_ne!(fixture.desktop.state.wizard.error, "");
        fixture
            .desktop
            .edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Catbox));
        fixture.desktop.continue_setup();
        assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Review);
    }
}

#[test]
fn setup_that_cannot_be_saved_stays_open_with_its_answers() {
    let mut fixture = fixture(AppConfig::default());
    let saved = fixture.desktop.config().clone();
    let database =
        rusqlite::Connection::open(fixture.directory.path().join("sharer.sqlite3")).unwrap();

    database
        .execute_batch(
            "CREATE TRIGGER refuse_settings BEFORE UPDATE ON settings
             BEGIN SELECT RAISE(ABORT, 'disk is full'); END;",
        )
        .unwrap();
    fixture
        .desktop
        .edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Catbox));
    fixture.desktop.continue_setup();

    for leave in [Desktop::finish_setup, Desktop::skip_setup] {
        leave(&mut fixture.desktop);
        let state = &fixture.desktop.state;

        assert!(state.wizard.visible);
        assert_eq!(state.wizard.step, WizardStep::Review);
        assert_eq!(state.wizard.provider, Some(UploaderKind::Catbox));
        assert!(state.wizard.error.starts_with("Could not save settings: "));
        assert_eq!(state.status.headline, "Settings not saved");
        assert_eq!(state.status.detail, state.wizard.error);
        assert_eq!(fixture.desktop.config(), &saved);
        assert_eq!(fixture.saved_config(), saved);
    }

    // The same answers can be saved as soon as the database works again.
    database
        .execute_batch("DROP TRIGGER refuse_settings;")
        .unwrap();
    fixture.desktop.finish_setup();
    assert!(!fixture.desktop.state.wizard.visible);
    assert_eq!(fixture.saved_config().uploader_kind, UploaderKind::Catbox);
}

#[test]
fn incomplete_destination_sends_the_review_back_to_the_first_step() {
    let mut fixture = fixture(AppConfig::default());
    let stored = stored_settings(&fixture);

    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Review);
    fixture
        .desktop
        .edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Imgur));
    fixture.desktop.finish_setup();
    assert!(fixture.desktop.state.wizard.visible);
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Destination);
    assert_ne!(fixture.desktop.state.wizard.error, "");
    assert_eq!(stored_settings(&fixture), stored);
}

#[test]
fn folder_chosen_during_the_setup_stays_an_unsaved_change() {
    let mut fixture = fixture(connected_config());
    let saved = fixture.desktop.config().clone();
    let folder = fixture.directory.path().join("chosen");

    // The folder dialog does not block the window everywhere, so its answer can be late.
    fixture.desktop.choose_capture_folder();
    fixture.desktop.restart_setup();
    fixture.desktop.capture_folder_chosen(&folder);
    fixture
        .desktop
        .edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Catbox));
    fixture.desktop.continue_setup();
    fixture.desktop.finish_setup();
    let expected = AppConfig {
        uploader_kind: UploaderKind::Catbox,
        ..saved
    };

    assert!(!fixture.desktop.state.wizard.visible);
    assert_eq!(fixture.saved_config(), expected);
    assert!(fixture.desktop.state.settings.dirty);
    fixture.desktop.save_settings();
    assert_eq!(
        fixture.saved_config(),
        AppConfig {
            capture_directory: folder.to_string_lossy().into_owned(),
            ..expected
        }
    );
}

#[test]
fn file_chosen_during_the_setup_is_refused_with_a_message() {
    let mut fixture = Fixture::new();
    let file = fixture.directory.path().join("notes.txt");

    std::fs::write(&file, "synthetic notes").unwrap();
    fixture.desktop.choose_file();
    fixture.desktop.restart_setup();
    fixture.desktop.upload_file(file.clone());
    assert!(fixture.jobs.try_recv().is_err());
    let notice = fixture.desktop.state.notice.clone().unwrap();

    assert_eq!(notice.area, NoticeArea::Application);
    assert!(notice.failed);
    assert_eq!(
        notice.text,
        "The chosen file was not uploaded. Finish the current task, then choose it again."
    );

    // Nothing is in the way any more.
    fixture.desktop.skip_setup();
    fixture.desktop.upload_file(file.clone());
    let job = fixture.jobs.try_recv().unwrap();

    assert!(matches!(job.source, JobSource::File(path) if path == file));
    assert!(fixture.desktop.state.notice.is_none());
}

#[test]
fn setup_waits_for_unsaved_settings_and_running_work() {
    let mut fixture = Fixture::new();

    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = true);

    for open in [Desktop::restart_setup, Desktop::reset_settings] {
        open(&mut fixture.desktop);
        assert!(!fixture.desktop.state.wizard.visible);
        assert!(fixture.desktop.state.settings.dirty);
        assert_eq!(
            *fixture.desktop.state.status,
            Status::new(
                Tone::Failure,
                "Settings not saved",
                "Save or discard your settings changes before you open the setup.",
            )
            .of_kind(StatusKind::SettingsRefused)
        );
        assert_eq!(
            fixture.desktop.state.settings.refusal(),
            fixture.desktop.state.status.detail
        );
    }

    fixture.desktop.discard_settings();
    fixture.desktop.upload_clipboard();
    let status = fixture.desktop.state.status.clone();

    for open in [Desktop::restart_setup, Desktop::reset_settings] {
        open(&mut fixture.desktop);
        assert!(!fixture.desktop.state.wizard.visible);
        assert_eq!(fixture.desktop.state.status, status);
    }
}

#[test]
fn first_launch_continue_and_finish_keep_captures_local_by_default() {
    let mut fixture = fixture(AppConfig::default());
    let original = fixture.desktop.config().clone();
    let stored = stored_settings(&fixture);
    let wizard = &fixture.desktop.state.wizard;

    assert!(wizard.visible);
    assert_eq!(wizard.provider, None);
    assert!(!wizard.draft.behavior.auto_upload_captures);
    assert!(wizard.draft.behavior.save_captures);

    // Choosing a destination for manual uploads does not switch automatic uploads on.
    fixture
        .desktop
        .edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Catbox));
    assert!(
        !fixture
            .desktop
            .state
            .wizard
            .draft
            .behavior
            .auto_upload_captures
    );
    let manual_destination = drafted_config(&fixture).unwrap();

    assert_eq!(manual_destination.uploader_kind, UploaderKind::Catbox);
    assert!(!manual_destination.behavior.auto_upload_captures);
    assert!(manual_destination.behavior.save_captures);
    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Review);
    fixture.desktop.edit_wizard(|wizard| {
        wizard.draft.behavior.auto_upload_captures = true;
        wizard.draft.behavior.completion_sound = false;
        wizard.draft.behavior.start_at_login = true;
    });
    let reviewed = drafted_config(&fixture).unwrap();

    assert!(reviewed.behavior.auto_upload_captures);
    assert!(!reviewed.behavior.completion_sound);
    assert!(reviewed.behavior.start_at_login);
    fixture.desktop.return_to_destination();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Destination);
    assert_eq!(
        fixture.desktop.state.wizard.provider,
        Some(UploaderKind::Catbox)
    );

    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = None;
        wizard.draft.behavior.start_at_login = false;
    });
    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Review);
    assert_eq!(fixture.desktop.state.wizard.error, "");
    assert_eq!(fixture.desktop.config(), &original);
    assert_eq!(stored_settings(&fixture), stored);
    fixture.desktop.finish_setup();
    let committed = fixture.saved_config();

    assert!(committed.behavior.onboarding_complete);
    assert!(committed.behavior.save_captures);
    assert!(!committed.behavior.auto_upload_captures);
    assert!(!committed.behavior.completion_sound);
    assert_eq!(committed.uploader_kind, original.uploader_kind);
    assert!(!fixture.desktop.state.wizard.visible);
}

#[test]
fn an_upgrade_of_a_profile_that_was_never_asked_starts_with_the_question() {
    let profiles: [&[u8]; 2] = [
        include_bytes!("../../../tests/fixtures/settings-0.1.0-upload-only.json"),
        include_bytes!("../../../tests/fixtures/settings-0.1.3-init.json"),
    ];

    for stored in profiles {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();

        storage.write("application", stored).unwrap();
        let config = AppConfig::load(&storage).unwrap();
        let mut fixture = Fixture::in_directory(directory, config, false);

        fixture
            .desktop
            .handle(DesktopEvent::Started(Task::Screen), Instant::now());
        assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));
        assert!(fixture.jobs.try_recv().is_err());
        let wizard = &fixture.desktop.state.wizard;

        assert!(wizard.visible);
        assert!(!wizard.draft.behavior.auto_upload_captures);

        fixture.desktop.skip_setup();
        let saved = fixture.saved_config();

        assert!(saved.behavior.onboarding_complete);
        assert!(saved.behavior.save_captures);
        assert!(!saved.behavior.auto_upload_captures);
        assert_eq!(saved.uploader_kind, UploaderKind::Custom);
        assert_eq!(saved.uploader_url, ENDPOINT);
    }
}

/// The setup shows that captures are saved, so it has to mean it.
#[test]
fn a_first_setup_with_uploads_saves_captures_whatever_was_configured_before() {
    let mut configured = AppConfig::default();

    configured.behavior.save_captures = false;
    let mut fixture = fixture(configured);

    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = Some(UploaderKind::Litterbox);
        wizard.draft.behavior.auto_upload_captures = true;
    });
    assert!(fixture.desktop.state.wizard.draft.behavior.save_captures);
    fixture.desktop.finish_setup();
    let saved = fixture.saved_config();

    assert!(saved.behavior.auto_upload_captures);
    assert!(saved.behavior.save_captures);
}

/// `ShareR --init` can store another host while the review is on screen.
#[test]
fn uploads_that_were_agreed_to_go_to_the_host_of_the_review() {
    let finished = |uploads| {
        let mut config = connected_config();

        config.behavior.auto_upload_captures = uploads;
        config
    };

    // The very first setup, one that turns uploads on, and one that keeps them on.
    for configured in [AppConfig::default(), finished(false), finished(true)] {
        let mut fixture = fixture(configured);
        let is_first = !fixture.desktop.config().behavior.onboarding_complete;

        if !is_first {
            fixture.desktop.restart_setup();
        }

        let shown = fixture.desktop.config().uploader_kind;

        fixture.desktop.edit_wizard(|wizard| {
            wizard.provider = Some(shown);
            wizard.draft.behavior.auto_upload_captures = true;
        });
        fixture.desktop.continue_setup();
        let reviewed = drafted_config(&fixture).unwrap();
        let other = AppConfig {
            uploader_kind: UploaderKind::Catbox,
            ..fixture.saved_config()
        };

        other.save(&fixture.open_storage()).unwrap();
        fixture.desktop.finish_setup();

        assert!(!fixture.desktop.state.wizard.visible);
        assert_eq!(fixture.saved_config(), reviewed);
        assert_eq!(fixture.desktop.config(), &reviewed);
    }
}

/// `ShareR --init` can also store another key for the host of the review.
#[test]
fn a_setup_that_keeps_its_host_keeps_a_newer_key_of_it() {
    // With uploads of every capture, and with the same host only for the button.
    for uploads in [true, false] {
        let mut configured = connected_config();

        // The address as somebody has typed it. `--init` stores it with a slash at the end.
        configured.uploader_url = "https://uploads.example.test".to_owned();
        configured.upload_header_endpoint = Some("https://uploads.example.test/".to_owned());
        configured.behavior.auto_upload_captures = uploads;
        let mut fixture = fixture(configured);
        let mut newer = fixture.saved_config();

        fixture.desktop.restart_setup();
        fixture
            .desktop
            .edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Custom));
        fixture.desktop.continue_setup();
        newer.uploader_url = "https://uploads.example.test/".to_owned();
        newer.upload_header_value = "fake-newer-key".to_owned();
        newer.save(&fixture.open_storage()).unwrap();
        fixture.desktop.finish_setup();

        assert!(!fixture.desktop.state.wizard.visible);
        assert_eq!(fixture.saved_config(), newer);
    }
}

/// The first setup suggests the host that it already knows, and `ShareR --init` may store another.
#[test]
fn a_host_that_was_chosen_for_the_button_is_stored_even_if_it_was_known_before() {
    for chosen in [Some(UploaderKind::ImgFish), None] {
        let mut fixture = fixture(AppConfig::default());
        let mut other = fixture.saved_config();

        assert_eq!(
            fixture.desktop.config().uploader_kind,
            UploaderKind::ImgFish
        );
        other.uploader_kind = UploaderKind::Catbox;
        other.behavior.onboarding_complete = true;
        other.behavior.auto_upload_captures = false;
        other.save(&fixture.open_storage()).unwrap();
        fixture
            .desktop
            .edit_wizard(|wizard| wizard.provider = chosen);
        fixture.desktop.continue_setup();
        fixture.desktop.finish_setup();
        // Whoever has chosen none has nothing against the other one.
        other.uploader_kind = chosen.unwrap_or(UploaderKind::Catbox);

        assert!(!fixture.desktop.state.wizard.visible);
        assert_eq!(fixture.saved_config(), other);
    }
}

/// The answer of the setup counts, even if it is the one that this process already knew.
#[test]
fn a_setup_without_uploads_leaves_them_off() {
    let mut configured = connected_config();

    configured.behavior.auto_upload_captures = false;
    let mut fixture = fixture(configured);
    let mut other = fixture.saved_config();

    fixture.desktop.restart_setup();
    other.uploader_kind = UploaderKind::Catbox;
    other.behavior.auto_upload_captures = true;
    other.save(&fixture.open_storage()).unwrap();
    fixture.desktop.finish_setup();
    other.behavior.auto_upload_captures = false;

    assert_eq!(fixture.saved_config(), other);
}

#[test]
fn first_run_local_only_exit_ignores_invalid_wizard_inputs() {
    let mut fixture =
        Fixture::in_directory(tempfile::tempdir().unwrap(), AppConfig::default(), false);

    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = Some(UploaderKind::Custom);
        wizard.draft.behavior.start_at_login = true;
    });
    fixture.desktop.edit_wizard_endpoint("invalid".to_owned());
    fixture.desktop.skip_setup();
    let saved = fixture.saved_config();

    assert!(saved.behavior.onboarding_complete);
    assert!(saved.behavior.save_captures);
    assert!(!saved.behavior.auto_upload_captures);
    assert!(!saved.behavior.start_at_login);
    assert_eq!(saved.uploader_url, "");
    assert_ne!(saved.capture_directory, "");
    assert!(!fixture.desktop.state.wizard.visible);
    assert_eq!(
        *fixture.desktop.state.status,
        Status::ready(format!(
            "Captures stay on this {COMPUTER}. You can add a host in Settings."
        ))
    );
}

#[test]
fn exact_lifetimes_survive_gui_edits_setup_and_queued_uploads() {
    for seconds in [0, 1, 60, 90, 5_400, 604_800] {
        let mut fixture = fixture(AppConfig {
            uploader_kind: UploaderKind::Custom,
            uploader_url: ENDPOINT.to_owned(),
            lifetime_seconds: seconds,
            ..connected_config()
        });

        assert_eq!(
            fixture.desktop.state.settings.draft.lifetime_seconds,
            seconds
        );
        fixture
            .desktop
            .edit_settings(|draft| draft.behavior.completion_sound = false);
        fixture.desktop.save_settings();
        let edited = fixture.saved_config();

        assert!(!edited.behavior.completion_sound);
        assert_eq!(edited.lifetime_seconds, seconds);

        fixture.desktop.restart_setup();
        assert_eq!(fixture.desktop.state.wizard.draft.lifetime_seconds, seconds);
        fixture.desktop.continue_setup();
        fixture.desktop.finish_setup();
        assert!(!fixture.desktop.state.wizard.visible);
        assert_eq!(fixture.saved_config(), edited);

        fixture.desktop.upload_clipboard();
        let job = fixture.jobs.try_recv().unwrap();

        assert!(matches!(job.source, JobSource::Clipboard));
        assert_eq!(job.upload.unwrap().lifetime_seconds, seconds);
    }
}

#[test]
fn replay_supports_every_provider_and_local_only_keeps_connection_secrets() {
    for kind in UploaderKind::AVAILABLE {
        let mut saved = AppConfig {
            uploader_kind: kind,
            ..connected_config()
        };

        saved.behavior.save_captures = false;
        let mut fixture = fixture(saved);
        let saved = fixture.desktop.config().clone();

        fixture.desktop.restart_setup();
        let wizard = &fixture.desktop.state.wizard;

        assert_eq!(wizard.provider, Some(kind));
        assert!(wizard.draft.behavior.auto_upload_captures);
        assert!(!wizard.draft.behavior.save_captures);
        assert_eq!(drafted_config(&fixture).unwrap(), saved);
        fixture.desktop.finish_setup();
        assert_eq!(fixture.saved_config(), saved);

        // Leaving local captures again never turns automatic uploads back on.
        fixture.desktop.restart_setup();
        fixture.desktop.edit_wizard(|wizard| wizard.provider = None);
        fixture
            .desktop
            .edit_wizard(|wizard| wizard.provider = Some(kind));
        assert!(
            !fixture
                .desktop
                .state
                .wizard
                .draft
                .behavior
                .auto_upload_captures
        );

        // What was typed for a provider is dropped together with that provider.
        fixture.desktop.restart_setup();
        fixture
            .desktop
            .edit_wizard_endpoint("invalid-unsaved-endpoint".to_owned());
        fixture.desktop.edit_wizard(|wizard| {
            wizard.draft.uploader_credentials.sul = "unsaved-secret".to_owned();
            wizard.provider = None;
        });
        fixture.desktop.finish_setup();
        let local = fixture.saved_config();
        let mut expected = saved;

        expected.behavior.save_captures = true;
        expected.behavior.auto_upload_captures = false;
        assert_eq!(local, expected);

        fixture.desktop.restart_setup();
        let wizard = &fixture.desktop.state.wizard;

        assert_eq!(wizard.provider, None);
        assert!(!wizard.draft.behavior.auto_upload_captures);
        assert!(wizard.draft.behavior.save_captures);
        assert_eq!(drafted_config(&fixture).unwrap(), local);
    }
}

#[test]
fn finishing_takes_over_only_what_belongs_to_the_chosen_provider() {
    for kind in UploaderKind::AVAILABLE {
        let mut fixture = fixture(connected_config());
        let mut expected = fixture.desktop.config().clone();

        fixture.desktop.restart_setup();
        // Every provider was tried before the user settled for this one.
        fixture
            .desktop
            .edit_wizard_endpoint(OTHER_ENDPOINT.to_owned());
        fixture.desktop.edit_wizard_header(|draft| {
            draft.upload_header_name = "X-Other-Key".to_owned();
            draft.upload_header_value = "fake-new-key".to_owned();
        });
        fixture.desktop.edit_wizard(|wizard| {
            wizard.draft.lifetime_seconds = 90;
            wizard.draft.litterbox_retention = LitterboxRetention::OneHour;
            wizard.draft.uploader_credentials = ProviderCredentials {
                imgur: " typed-imgur-id ".to_owned(),
                vgy: "typed-vgy-key".to_owned(),
                pixeldrain: " typed-pixeldrain-key ".to_owned(),
                sul: " typed-sul-key ".to_owned(),
            };
            wizard.provider = Some(kind);
        });
        fixture.desktop.continue_setup();
        fixture.desktop.finish_setup();
        assert!(!fixture.desktop.state.wizard.visible);

        expected.uploader_kind = kind;

        match kind {
            UploaderKind::Custom => {
                expected.uploader_url = OTHER_ENDPOINT.to_owned();
                expected.upload_header_name = "X-Other-Key".to_owned();
                expected.upload_header_value = "fake-new-key".to_owned();
                expected.upload_header_endpoint = Some(OTHER_ENDPOINT.to_owned());
                expected.lifetime_seconds = 90;
            }

            UploaderKind::Litterbox => {
                expected.litterbox_retention = LitterboxRetention::OneHour;
            }

            UploaderKind::Imgur => {
                expected.uploader_credentials.imgur = "typed-imgur-id".to_owned();
            }

            UploaderKind::Pixeldrain => {
                expected.uploader_credentials.pixeldrain = "typed-pixeldrain-key".to_owned();
            }

            UploaderKind::Sul => {
                expected.uploader_credentials.sul = "typed-sul-key".to_owned();
            }

            UploaderKind::ImgFish
            | UploaderKind::Uguu
            | UploaderKind::Catbox
            | UploaderKind::Vgy
            | UploaderKind::TransferSh => {}
        }

        assert_eq!(fixture.saved_config(), expected);
    }
}

#[test]
fn wizard_custom_headers_require_explicit_authorization_for_a_new_endpoint() {
    let mut saved = connected_config();

    saved.behavior.onboarding_complete = false;
    let mut fixture = fixture(saved);

    // Even an endpoint that slipped past the endpoint field never receives the saved key.
    fixture.desktop.edit_wizard(|wizard| {
        wizard.provider = Some(UploaderKind::Custom);
        wizard.draft.uploader_url = OTHER_ENDPOINT.to_owned();
    });
    assert!(drafted_config(&fixture).is_err());

    fixture
        .desktop
        .edit_wizard_endpoint(OTHER_ENDPOINT.to_owned());
    assert_eq!(fixture.desktop.state.wizard.draft.upload_header_name, "");
    assert_eq!(fixture.desktop.state.wizard.draft.upload_header_value, "");
    let without_header = drafted_config(&fixture).unwrap();

    assert_eq!(without_header.uploader_url, OTHER_ENDPOINT);
    assert_eq!(without_header.upload_header_value, "");

    fixture.desktop.edit_wizard_header(|draft| {
        draft.upload_header_name = "X-Api-Key".to_owned();
        draft.upload_header_value = "fake-new-key".to_owned();
    });
    let authorized = drafted_config(&fixture).unwrap();

    assert_eq!(
        authorized.upload_header_endpoint.as_deref(),
        Some(authorized.uploader_url.as_str())
    );
    assert_eq!(authorized.upload_header_value, "fake-new-key");
    assert_eq!(
        fixture.desktop.config().upload_header_value,
        "fake-saved-key"
    );
    assert_eq!(fixture.saved_config().upload_header_value, "fake-saved-key");
}

#[test]
fn a_saved_header_without_a_value_is_no_obstacle_in_the_setup() {
    let mut saved = connected_config();

    saved.upload_header_value.clear();
    let mut fixture = fixture(saved.clone());

    fixture.desktop.restart_setup();
    fixture
        .desktop
        .edit_wizard(|wizard| wizard.draft.behavior.completion_sound ^= true);
    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.error, "");
    fixture.desktop.finish_setup();
    let finished = fixture.saved_config();

    assert_eq!(finished.upload_header_name, "X-Api-Key");
    assert_eq!(finished.upload_header_value, "");
    assert_eq!(finished.upload_header_endpoint.as_deref(), Some(ENDPOINT));
    assert_ne!(
        finished.behavior.completion_sound,
        saved.behavior.completion_sound
    );

    // Another name needs its value.
    fixture.desktop.restart_setup();
    fixture
        .desktop
        .edit_wizard_header(|draft| draft.upload_header_name = "X-Other-Key".to_owned());
    fixture.desktop.continue_setup();
    assert_ne!(fixture.desktop.state.wizard.error, "");

    // So does the same name at another address, where the header is not the saved one.
    fixture.desktop.restart_setup();
    fixture
        .desktop
        .edit_wizard_endpoint(OTHER_ENDPOINT.to_owned());
    fixture
        .desktop
        .edit_wizard_header(|draft| draft.upload_header_name = "X-Api-Key".to_owned());
    fixture.desktop.continue_setup();
    assert_ne!(fixture.desktop.state.wizard.error, "");
    fixture
        .desktop
        .edit_wizard_header(|draft| draft.upload_header_value = "fake-new-key".to_owned());
    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.error, "");
}

#[test]
fn litterbox_wizard_changes_only_its_own_retention_when_selected() {
    let mut fixture = fixture(AppConfig {
        uploader_kind: UploaderKind::Litterbox,
        lifetime_seconds: 90,
        litterbox_retention: LitterboxRetention::TwelveHours,
        ..connected_config()
    });

    fixture.desktop.restart_setup();
    assert_eq!(
        fixture.desktop.state.wizard.draft.litterbox_retention,
        LitterboxRetention::TwelveHours
    );
    fixture
        .desktop
        .edit_wizard(|wizard| wizard.draft.litterbox_retention = LitterboxRetention::OneHour);
    let applied = drafted_config(&fixture).unwrap();

    assert_eq!(applied.litterbox_retention, LitterboxRetention::OneHour);
    assert_eq!(applied.lifetime_seconds, 90);
    assert_eq!(
        fixture.desktop.config().litterbox_retention,
        LitterboxRetention::TwelveHours
    );

    for provider in [None, Some(UploaderKind::Catbox)] {
        fixture
            .desktop
            .edit_wizard(|wizard| wizard.provider = provider);
        let other = drafted_config(&fixture).unwrap();

        assert_eq!(other.litterbox_retention, LitterboxRetention::TwelveHours);
        assert_eq!(other.lifetime_seconds, 90);
    }

    fixture.desktop.skip_setup();
    fixture.desktop.reset_settings();
    assert_eq!(
        fixture.desktop.state.wizard.draft.litterbox_retention,
        LitterboxRetention::SeventyTwoHours
    );
    assert_eq!(
        drafted_config(&fixture).unwrap().litterbox_retention,
        LitterboxRetention::SeventyTwoHours
    );
}

#[test]
fn litterbox_finish_save_and_discard_persist_only_confirmed_retention() {
    let mut fixture = fixture(AppConfig {
        uploader_kind: UploaderKind::Litterbox,
        lifetime_seconds: 90,
        ..connected_config()
    });

    fixture.desktop.restart_setup();
    fixture.desktop.edit_wizard(|wizard| {
        wizard.draft.litterbox_retention = LitterboxRetention::TwentyFourHours;
    });
    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Review);
    fixture.desktop.finish_setup();
    assert!(!fixture.desktop.state.wizard.visible);
    let finished = fixture.saved_config();

    assert_eq!(
        finished.litterbox_retention,
        LitterboxRetention::TwentyFourHours
    );
    assert_eq!(finished.lifetime_seconds, 90);
    assert_eq!(
        fixture.desktop.state.settings.draft.litterbox_retention,
        LitterboxRetention::TwentyFourHours
    );
    let stored = stored_settings(&fixture);

    fixture
        .desktop
        .edit_settings(|draft| draft.litterbox_retention = LitterboxRetention::OneHour);
    assert!(fixture.desktop.state.settings.dirty);
    fixture.desktop.discard_settings();
    assert_eq!(
        fixture.desktop.state.settings.draft.litterbox_retention,
        LitterboxRetention::TwentyFourHours
    );
    assert!(!fixture.desktop.state.settings.dirty);
    assert_eq!(stored_settings(&fixture), stored);

    fixture
        .desktop
        .edit_settings(|draft| draft.litterbox_retention = LitterboxRetention::TwelveHours);
    fixture.desktop.save_settings();
    let applied = fixture.saved_config();

    assert_eq!(applied.litterbox_retention, LitterboxRetention::TwelveHours);
    assert_eq!(applied.lifetime_seconds, 90);
    assert_eq!(
        fixture.desktop.state.settings.draft.litterbox_retention,
        LitterboxRetention::TwelveHours
    );
    assert!(!fixture.desktop.state.settings.dirty);
}

#[test]
fn a_shortcut_in_the_last_step_of_the_first_setup_saves_it_and_captures() {
    let mut fixture = fixture(AppConfig::default());

    fixture.desktop.window_shown();
    fixture.desktop.run(TrayAction::Region);
    assert!(fixture.desktop.state.wizard.visible);
    assert_ne!(fixture.desktop.state.wizard.hint, "");
    assert!(!fixture.saved_config().behavior.onboarding_complete);

    fixture.desktop.continue_setup();
    assert_eq!(fixture.desktop.state.wizard.hint, "");

    // An upload is not what the last step talks about.
    fixture.desktop.run(TrayAction::Clipboard);
    assert!(fixture.desktop.state.wizard.visible);
    assert_ne!(fixture.desktop.state.wizard.hint, "");

    fixture.effects();
    fixture.desktop.run(TrayAction::Region);
    assert!(!fixture.desktop.state.wizard.visible);
    assert!(fixture.saved_config().behavior.onboarding_complete);
    assert_eq!(
        fixture.desktop.state.work,
        Work::Selecting(SelectionPurpose::Screenshot)
    );
    assert!(matches!(fixture.effects()[..], [Effect::SelectRegion(_)]));
}

#[test]
fn a_shortcut_never_answers_a_setup_that_was_opened_again() {
    for open in [Desktop::restart_setup, Desktop::reset_settings] {
        let mut fixture = Fixture::new();
        let stored = stored_settings(&fixture);

        fixture.desktop.window_shown();
        open(&mut fixture.desktop);
        fixture.desktop.continue_setup();
        fixture.desktop.run(TrayAction::Region);
        assert!(fixture.desktop.state.wizard.visible);
        assert_ne!(fixture.desktop.state.wizard.hint, "");
        assert_eq!(fixture.desktop.state.work, Work::Idle);
        assert_eq!(stored_settings(&fixture), stored);
    }

    // Nobody has seen the answers of a setup in a window that is not there.
    let mut fixture = fixture(AppConfig::default());

    fixture.desktop.continue_setup();
    fixture.desktop.run(TrayAction::Region);
    assert!(fixture.desktop.state.wizard.visible);
}

#[test]
fn a_folder_that_cannot_be_created_leads_back_to_its_answer() {
    let mut fixture = fixture(AppConfig::default());
    let file = fixture.directory.path().join("a-file");
    let other = fixture.directory.path().join("other");

    std::fs::write(&file, "synthetic").unwrap();
    let blocked = file.join("captures").display().to_string();

    fixture
        .desktop
        .edit_wizard(|wizard| wizard.draft.capture_directory = blocked);
    fixture.desktop.continue_setup();
    fixture.desktop.finish_setup();
    let wizard = &fixture.desktop.state.wizard;

    assert!(wizard.visible);
    assert_eq!(wizard.step, WizardStep::Destination);
    assert_ne!(wizard.folder_error, "");
    assert_eq!(wizard.error, "");
    assert!(!fixture.saved_config().behavior.onboarding_complete);

    fixture.effects();
    fixture.desktop.choose_setup_folder();
    assert!(matches!(
        fixture.effects()[..],
        [Effect::PickCaptureFolder(_)]
    ));
    fixture.desktop.capture_folder_chosen(&other);
    assert_eq!(fixture.desktop.state.wizard.folder_error, "");
    assert!(!fixture.desktop.state.settings.dirty);
    fixture.desktop.continue_setup();
    fixture.desktop.finish_setup();
    assert!(!fixture.desktop.state.wizard.visible);
    assert!(other.is_dir());
    assert_eq!(
        fixture.saved_config().capture_directory,
        other.to_string_lossy()
    );
}

/// The last step was finished with a shortcut or its button, and the drive has not answered yet.
fn finished_on_a_slow_drive(
    config: &AppConfig,
    folder: &str,
    finish: impl Fn(&mut Desktop),
) -> Fixture {
    for _ in 0..100 {
        let mut fixture = fixture(config.clone());
        let saved = fixture.saved_config();
        let folder = fixture.directory.path().join(folder).display().to_string();

        std::fs::write(fixture.directory.path().join("a-file"), "synthetic").unwrap();
        fixture.desktop.window_shown();

        if config.behavior.onboarding_complete {
            fixture.desktop.restart_setup();
        }

        fixture
            .desktop
            .edit_wizard(|wizard| wizard.draft.capture_directory = folder);
        fixture.desktop.continue_setup();
        fixture.effects();
        fixture.desktop.patience = Duration::ZERO;
        finish(&mut fixture.desktop);

        // Now and then the drive is quick enough even for that.
        if fixture.desktop.is_asking_a_drive() {
            assert!(fixture.desktop.state.wizard.visible);
            assert_eq!(fixture.saved_config(), saved);

            return fixture;
        }
    }

    panic!("the window has waited for the drive");
}

#[test]
fn a_slow_drive_finishes_the_setup_only_with_the_answers_that_were_agreed_to() {
    type Change = fn(&mut Desktop);

    let changes: [(Change, bool); 5] = [
        (|_| {}, true),
        (
            |desktop| {
                desktop.edit_wizard(|wizard| wizard.draft.behavior.completion_sound = false);
            },
            false,
        ),
        (
            |desktop| {
                desktop.return_to_destination();
                desktop.continue_setup();
            },
            false,
        ),
        (Desktop::return_to_destination, false),
        (|desktop| desktop.state.work = Work::Saving, false),
    ];

    for (index, (change, is_finished)) in changes.into_iter().enumerate() {
        let mut fixture =
            finished_on_a_slow_drive(&AppConfig::default(), "other", Desktop::finish_setup);

        change(&mut fixture.desktop);
        let step = fixture.desktop.state.wizard.step;

        // Nothing says that it waits after the wish was taken back.
        assert_eq!(
            fixture.desktop.state.notice.is_some(),
            fixture.desktop.is_asking_a_drive(),
            "{index}"
        );

        fixture.wait_for_drives();
        let wizard = &fixture.desktop.state.wizard;

        assert_eq!(wizard.visible, !is_finished, "{index}");
        assert_eq!(
            fixture.saved_config().behavior.onboarding_complete,
            is_finished,
            "{index}"
        );

        if !is_finished {
            assert_eq!(wizard.step, step, "{index}");
            assert_eq!(wizard.folder_error, "", "{index}");
        }
    }
}

#[test]
fn a_slow_drive_does_not_finish_a_setup_that_was_canceled() {
    let mut fixture = finished_on_a_slow_drive(&connected_config(), "other", Desktop::finish_setup);
    let saved = fixture.saved_config();

    fixture.desktop.skip_setup();
    assert!(!fixture.desktop.state.wizard.visible);
    fixture.wait_for_drives();
    assert!(!fixture.desktop.state.wizard.visible);
    assert_eq!(fixture.saved_config(), saved);
    assert_eq!(fixture.desktop.config(), &saved);
}

#[test]
fn a_shortcut_waits_for_a_slow_drive_and_captures_once() {
    let shortcut = |desktop: &mut Desktop| desktop.run(TrayAction::Region);
    let mut fixture = finished_on_a_slow_drive(&AppConfig::default(), "other", shortcut);

    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert!(matches!(fixture.effects()[..], [Effect::ShowWindow]));
    fixture.desktop.run(TrayAction::Region);
    fixture.effects();
    fixture.wait_for_drives();
    assert!(!fixture.desktop.state.wizard.visible);
    assert_eq!(
        fixture.desktop.state.work,
        Work::Selecting(SelectionPurpose::Screenshot)
    );
    assert!(matches!(fixture.effects()[..], [Effect::SelectRegion(_)]));

    // The folder has to be chosen first, and nobody waits for a capture after that.
    let mut fixture = finished_on_a_slow_drive(&AppConfig::default(), "a-file/captures", shortcut);

    fixture.effects();
    fixture.wait_for_drives();
    assert_eq!(fixture.desktop.state.wizard.step, WizardStep::Destination);
    assert_ne!(fixture.desktop.state.wizard.folder_error, "");
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert!(fixture.effects().is_empty());
}

/// By then the screen shows something else, which nobody wanted to capture or upload.
#[test]
fn a_shortcut_captures_nothing_after_the_window_was_put_away() {
    type PutAway = fn(&mut Desktop);

    let ways: [PutAway; 4] = [
        |desktop| {
            desktop.close_requested();
            desktop.window_hidden();
        },
        |desktop| {
            desktop.close_requested();
            desktop.window_hidden();
            desktop.window_shown();
        },
        |desktop| desktop.window_minimized(true),
        |desktop| {
            desktop.window_minimized(true);
            desktop.window_minimized(false);
        },
    ];

    for (index, put_away) in ways.into_iter().enumerate() {
        let mut fixture = finished_on_a_slow_drive(&AppConfig::default(), "other", |desktop| {
            desktop.state.tray_available = true;
            desktop.run(TrayAction::Screenshot);
        });

        put_away(&mut fixture.desktop);
        fixture.effects();
        fixture.wait_for_drives();
        assert_eq!(fixture.desktop.state.work, Work::Idle, "{index}");
        assert!(fixture.effects().is_empty(), "{index}");
        assert!(
            fixture.saved_config().behavior.onboarding_complete,
            "{index}"
        );
    }
}

#[test]
fn a_first_setup_that_cannot_use_its_folder_ends_where_another_one_can_be_typed() {
    for is_default in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("a-file");
        let blocked = file.join("captures").display().to_string();
        let other = directory.path().join("other");
        let mut config = AppConfig {
            uploader_kind: UploaderKind::Catbox,
            capture_directory: directory.path().join("captures").display().to_string(),
            ..AppConfig::default()
        };

        std::fs::write(&file, "synthetic").unwrap();

        if is_default {
            config.capture_directory.clone_from(&blocked);
        }

        let mut fixture = Fixture::in_directory(directory, config, false);
        let desktop = &mut fixture.desktop;

        desktop.edit_wizard(|wizard| {
            wizard.provider = Some(UploaderKind::Litterbox);
            wizard.draft.behavior.auto_upload_captures = true;
            wizard.draft.capture_directory.clone_from(&blocked);
        });
        desktop.continue_setup();
        desktop.finish_setup();
        let reason = desktop.state.wizard.folder_error.clone();

        assert_ne!(reason, "");
        assert!(!reason.contains("os error"), "{reason}");
        assert!(desktop.type_setup_folder());
        assert!(!desktop.state.wizard.visible);
        assert_eq!(desktop.state.page, Page::Settings);
        let settings = &desktop.state.settings;

        assert_eq!(settings.section, SettingsSection::Capture);
        assert_eq!(settings.draft.capture_directory, blocked);
        assert_eq!(settings.dirty, !is_default);
        let refused = Some(RefusedFolder {
            path: blocked,
            reason,
        });

        assert_eq!(settings.refused_folder, refused);

        // Whoever saves it there reads the same words once more.
        if !is_default {
            desktop.save_settings();
            assert_eq!(desktop.state.settings.refused_folder, refused);
        }

        desktop.edit_settings(|draft| draft.capture_directory = other.display().to_string());
        desktop.save_settings();
        assert!(!desktop.state.settings.dirty);
        assert!(other.is_dir());
        assert_eq!(fixture.desktop.state.work, Work::Idle);
        assert!(fixture.effects().is_empty());
        let saved = fixture.saved_config();

        // Nobody has agreed to uploads, and the host stays the one that was there.
        assert!(saved.behavior.onboarding_complete);
        assert!(!saved.behavior.auto_upload_captures);
        assert!(saved.behavior.save_captures);
        assert_eq!(saved.uploader_kind, UploaderKind::Catbox);
        assert_eq!(saved.capture_directory, other.to_string_lossy());
    }
}
