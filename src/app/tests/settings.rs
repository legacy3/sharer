//! Editing, saving, and discarding the settings draft.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use global_hotkey::hotkey::{Code, Modifiers};
use sharer::{
    capture::Canceled,
    config::{
        AppConfig, CaptureNameMode, HistoryView, RecordingFormat, SettingsMode, TrayClickAction,
    },
    history::HistoryEntry,
    presentation::by_system,
    upload::{LitterboxRetention, UploaderKind},
};

use super::support::Fixture;
use crate::{
    app::{
        desktop::{Desktop, DesktopEvent, Effect, LOCK_WAIT},
        job::{FailureStage, JobResult, ProcessedUpload},
        result::SAVED,
        settings,
        state::{Failure, Page, SettingsSection, ShortcutSlot, Work},
    },
    tray::TrayAction,
};

const ENDPOINT: &str = "https://uploads.example.test/upload";
const OTHER_ENDPOINT: &str = "https://other.example.test/upload";

/// Without saved shortcuts nothing is registered on the system that runs the tests.
fn without_shortcuts() -> Fixture {
    Fixture::with_config(|config| {
        for slot in ShortcutSlot::ALL {
            slot.get_mut(&mut config.shortcuts).clear();
        }
    })
}

/// What saving the current draft would store.
fn drafted(desktop: &Desktop) -> anyhow::Result<AppConfig> {
    settings::validated(&desktop.state.settings.draft, desktop.config())
}

/// Headline and explanation in the status bar.
fn status(desktop: &Desktop) -> (&str, &str) {
    let status = &desktop.state.status;

    (&status.headline, &status.detail)
}

/// The worker stored and uploaded a capture.
fn finish_upload(desktop: &mut Desktop) {
    let path = Path::new("/captures/capture.png");
    let mut entry = HistoryEntry::local("capture.png".to_owned(), 3, path);

    entry.link = "https://uploads.example.test/abc".to_owned();
    let upload = ProcessedUpload {
        was_unwanted: false,
        was_rescued: false,
        entry,
        history_warning: None,
        clipboard_warning: None,
        copied: Some(crate::app::state::Copied::Link),
        local_copy: Some(path.to_owned()),
        capture_warnings: Vec::new(),
        refused_folder: None,
        upload_failure: None,
        undecided: None,
        unsaved: None,
        original: None,
        lost_copy: None,
    };

    desktop.handle(
        DesktopEvent::Job(JobResult::Success(Box::new(upload))),
        Instant::now(),
    );
}

/// The worker could not take the picture.
fn fail_capture(desktop: &mut Desktop) {
    desktop.handle(
        DesktopEvent::Job(JobResult::Error {
            failure: Failure::new(FailureStage::Capture, "Screen access is unavailable"),
            payload: None,
        }),
        Instant::now(),
    );
}

/// Press Ctrl and this key in a listening shortcut field.
fn record_key(desktop: &mut Desktop, modifiers: Modifiers, code: Option<Code>) {
    desktop.start_shortcut_recording(ShortcutSlot::Region);
    assert_eq!(desktop.state.settings.recording, Some(ShortcutSlot::Region));
    assert_eq!(desktop.state.settings.recording_hint, "");
    desktop.record_shortcut_key(modifiers, code);
    assert_eq!(desktop.state.settings.recording, None);
}

/// The user tried to save something that is out of range.
fn refuse_settings(desktop: &mut Desktop) {
    desktop.edit_settings(|draft| draft.recording_fps = 0);
    desktop.save_settings();
}

#[test]
fn recorded_shortcuts_accept_print_screen_and_stay_a_draft() {
    let mut fixture = without_shortcuts();
    let desktop = &mut fixture.desktop;

    desktop.start_shortcut_recording(ShortcutSlot::Region);
    assert_eq!(
        desktop.state.settings.hotkeys.headline,
        "Shortcuts paused while recording"
    );

    // A modifier alone keeps the field listening for the key that completes the shortcut.
    desktop.record_shortcut_key(Modifiers::CONTROL, Some(Code::ControlLeft));
    assert_eq!(desktop.state.settings.recording, Some(ShortcutSlot::Region));
    assert!(!desktop.state.settings.dirty);

    desktop.record_shortcut_key(Modifiers::CONTROL, Some(Code::PrintScreen));
    assert_eq!(desktop.state.settings.recording, None);
    assert_eq!(
        desktop.state.settings.draft.shortcuts.region,
        "control+PrintScreen"
    );
    assert_eq!(desktop.state.settings.recording_hint, "");
    assert!(desktop.state.settings.dirty);
    assert_eq!(desktop.config().shortcuts.region, "");
    assert_eq!(
        desktop.state.settings.hotkeys.headline,
        "Shortcuts disabled"
    );

    // Some systems report the press and the release. The first one already ended the recording.
    desktop.record_shortcut_key(Modifiers::empty(), Some(Code::PrintScreen));
    assert_eq!(
        desktop.state.settings.draft.shortcuts.region,
        "control+PrintScreen"
    );

    desktop.start_shortcut_recording(ShortcutSlot::Clipboard);
    desktop.record_shortcut_key(Modifiers::ALT, Some(Code::KeyV));
    assert_eq!(desktop.state.settings.recording, None);
    assert_eq!(desktop.state.settings.draft.shortcuts.clipboard, "alt+V");
    assert_eq!(
        desktop.state.settings.recording_hint,
        by_system(
            "Option+V will no longer reach other apps.",
            "Alt+V will no longer reach other apps."
        )
    );
    assert_eq!(
        desktop.state.settings.draft.shortcuts.region,
        "control+PrintScreen"
    );
}

#[test]
fn keys_that_cannot_be_a_shortcut_leave_the_draft_alone_and_delete_clears_it() {
    let mut fixture = without_shortcuts();
    let desktop = &mut fixture.desktop;

    desktop.edit_settings(|draft| draft.shortcuts.region = "alt+F9".to_owned());

    desktop.start_shortcut_recording(ShortcutSlot::Region);

    // The field keeps listening, so that another key can be tried at once.
    for (code, hint) in [
        (None, "This key cannot be used as a global shortcut"),
        (Some(Code::KeyC), "Ctrl+C is Copy in most apps"),
    ] {
        let modifiers = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };

        desktop.record_shortcut_key(modifiers, code);
        assert!(
            desktop
                .state
                .settings
                .recording_hint
                .contains(hint.trim_start_matches("Ctrl+"))
        );
        assert_eq!(desktop.state.settings.recording, Some(ShortcutSlot::Region));
        assert_eq!(desktop.state.settings.draft.shortcuts.region, "alt+F9");
    }

    // With a modifier these are keys like any other, and not an answer to the field.
    for (modifiers, code) in [
        (Modifiers::CONTROL | Modifiers::ALT, Code::Delete),
        (Modifiers::CONTROL, Code::Backspace),
        (Modifiers::CONTROL | Modifiers::SHIFT, Code::Escape),
    ] {
        desktop.record_shortcut_key(modifiers, Some(code));
        assert_ne!(desktop.state.settings.recording_hint, "");
        assert_eq!(desktop.state.settings.recording, Some(ShortcutSlot::Region));
        assert_eq!(desktop.state.settings.draft.shortcuts.region, "alt+F9");
    }

    record_key(desktop, Modifiers::empty(), Some(Code::Escape));
    assert_eq!(desktop.state.settings.recording_hint, "");
    assert_eq!(desktop.state.settings.draft.shortcuts.region, "alt+F9");

    for code in [Code::Backspace, Code::Delete] {
        desktop.edit_settings(|draft| draft.shortcuts.region = "alt+F9".to_owned());
        record_key(desktop, Modifiers::empty(), Some(code));
        assert_eq!(desktop.state.settings.recording_hint, "");
        assert_eq!(desktop.state.settings.draft.shortcuts.region, "");
        assert!(!desktop.state.settings.dirty);
    }
}

#[test]
fn a_combination_of_another_action_is_only_taken_after_a_question() {
    let mut fixture = without_shortcuts();
    let desktop = &mut fixture.desktop;

    desktop.edit_settings(|draft| draft.shortcuts.screen = "Ctrl+PrintScreen".to_owned());
    record_key(desktop, Modifiers::CONTROL, Some(Code::PrintScreen));

    let settings = &desktop.state.settings;

    assert_eq!(settings.recorded, Some(ShortcutSlot::Region));
    assert_eq!(
        settings.conflict.as_ref().unwrap().owner,
        ShortcutSlot::Screen
    );
    assert_eq!(settings.draft.shortcuts.region, "");

    desktop.take_shortcut_over();
    assert_eq!(
        desktop.state.settings.draft.shortcuts.region,
        "control+PrintScreen"
    );
    assert_eq!(desktop.state.settings.draft.shortcuts.screen, "");
    assert_eq!(desktop.state.settings.conflict, None);

    // Whatever changes afterwards answers the question as well.
    desktop.start_shortcut_recording(ShortcutSlot::Clipboard);
    desktop.record_shortcut_key(Modifiers::CONTROL, Some(Code::PrintScreen));
    assert!(desktop.state.settings.conflict.is_some());
    desktop.remove_shortcut(ShortcutSlot::Region);
    assert_eq!(desktop.state.settings.conflict, None);
    desktop.take_shortcut_over();
    assert_eq!(desktop.state.settings.draft.shortcuts.clipboard, "");
}

#[test]
fn a_header_that_was_typed_and_removed_leaves_no_change() {
    let mut fixture = Fixture::new();
    let desktop = &mut fixture.desktop;

    desktop.edit_settings(|draft| {
        draft.uploader_url = "https://uploads.example/upload".to_owned();
    });
    desktop.save_settings();
    desktop.edit_custom_header(|draft| draft.upload_header_name = "X-Key".to_owned());
    assert!(desktop.state.settings.dirty);
    desktop.edit_custom_header(|draft| draft.upload_header_name.clear());
    assert!(!desktop.state.settings.dirty);
}

#[test]
fn a_shortcut_field_stops_listening_when_its_section_or_page_is_left() {
    type Leave = fn(&mut Desktop);
    let mut fixture = without_shortcuts();
    let desktop = &mut fixture.desktop;
    let leave: [Leave; 4] = [
        |desktop| desktop.show_settings(SettingsSection::Upload),
        |desktop| desktop.show_page(Page::History),
        Desktop::save_settings,
        Desktop::discard_settings,
    ];

    for leave in leave {
        desktop.show_settings(SettingsSection::Capture);
        assert_eq!(desktop.state.page, Page::Settings);
        desktop.start_shortcut_recording(ShortcutSlot::Screen);
        // Another link to the same section is no reason to stop.
        desktop.show_settings(SettingsSection::Capture);
        desktop.show_page(Page::Settings);
        assert_eq!(desktop.state.settings.recording, Some(ShortcutSlot::Screen));

        leave(desktop);
        assert_eq!(desktop.state.settings.recording, None);
        assert_eq!(
            desktop.state.settings.hotkeys.headline,
            "Shortcuts disabled"
        );
        desktop.record_shortcut_key(Modifiers::empty(), Some(Code::KeyV));
        assert_eq!(desktop.state.settings.draft.shortcuts.screen, "");
    }
}

#[test]
fn mp4_setting_round_trips_and_marks_settings_dirty() {
    let mut fixture = Fixture::new();
    let desktop = &mut fixture.desktop;

    assert_eq!(
        desktop.state.settings.draft.recording_format,
        RecordingFormat::Webp
    );
    desktop.edit_settings(|draft| draft.recording_format = RecordingFormat::Mp4);
    assert!(desktop.state.settings.dirty);
    desktop.edit_settings(|draft| draft.recording_format = RecordingFormat::Webp);
    assert!(!desktop.state.settings.dirty);

    desktop.edit_settings(|draft| draft.recording_format = RecordingFormat::Mp4);
    desktop.save_settings();
    assert_eq!(
        desktop.state.settings.draft.recording_format,
        RecordingFormat::Mp4
    );
    assert!(!desktop.state.settings.dirty);
    assert_eq!(desktop.config().recording_format, RecordingFormat::Mp4);

    desktop.edit_settings(|draft| draft.recording_format = RecordingFormat::Webp);
    assert!(desktop.state.settings.dirty);
    assert_eq!(
        drafted(desktop).unwrap().recording_format,
        RecordingFormat::Webp
    );
    assert_eq!(
        fixture.saved_config().recording_format,
        RecordingFormat::Mp4
    );
}

#[test]
fn the_history_view_is_remembered_beside_a_draft() {
    let mut fixture = Fixture::new();

    fixture.desktop.set_history_view(HistoryView::Pictures);
    fixture.desktop.edit_settings(|_| {});
    assert!(!fixture.desktop.state.settings.dirty);
    assert_eq!(fixture.saved_config().history_view, HistoryView::Pictures);

    // Neither saving nor discarding other changes takes it back.
    fixture
        .desktop
        .edit_settings(|draft| draft.recording_fps = 60);
    fixture.desktop.set_history_view(HistoryView::List);
    assert!(fixture.desktop.state.settings.dirty);
    fixture.desktop.save_settings();
    assert_eq!(fixture.saved_config().history_view, HistoryView::List);
    assert_eq!(fixture.saved_config().recording_fps, 60);
}

#[test]
fn settings_mode_changes_preserve_drafts_without_blocking_captures() {
    let directory = tempfile::tempdir().unwrap();
    let mut saved = AppConfig {
        uploader_kind: UploaderKind::Custom,
        uploader_url: ENDPOINT.to_owned(),
        upload_header_name: "Authorization".to_owned(),
        upload_header_value: "fake-existing-secret".to_owned(),
        upload_header_endpoint: Some(ENDPOINT.to_owned()),
        lifetime_seconds: 43_200,
        recording_fps: 48,
        recording_max_seconds: 900,
        recording_max_gib: 3,
        capture_directory: directory.path().to_string_lossy().into_owned(),
        ..AppConfig::default()
    };

    saved.behavior.onboarding_complete = true;
    saved.behavior.tray_click_action = TrayClickAction::Show;
    saved.privacy.require_tor = true;
    saved.capture_naming.mode = CaptureNameMode::Custom;
    saved.capture_naming.custom_name = "project".to_owned();
    let mut fixture = Fixture::in_directory(directory, saved.clone(), false);

    fixture.desktop.set_settings_mode(SettingsMode::Advanced);
    fixture.desktop.edit_settings(|_| {});
    saved.settings_mode = SettingsMode::Advanced;
    assert!(!fixture.desktop.state.settings.dirty);
    assert!(fixture.desktop.state.settings.draft.behavior.save_captures);
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert!(fixture.desktop.can_start_job());
    assert_eq!(*fixture.desktop.config(), saved);
    assert_eq!(fixture.saved_config(), saved);
    assert_eq!(drafted(&fixture.desktop).unwrap(), saved);

    fixture.desktop.edit_settings(|draft| {
        draft.recording_fps = 24;
        draft.recording_max_seconds = 360;
        draft.lifetime_seconds = 5400;
        draft.privacy.require_tor = false;
        draft.capture_naming.custom_name = "edited-project".to_owned();
    });
    fixture
        .desktop
        .edit_custom_header(|draft| draft.upload_header_value = "fake-edited-secret".to_owned());
    fixture.desktop.set_settings_mode(SettingsMode::Simple);
    fixture.desktop.edit_settings(|_| {});
    saved.settings_mode = SettingsMode::Simple;
    assert!(fixture.desktop.state.settings.dirty);
    assert_eq!(*fixture.desktop.config(), saved);
    assert_eq!(fixture.saved_config(), saved);
    let simple_draft = drafted(&fixture.desktop).unwrap();

    assert_eq!(simple_draft.settings_mode, SettingsMode::Simple);
    assert_eq!(simple_draft.recording_fps, 24);
    assert_eq!(simple_draft.recording_max_seconds, 360);
    assert_eq!(simple_draft.lifetime_seconds, 5400);
    assert_eq!(simple_draft.upload_header_value, "fake-edited-secret");
    assert!(!simple_draft.privacy.require_tor);
    assert_eq!(simple_draft.capture_naming.custom_name, "edited-project");

    fixture.desktop.set_settings_mode(SettingsMode::Advanced);
    saved.settings_mode = SettingsMode::Advanced;
    assert_eq!(fixture.saved_config(), saved);
    let mut advanced_draft = drafted(&fixture.desktop).unwrap();

    assert_eq!(advanced_draft.settings_mode, SettingsMode::Advanced);
    advanced_draft.settings_mode = SettingsMode::Simple;
    assert_eq!(advanced_draft, simple_draft);

    fixture.desktop.discard_settings();
    assert_eq!(
        fixture.desktop.state.settings.draft.settings_mode,
        SettingsMode::Advanced
    );
    assert!(!fixture.desktop.state.settings.dirty);
    assert_eq!(drafted(&fixture.desktop).unwrap(), saved);

    fixture
        .desktop
        .edit_settings(|draft| draft.recording_fps = 60);
    fixture.desktop.save_settings();
    saved.recording_fps = 60;
    assert_eq!(*fixture.desktop.config(), saved);
    assert_eq!(fixture.saved_config(), saved);
    assert!(!fixture.desktop.state.settings.dirty);

    fixture.desktop.set_settings_mode(SettingsMode::Simple);
    saved.settings_mode = SettingsMode::Simple;
    assert_eq!(*fixture.desktop.config(), saved);
    assert_eq!(fixture.saved_config(), saved);
}

#[test]
fn uploader_readiness_validates_custom_target_without_validating_capture_preferences() {
    let mut config = AppConfig {
        uploader_kind: UploaderKind::Custom,
        uploader_url: ENDPOINT.to_owned(),
        ..AppConfig::default()
    };

    config.behavior.auto_upload_captures = false;
    // The forced proxy of the session has no influence on the readiness either.
    let mut fixture = Fixture::in_directory(tempfile::tempdir().unwrap(), config, true);
    let desktop = &mut fixture.desktop;

    assert!(desktop.proxy_is_forced());
    assert!(desktop.state.settings.uploader_ready);

    for endpoint in [
        "",
        "not a URL",
        "file:///tmp/upload",
        "ftp://uploads.example.test/upload",
    ] {
        desktop.edit_custom_endpoint(endpoint.to_owned());
        assert!(!is_draft_ready(desktop), "{endpoint}");
        // Uploads still go to the saved host.
        assert!(desktop.state.settings.uploader_ready, "{endpoint}");
        assert!(drafted(desktop).is_ok(), "{endpoint}");
    }

    desktop.edit_custom_endpoint(ENDPOINT.to_owned());
    assert!(is_draft_ready(desktop));
    desktop.edit_custom_header(|draft| {
        draft.upload_header_name = "Bad Header".to_owned();
        draft.upload_header_value = "fake-secret".to_owned();
    });
    assert!(!is_draft_ready(desktop));

    desktop.edit_settings(|draft| {
        draft.upload_header_name = "Authorization".to_owned();
        draft.upload_header_endpoint = Some(OTHER_ENDPOINT.to_owned());
    });
    assert!(!is_draft_ready(desktop));
    desktop.edit_settings(|draft| draft.upload_header_endpoint = Some(ENDPOINT.to_owned()));
    assert!(is_draft_ready(desktop));

    desktop.edit_settings(|draft| {
        draft.recording_fps = 0;
        draft.privacy.require_tor = true;
    });
    assert!(is_draft_ready(desktop));
    assert!(drafted(desktop).is_err());
}

fn is_draft_ready(desktop: &Desktop) -> bool {
    settings::upload_target(&desktop.state.settings.draft).is_ok()
}

#[test]
fn uploader_readiness_rejects_whitespace_credentials_and_accepts_accountless_providers() {
    for kind in UploaderKind::AVAILABLE {
        if kind == UploaderKind::Custom {
            continue;
        }

        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = kind;
            config
                .uploader_credentials
                .set_for_provider(kind, " \t\n ".to_owned());
        });
        let desktop = &mut fixture.desktop;

        assert_eq!(
            desktop.state.settings.uploader_ready,
            !kind.requires_credential(),
            "{kind:?}"
        );
        desktop.edit_settings(|draft| {
            draft
                .uploader_credentials
                .set_for_provider(kind, "fake-provider-credential".to_owned());
        });
        assert!(is_draft_ready(desktop), "{kind:?}");

        desktop.save_settings();
        assert_eq!(status(desktop), ("Ready", "Settings saved"), "{kind:?}");
        assert!(desktop.state.settings.uploader_ready, "{kind:?}");
    }

    for kind in [
        UploaderKind::Vgy,
        UploaderKind::Uguu,
        UploaderKind::TransferSh,
    ] {
        let fixture = Fixture::with_config(|config| config.uploader_kind = kind);

        assert!(!fixture.desktop.state.settings.uploader_ready, "{kind:?}");
    }
}

/// The host of a saved profile can close between two versions. Its captures go nowhere else.
#[test]
fn a_host_that_closed_is_told_at_the_start_and_never_replaced() {
    let mut fixture = Fixture::with_config(|config| config.uploader_kind = UploaderKind::Uguu);
    let desktop = &mut fixture.desktop;

    // An older version could still save both together.
    desktop.config.behavior.auto_upload_captures = true;
    let first = desktop.initial_status();

    desktop.tell(first);
    assert_eq!(desktop.state.page, Page::Settings);
    assert_eq!(desktop.state.settings.section, SettingsSection::Upload);
    assert_eq!(
        status(desktop),
        (
            "Setup required",
            "Choose a host, or turn off automatic uploads."
        )
    );

    desktop.take_effects();
    desktop.capture_screen();
    assert!(
        !desktop
            .take_effects()
            .iter()
            .any(|effect| matches!(effect, Effect::CaptureScreen(_)))
    );
    assert_eq!(status(desktop).0, "Settings incomplete");
    assert_eq!(
        desktop.state.latest.outcome.detail,
        "Uguu was shut down by its operator. Choose another host in Settings."
    );
    assert_eq!(fixture.saved_config().uploader_kind, UploaderKind::Uguu);
}

#[test]
fn forced_proxy_session_does_not_rewrite_the_saved_proxy_preference() {
    let directory = tempfile::tempdir().unwrap();
    let config = AppConfig {
        capture_directory: directory.path().to_string_lossy().into_owned(),
        ..AppConfig::default()
    };
    let mut fixture = Fixture::in_directory(directory, config, true);
    let desktop = &mut fixture.desktop;

    for mode in [SettingsMode::Simple, SettingsMode::Advanced] {
        desktop.set_settings_mode(mode);
        desktop.edit_settings(|_| {});
        assert!(desktop.proxy_is_forced());
        assert!(!desktop.state.settings.draft.privacy.require_tor);
        assert!(!desktop.state.settings.dirty);
        assert!(!drafted(desktop).unwrap().privacy.require_tor);
    }

    // Saving something else must not turn the session option into a preference.
    desktop.edit_settings(|draft| draft.recording_fps = 24);
    desktop.save_settings();
    assert!(desktop.proxy_is_forced());
    assert!(!desktop.config().privacy.require_tor);
    let saved = fixture.saved_config();

    assert_eq!(saved.recording_fps, 24);
    assert!(!saved.privacy.require_tor);
}

#[test]
fn settings_edits_replace_stale_confirmation_but_preserve_results_and_errors() {
    let mut fixture = Fixture::new();
    let desktop = &mut fixture.desktop;
    let saved_fps = desktop.config().recording_fps;

    finish_upload(desktop);
    let uploaded = desktop.state.latest.outcome.clone();

    assert_eq!(uploaded.headline, "Uploaded");
    assert_eq!(
        uploaded.detail,
        format!("Link copied to clipboard. {SAVED}")
    );

    for (finish, confirmation) in [
        (
            Desktop::save_settings as fn(&mut Desktop),
            ("Ready", "Settings saved"),
        ),
        (
            Desktop::discard_settings,
            ("Changes discarded", "The saved settings apply."),
        ),
    ] {
        desktop.edit_settings(|draft| draft.privacy.remove_exif ^= true);
        assert!(desktop.state.settings.dirty);
        finish(desktop);
        assert!(!desktop.state.settings.dirty);
        assert_eq!(status(desktop), confirmation);

        desktop.edit_settings(|draft| draft.recording_fps = 24);
        assert!(desktop.state.settings.dirty);
        assert_eq!(
            status(desktop),
            (
                "Unsaved settings",
                "Captures and uploads use the saved settings until you save."
            )
        );
        assert_eq!(desktop.state.latest.outcome, uploaded);

        desktop.edit_settings(|draft| draft.recording_fps = saved_fps);
        assert!(!desktop.state.settings.dirty);
        assert_eq!(status(desktop), ("Ready", "The saved settings apply."));
        assert_eq!(desktop.state.latest.outcome, uploaded);
    }

    for (happen, headline, detail) in [
        (
            refuse_settings as fn(&mut Desktop),
            "Settings not saved",
            "recording frame rate must be between 1 and 60 fps, got 0",
        ),
        (
            finish_upload,
            "Uploaded",
            &format!("Link copied to clipboard. {SAVED}"),
        ),
        (
            fail_capture,
            "Capture failed",
            "Screen access is unavailable",
        ),
    ] {
        happen(desktop);
        assert_eq!(status(desktop), (headline, detail));
        desktop.edit_settings(|draft| draft.recording_fps = 24);
        assert!(desktop.state.settings.dirty);
        assert_eq!(status(desktop), (headline, detail));
        desktop.edit_settings(|draft| draft.recording_fps = saved_fps);
        assert!(!desktop.state.settings.dirty);
        assert_eq!(status(desktop), (headline, detail));
    }
}

#[test]
fn endpoint_edits_clear_saved_headers_and_queued_targets_keep_their_destination() {
    let mut fixture = Fixture::with_config(|config| {
        config.uploader_kind = UploaderKind::Custom;
        config.uploader_url = ENDPOINT.to_owned();
        config.upload_header_name = "X-Api-Key".to_owned();
        config.upload_header_value = "fake-saved-secret".to_owned();
        config.upload_header_endpoint = Some(ENDPOINT.to_owned());
    });
    let desktop = &mut fixture.desktop;

    // This job waits for the worker while the settings below change.
    desktop.upload_clipboard();

    // Changing only the address cannot authorize the saved header for a new target.
    desktop.edit_settings(|draft| draft.uploader_url = OTHER_ENDPOINT.to_owned());
    assert!(settings::upload_target(&desktop.state.settings.draft).is_err());

    // The endpoint field clears the old credentials immediately.
    desktop.edit_custom_endpoint(OTHER_ENDPOINT.to_owned());
    let draft = &desktop.state.settings.draft;

    assert_eq!(draft.upload_header_name, "");
    assert_eq!(draft.upload_header_value, "");
    assert!(settings::upload_target(draft).is_ok());

    let queued = fixture.jobs.try_recv().unwrap().upload.unwrap().uploader;

    assert_eq!(queued.custom_url, ENDPOINT);
    assert_eq!(queued.header_value, "fake-saved-secret");
    assert!(queued.validate().is_ok());

    desktop.edit_custom_header(|draft| draft.upload_header_name = "X-Api-Key".to_owned());
    desktop.edit_custom_header(|draft| draft.upload_header_value = "fake-new-secret".to_owned());
    let target = settings::upload_target(&desktop.state.settings.draft).unwrap();

    assert_eq!(target.header_endpoint, OTHER_ENDPOINT);
    assert_eq!(target.header_value, "fake-new-secret");
}

#[test]
fn recording_limits_round_trip_through_the_draft() {
    let mut fixture = Fixture::new();

    fixture.desktop.edit_settings(|draft| {
        draft.recording_max_gib = 3;
        draft.recording_max_seconds = 3_600;
        draft.recording_fps = 24;
    });
    let drafted = drafted(&fixture.desktop).unwrap();

    fixture.desktop.save_settings();

    for config in [&drafted, &fixture.saved_config()] {
        assert_eq!(config.recording_max_gib, 3);
        assert_eq!(config.recording_max_seconds, 3_600);
        assert_eq!(config.recording_fps, 24);
    }
}

#[test]
fn settings_reset_is_a_draft_and_preserves_connections_and_capture_folder() {
    let mut fixture = Fixture::with_config(|config| {
        config.uploader_kind = UploaderKind::Sul;
        config.uploader_url = ENDPOINT.to_owned();
        config.upload_header_name = "X-Api-Key".to_owned();
        config.upload_header_value = "fake-key".to_owned();
        config.upload_header_endpoint = Some(ENDPOINT.to_owned());
        config.uploader_credentials.sul = "fake-sul-key".to_owned();
        config.behavior.auto_upload_captures = false;
        config.behavior.completion_sound = false;
    });
    let saved = fixture.desktop.config().clone();

    fixture.desktop.reset_settings();
    let desktop = &fixture.desktop;

    assert!(desktop.state.wizard.visible);
    let draft = settings::wizard_config(&desktop.state.wizard, desktop.config()).unwrap();

    assert_eq!(draft.uploader_kind, saved.uploader_kind);
    assert_eq!(draft.uploader_credentials, saved.uploader_credentials);
    assert_eq!(draft.uploader_url, saved.uploader_url);
    assert_eq!(draft.upload_header_name, saved.upload_header_name);
    assert_eq!(draft.upload_header_value, saved.upload_header_value);
    assert_eq!(draft.upload_header_endpoint, saved.upload_header_endpoint);
    assert_eq!(draft.capture_directory, saved.capture_directory);
    assert!(draft.behavior.completion_sound);
    assert!(
        !draft.behavior.auto_upload_captures,
        "a reset makes nothing public that was not public before"
    );

    // Until the setup is finished, the settings and the saved configuration stay as they were.
    assert!(!desktop.state.settings.draft.behavior.auto_upload_captures);
    assert!(!desktop.state.settings.draft.behavior.completion_sound);
    assert!(!desktop.state.settings.dirty);
    assert_eq!(*desktop.config(), saved);
    assert_eq!(fixture.saved_config(), saved);
}

#[test]
fn litterbox_settings_preserve_custom_expiry_and_queue_the_selected_retention() {
    for seconds in [0, 90] {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
            config.lifetime_seconds = seconds;
            config.behavior.auto_upload_captures = true;
        });
        let desktop = &mut fixture.desktop;

        assert_eq!(
            desktop.state.settings.draft.litterbox_retention,
            LitterboxRetention::SeventyTwoHours
        );
        desktop.edit_settings(|draft| {
            draft.litterbox_retention = LitterboxRetention::TwelveHours;
        });
        assert!(desktop.state.settings.dirty);
        let selected = drafted(desktop).unwrap();

        assert_eq!(selected.lifetime_seconds, seconds);
        assert_eq!(
            selected.litterbox_retention,
            LitterboxRetention::TwelveHours
        );

        desktop.save_settings();
        assert_eq!(*desktop.config(), selected);
        assert!(!desktop.state.settings.dirty);
        assert_eq!(
            desktop.state.settings.draft.litterbox_retention,
            LitterboxRetention::TwelveHours
        );

        desktop.upload_clipboard();
        assert_eq!(desktop.state.status.detail, "The link works for 12 hours.");
        let upload = fixture.jobs.try_recv().unwrap().upload.unwrap();

        assert_eq!(
            upload.uploader.litterbox_retention,
            LitterboxRetention::TwelveHours
        );
        assert_eq!(upload.lifetime_seconds, seconds);
    }
}

#[test]
fn a_running_job_keeps_the_settings_as_they_are_until_it_has_finished() {
    let mut fixture = Fixture::new();

    fixture.upload_clipboard();
    let desktop = &mut fixture.desktop;
    let saved = desktop.config().clone();

    assert!(desktop.state.work.is_busy());
    desktop.edit_settings(|draft| draft.recording_fps = 24);
    desktop.start_shortcut_recording(ShortcutSlot::Region);
    assert_eq!(desktop.state.settings.recording, None);

    for finish in [Desktop::save_settings, Desktop::discard_settings] {
        finish(desktop);
        assert_eq!(desktop.state.status.headline, "Uploading…");
        assert_eq!(desktop.state.settings.draft.recording_fps, 24);
        assert!(desktop.state.settings.dirty);
        assert_eq!(*desktop.config(), saved);
    }

    fail_capture(desktop);
    desktop.save_settings();
    assert_eq!(status(desktop), ("Ready", "Settings saved"));
    assert_eq!(desktop.config().recording_fps, 24);
    assert_eq!(fixture.saved_config().recording_fps, 24);
}

/// A setting was changed and is about to be saved, but the drive has not answered yet.
fn saved_on_a_slow_drive(save: impl Fn(&mut Desktop)) -> Fixture {
    for _ in 0..100 {
        let mut fixture = Fixture::new();

        fixture
            .desktop
            .edit_settings(|draft| draft.recording_fps = 24);
        fixture.desktop.patience = Duration::ZERO;
        save(&mut fixture.desktop);

        // Now and then the drive is quick enough even for that.
        if fixture.desktop.is_asking_a_drive() {
            assert!(fixture.desktop.state.settings.dirty);

            return fixture;
        }
    }

    panic!("the window has waited for the drive");
}

#[test]
fn settings_that_a_job_has_overtaken_say_that_they_are_not_saved() {
    let save_and_quit = |desktop: &mut Desktop| {
        desktop.quit_requested();
        desktop.save_and_quit();
    };

    for save in [Desktop::save_settings, save_and_quit] {
        let mut fixture = saved_on_a_slow_drive(save);
        let before = fixture.desktop.config().clone();

        fixture.effects();
        fixture.upload_clipboard();
        fixture.wait_for_drives();
        let settings = &fixture.desktop.state.settings;

        assert_eq!(
            settings.refusal(),
            "Wait until the upload is finished, then save again"
        );
        assert!(settings.dirty);
        assert_eq!(settings.draft.recording_fps, 24);
        assert_eq!(*fixture.desktop.config(), before);
        assert_eq!(fixture.desktop.state.status.headline, "Uploading…");

        // Whoever wanted to quit with everything saved is still here.
        fail_capture(&mut fixture.desktop);
        assert!(
            !fixture
                .effects()
                .iter()
                .any(|effect| matches!(effect, Effect::Quit))
        );
        fixture.desktop.save_settings();
        fixture.wait_for_drives();
        assert_eq!(fixture.desktop.state.settings.refusal(), "");
        assert_eq!(fixture.saved_config().recording_fps, 24);
    }

    // Whoever has gone on with the draft knows that it is not saved.
    for change in [
        |desktop: &mut Desktop| desktop.edit_settings(|draft| draft.recording_fps = 30),
        Desktop::discard_settings,
    ] {
        let mut fixture = saved_on_a_slow_drive(Desktop::save_settings);

        change(&mut fixture.desktop);
        fixture.upload_clipboard();
        fixture.wait_for_drives();
        assert_eq!(fixture.desktop.state.settings.refusal(), "");
        assert_ne!(fixture.saved_config().recording_fps, 24);
    }
}

#[test]
fn settings_that_cannot_be_stored_stay_a_draft() {
    let mut fixture = Fixture::new();
    let saved = fixture.desktop.config().clone();

    fixture.break_settings_table();
    let desktop = &mut fixture.desktop;

    desktop.edit_settings(|draft| draft.recording_fps = 24);
    desktop.save_settings();
    assert_eq!(
        status(desktop),
        (
            "Settings not saved",
            "Could not save settings: failed to save configuration"
        )
    );
    assert_eq!(
        desktop.state.settings.refusal(),
        desktop.state.status.detail
    );

    desktop.set_settings_mode(SettingsMode::Advanced);
    assert_eq!(
        status(desktop),
        (
            "Settings not saved",
            "Could not remember the settings view: failed to save configuration"
        )
    );
    assert_eq!(
        desktop.state.settings.draft.settings_mode,
        SettingsMode::Simple
    );
    assert_eq!(desktop.state.settings.draft.recording_fps, 24);
    assert!(desktop.state.settings.dirty);
    assert_eq!(*desktop.config(), saved);
}

#[test]
fn an_obstacle_to_saving_is_told_in_plain_words() {
    let mut fixture = Fixture::new();
    let database = fixture.directory.path().join("sharer.sqlite3");
    let connection = rusqlite::Connection::open(database).unwrap();
    let saved = fixture.desktop.config().clone();

    connection
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON settings
             BEGIN SELECT RAISE(ABORT, 'no room for more'); END",
        )
        .unwrap();
    let desktop = &mut fixture.desktop;

    desktop.edit_settings(|draft| draft.recording_fps = 24);
    desktop.save_settings();
    assert_eq!(
        desktop.state.settings.refusal(),
        "Could not save settings: failed to save configuration"
    );
    assert!(
        desktop
            .state
            .settings
            .error
            .as_ref()
            .unwrap()
            .chain
            .contains("no room for more")
    );

    connection.execute_batch("DROP TRIGGER full").unwrap();
    connection.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let began = Instant::now();

    desktop.save_settings();
    // The window answers nobody meanwhile, but most programs are done in a moment.
    assert!((LOCK_WAIT / 2..10 * LOCK_WAIT).contains(&began.elapsed()));
    assert!(desktop.state.settings.dirty);
    assert_eq!(desktop.state.settings.draft.recording_fps, 24);
    assert_eq!(*desktop.config(), saved);
    assert_eq!(
        desktop.state.settings.refusal(),
        "Could not save settings: another program is using the ShareR database"
    );
    assert!(
        desktop
            .state
            .settings
            .error
            .as_ref()
            .unwrap()
            .chain
            .contains("locked")
    );

    connection.execute_batch("COMMIT").unwrap();
    desktop.save_settings();
    assert_eq!(desktop.state.settings.error, None);
    assert_eq!(fixture.saved_config().recording_fps, 24);
}

#[test]
fn a_folder_is_tried_before_it_is_saved() {
    let mut fixture = Fixture::new();
    let saved = fixture.desktop.config().clone();
    let file = fixture.directory.path().join("file");
    let new = fixture.directory.path().join("new").join("folder");

    std::fs::write(&file, b"").unwrap();
    let desktop = &mut fixture.desktop;

    for (folder, reason) in [
        (String::new(), "enter a full path, or choose a folder"),
        (
            "captures".to_owned(),
            "enter a full path, or choose a folder",
        ),
        (file.display().to_string(), "this path leads to a file"),
    ] {
        desktop.edit_settings(|draft| draft.capture_directory.clone_from(&folder));
        desktop.save_settings();

        let refused = desktop.state.settings.refused_folder.clone().unwrap();

        assert_eq!((refused.path, refused.reason.as_str()), (folder, reason));
        assert!(desktop.state.settings.dirty);
        assert_eq!(*desktop.config(), saved);
    }

    // Without copies on this computer the folder does not matter.
    desktop.edit_settings(|draft| {
        draft.behavior.save_captures = false;
        draft.behavior.auto_upload_captures = true;
        draft.capture_directory = "captures".to_owned();
    });
    desktop.save_settings();
    assert_eq!(desktop.state.settings.refused_folder, None);

    desktop.edit_settings(|draft| {
        draft.behavior.save_captures = true;
        draft.capture_directory = new.display().to_string();
    });
    desktop.save_settings();
    assert!(!desktop.state.settings.dirty);
    assert_eq!(std::fs::read_dir(&new).unwrap().count(), 0);

    // The drive of a saved folder may be away. Everything else can still be saved.
    std::fs::remove_dir(&new).unwrap();
    desktop.edit_settings(|draft| draft.recording_fps = 24);
    desktop.save_settings();
    assert!(!desktop.state.settings.dirty);
    assert!(!new.exists());
}

/// Nobody can do anything with "not allowed" about a drive that is not connected.
#[cfg(target_os = "linux")]
#[test]
fn a_missing_drive_is_named_instead_of_the_refusal() {
    use std::io::ErrorKind;

    let directory = tempfile::tempdir().unwrap();
    let reason = |kind: ErrorKind, folder: &Path| {
        settings::obstacle(&std::io::Error::from(kind).into(), folder).unwrap()
    };

    for folder in ["/media/no-usb/Shots", "/run/media/somebody/no-usb/Shots"] {
        assert_eq!(
            reason(ErrorKind::PermissionDenied, Path::new(folder)),
            "the drive is not there"
        );
    }

    assert_eq!(
        reason(
            ErrorKind::PermissionDenied,
            &directory.path().join("no-folder").join("Shots")
        ),
        "the folder is not there, and ShareR is not allowed to create it"
    );
    assert_eq!(
        reason(ErrorKind::PermissionDenied, directory.path()),
        "ShareR is not allowed to write to this folder"
    );
}

/// `ShareR --init` works beside the running app, which shows the new host after its next start.
#[test]
fn nothing_that_is_saved_takes_back_what_another_process_has_stored() {
    let mut fixture = Fixture::with_config(|config| config.behavior.auto_upload_captures = true);
    let storage = fixture.open_storage();
    let mut stored = fixture.saved_config();

    stored.uploader_kind = UploaderKind::Imgur;
    stored.uploader_credentials.imgur = "fake-imgur-id".to_owned();
    stored.save(&storage).unwrap();

    fixture.desktop.set_history_view(HistoryView::Pictures);
    fixture.desktop.set_settings_mode(SettingsMode::Advanced);
    fixture.desktop.upload_new_captures(false);
    fixture
        .desktop
        .edit_settings(|draft| draft.recording_fps = 24);
    fixture.desktop.save_settings();
    stored.history_view = HistoryView::Pictures;
    stored.settings_mode = SettingsMode::Advanced;
    stored.behavior.auto_upload_captures = false;
    stored.recording_fps = 24;

    assert!(!fixture.desktop.state.settings.dirty);
    assert_eq!(fixture.saved_config(), stored);
}

/// The switch names the host of the running app, and so the next start has to use the same one.
#[test]
fn uploads_that_are_turned_on_go_to_the_host_that_was_shown() {
    let turn_on: [fn(&mut Desktop); 2] = [
        |desktop| desktop.upload_new_captures(true),
        |desktop| {
            desktop.edit_settings(|draft| draft.behavior.auto_upload_captures = true);
            desktop.save_settings();
        },
    ];

    for turn_on in turn_on {
        let mut fixture = Fixture::new();
        let mut stored = fixture.saved_config();
        let shown = fixture.desktop.config().uploader_kind;

        stored.uploader_kind = UploaderKind::Imgur;
        stored.uploader_credentials.imgur = "fake-imgur-id".to_owned();
        stored.save(&fixture.open_storage()).unwrap();
        turn_on(&mut fixture.desktop);
        stored.uploader_kind = shown;
        stored.behavior.auto_upload_captures = true;

        assert_eq!(fixture.saved_config(), stored);
    }
}

/// Setup leaves the address of a header that was typed and removed again.
#[test]
fn a_header_that_is_gone_does_not_bring_the_old_server_back() {
    let mut fixture = Fixture::with_config(|config| {
        config.uploader_url = ENDPOINT.to_owned();
        config.upload_header_endpoint = Some(ENDPOINT.to_owned());
    });
    let mut stored = fixture.saved_config();

    stored.uploader_kind = UploaderKind::Custom;
    stored.uploader_url = OTHER_ENDPOINT.to_owned();
    stored.upload_header_name = "Authorization".to_owned();
    stored.upload_header_value = "fake-new-key".to_owned();
    stored.upload_header_endpoint = Some(OTHER_ENDPOINT.to_owned());
    stored.save(&fixture.open_storage()).unwrap();

    fixture
        .desktop
        .edit_settings(|draft| draft.recording_fps = 24);
    fixture.desktop.save_settings();
    stored.recording_fps = 24;

    assert!(!fixture.desktop.state.settings.dirty);
    assert_eq!(fixture.saved_config(), stored);
}

#[test]
fn shortcuts_that_cannot_be_registered_leave_the_saved_ones_active() {
    let mut fixture = without_shortcuts();
    let desktop = &mut fixture.desktop;
    let saved = desktop.config().clone();
    let mut next = saved.clone();

    next.recording_fps = 24;
    next.shortcuts.region = "not a shortcut".to_owned();
    let error = desktop.apply_settings(next).unwrap_err().to_string();

    assert!(error.starts_with("invalid region shortcut: "), "{error}");
    assert_eq!(
        desktop.state.settings.hotkeys.headline,
        "Shortcuts disabled"
    );
    assert_eq!(*desktop.config(), saved);
    assert_eq!(fixture.saved_config(), saved);
}

#[test]
fn a_chosen_capture_folder_is_only_a_draft() {
    let mut fixture = Fixture::new();
    let saved = PathBuf::from(&fixture.desktop.config().capture_directory);
    let chosen = fixture.directory.path().join("chosen");

    for current in [&saved, &chosen] {
        fixture.desktop.choose_capture_folder();
        assert!(matches!(
            fixture.effects().as_slice(),
            [Effect::PickCaptureFolder(folder)] if folder == current
        ));
        fixture.desktop.capture_folder_chosen(&chosen);
        assert!(fixture.desktop.state.settings.dirty);
    }

    assert_eq!(
        Path::new(&fixture.desktop.config().capture_directory),
        saved
    );
    fixture.desktop.save_settings();
    assert_eq!(Path::new(&fixture.saved_config().capture_directory), chosen);
}

/// The settings are text without spaces around it, and another folder may have that name.
#[test]
fn a_chosen_folder_that_cannot_be_stored_as_it_is_leaves_the_last_one() {
    #[cfg(unix)]
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

    let mut fixture = Fixture::new();
    let folder = fixture.directory.path().to_owned();
    let chosen = folder.join("Bilder \u{5199}\u{771f}");
    let refused = [
        folder.join("captures "),
        #[cfg(unix)]
        folder.join(OsStr::from_bytes(b"captures-\xff")),
        #[cfg(unix)]
        folder.join(OsStr::from_bytes(b"\xff")).join("captures"),
    ];

    for is_setup in [false, true] {
        let drafted = |desktop: &Desktop| {
            let state = &desktop.state;
            let draft = if is_setup {
                &state.wizard.draft
            } else {
                &state.settings.draft
            };

            draft.capture_directory.clone()
        };
        let choose = |desktop: &mut Desktop, path: &Path| {
            if is_setup {
                desktop.choose_setup_folder();
            } else {
                desktop.choose_capture_folder();
            }

            desktop.capture_folder_chosen(path);
            assert!(!desktop.state.wizard.picks_folder);
        };
        let desktop = &mut fixture.desktop;

        if is_setup {
            desktop.discard_settings();
            desktop.restart_setup();
        }

        let before = desktop.state.settings.dirty;
        let last = drafted(desktop);

        for path in &refused {
            desktop.dismiss_notice();
            choose(desktop, path);
            let notice = desktop.state.notice.as_ref().unwrap();

            assert!(notice.failed);
            assert!(notice.text.starts_with("This folder cannot be used: "));
            assert_eq!(drafted(desktop), last, "{}", path.display());
            assert_eq!(desktop.state.settings.dirty, before);
        }

        choose(desktop, &chosen);
        assert_eq!(Path::new(&drafted(desktop)), chosen);
    }
}

#[test]
fn the_tray_opens_the_folder_of_the_captures_and_not_the_one_of_the_draft() {
    let mut fixture = Fixture::new();
    let saved = PathBuf::from(&fixture.desktop.config().capture_directory);
    let drafted = fixture.directory.path().join("drafted");

    fixture.desktop.capture_folder_chosen(&drafted);
    // An older failure is no reason to cover the folder with the window.
    fail_capture(&mut fixture.desktop);
    fixture.effects();
    fixture.desktop.opener = |folder| {
        assert_eq!(Path::new(folder).file_name().unwrap(), "captures");

        Ok(())
    };
    fixture.desktop.run(TrayAction::OpenCaptureFolder);
    fixture.wait_for_opening();
    assert!(saved.is_dir());
    assert!(!drafted.exists());
    assert!(fixture.effects().is_empty());

    // Without a program for folders there is something to tell.
    fixture.desktop.opener = |_| Err(std::io::ErrorKind::NotFound.into());
    fixture.desktop.run(TrayAction::OpenCaptureFolder);
    fixture.wait_for_opening();
    assert!(fixture.desktop.state.notice.take().unwrap().failed);
    assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));

    // The answer can come late, and the window must not get into a picture.
    fixture.desktop.run(TrayAction::OpenCaptureFolder);
    fixture.desktop.capture_screen();
    let Some(Effect::CaptureScreen(capture)) = fixture.effects().pop() else {
        panic!("the picture of the screen was not requested");
    };

    fixture.wait_for_opening();
    assert!(fixture.effects().is_empty());
    fixture
        .desktop
        .screen_captured(*capture, Err(Canceled.into()));
    assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));

    // Nothing can be created in place of a file, so this never reaches a file manager.
    std::fs::remove_dir(&saved).unwrap();
    std::fs::write(&saved, "").unwrap();
    fixture.desktop.run(TrayAction::OpenCaptureFolder);
    let (headline, detail) = status(&fixture.desktop);

    assert_eq!(headline, "Could not open the folder");
    assert!(detail.contains(&*saved.to_string_lossy()), "{detail}");
    assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));
}
