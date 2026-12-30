//! What closing, quitting, and hiding do to drafts, results, and running work.

use std::{path::Path, time::Instant};

use image::RgbaImage;
use sharer::{
    capture::CapturedScreen, config::AppConfig, history::HistoryEntry, upload::UploaderKind,
};

use super::support::{Fixture, take_away, upload_source_of_latest};
use crate::{
    app::{
        artifact::CaptureTarget,
        desktop::{DesktopEvent, Effect, TrayIcon},
        history::{FILE_NOT_FOUND, LocalFileAction, RowToken},
        job::{FailureStage, JobResult, ProcessedUpload},
        region::RegionRequest,
        result::SAVED,
        state::{Failure, NoticeArea, Page, SelectionPurpose, Status, Tone, WindowPresence},
    },
    tray::TrayAction,
};

mod captures;
mod closing;
mod slips;

/// One thing that the user or the worker does.
type Step = fn(&mut Fixture);

const UNSAVED_ENDPOINT: &str = "https://unsaved.example/upload";
const PUBLIC_LINK: &str = "https://public.example/previous";
const DELETION_LINK: &str = "https://delete.example/fake-capability";

/// Somebody looks at the window, and the tray icon is there as well.
fn opened(change: impl FnOnce(&mut AppConfig)) -> Fixture {
    let mut fixture = Fixture::with_config(change);

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Ready));
    fixture.desktop.window_shown();
    fixture
}

fn handle(fixture: &mut Fixture, event: DesktopEvent) {
    fixture.desktop.handle(event, Instant::now());
}

/// Do with the window what the shell does, and return everything it was asked for.
fn perform(fixture: &mut Fixture) -> Vec<Effect> {
    let effects = fixture.effects();
    let desktop = &mut fixture.desktop;

    for effect in &effects {
        match effect {
            Effect::ShowWindow | Effect::OfferWindow => desktop.window_shown(),

            Effect::RestoreWindow | Effect::StandBeside(_)
                if desktop.state.window == WindowPresence::Hidden =>
            {
                desktop.window_shown();
            }

            Effect::HideWindow | Effect::CaptureScreen(_) | Effect::SelectRegion(_) => {
                desktop.window_hidden();
            }

            Effect::CloseWindow => desktop.window_closed(),

            _ => {}
        }
    }

    effects
}

/// The selection that was just requested. The window has left the screen for it.
fn requested_region(fixture: &mut Fixture) -> Box<RegionRequest> {
    let mut effects = perform(fixture);

    assert_eq!(effects.len(), 1, "{effects:?}");

    match effects.pop() {
        Some(Effect::SelectRegion(request)) => request,
        effect => panic!("expected a region selection, got {effect:?}"),
    }
}

/// Select the middle of a small display.
fn choose_region(fixture: &mut Fixture, request: &RegionRequest) {
    let screen = CapturedScreen::from_preview(RgbaImage::new(64, 48), (0, 0));

    fixture.choose(request, screen, [0.25, 0.25, 0.5, 0.5]);
}

/// Start to record a region.
///
/// Native Wayland refuses to start a recording, so the selection begins as a screenshot.
fn record_region(fixture: &mut Fixture) {
    fixture.desktop.capture_region();
    let mut request = requested_region(fixture);

    request.purpose = SelectionPurpose::Recording;
    choose_region(fixture, &request);
    assert!(fixture.desktop.state.work.is_recording());
}

fn succeeded(entry: HistoryEntry) -> DesktopEvent {
    let local_copy = (!entry.local_path.is_empty()).then(|| entry.local_path.clone().into());

    DesktopEvent::Job(JobResult::Success(Box::new(ProcessedUpload {
        was_unwanted: false,
        was_rescued: false,
        entry,
        history_warning: None,
        clipboard_warning: None,
        copied: None,
        local_copy,
        capture_warnings: Vec::new(),
        refused_folder: None,
        upload_failure: None,
        undecided: None,
        unsaved: None,
        original: None,
        lost_copy: None,
    })))
}

fn failed(stage: FailureStage, message: &str) -> DesktopEvent {
    DesktopEvent::Job(JobResult::Error {
        failure: Failure::new(stage, message),
        payload: None,
    })
}

const fn capture_complete(restore_window: bool) -> DesktopEvent {
    DesktopEvent::Job(JobResult::CaptureComplete { restore_window })
}

/// Write a small file and list it in the history.
fn saved_capture(fixture: &Fixture, filename: &str) -> HistoryEntry {
    listed_capture(fixture, filename, "", "")
}

/// Like [`saved_capture`], with the links of an upload.
fn uploaded_capture(fixture: &Fixture, filename: &str) -> HistoryEntry {
    listed_capture(fixture, filename, PUBLIC_LINK, DELETION_LINK)
}

fn listed_capture(fixture: &Fixture, filename: &str, link: &str, delete_url: &str) -> HistoryEntry {
    let path = fixture.directory.path().join(filename);

    std::fs::write(&path, [1, 2, 3]).unwrap();
    let mut entry = HistoryEntry {
        link: link.to_owned(),
        delete_url: delete_url.to_owned(),
        ..HistoryEntry::local(filename.to_owned(), 3, &path)
    };

    entry.id = fixture.open_storage().insert_history(&entry).unwrap();
    entry
}

/// Load the history page again and find one of its rows.
fn row(fixture: &mut Fixture, filename: &str) -> RowToken {
    fixture.desktop.retry_history();
    fixture.desktop.wait_for_history();

    fixture
        .desktop
        .state
        .history
        .rows
        .iter()
        .find(|row| row.filename.as_ref() == filename)
        .expect("the capture must be listed")
        .token
}

/// Try to open a file from the history that somebody else has deleted.
fn open_vanished_file(fixture: &mut Fixture) {
    let entry = saved_capture(fixture, "vanished.png");
    let token = row(fixture, "vanished.png");

    take_away(&entry.local_path);
    fixture
        .desktop
        .run_file_action(CaptureTarget::Row(token), LocalFileAction::Open);
}

fn remove_from_history(fixture: &mut Fixture, filename: &str) {
    let token = row(fixture, filename);

    fixture.desktop.ask_remove_history_entry(token);
    fixture.desktop.answer_confirmation(true);
}

fn delete_local_file(fixture: &mut Fixture, filename: &str) {
    let token = row(fixture, filename);

    fixture.desktop.ask_delete_local_file(token);
    fixture.desktop.answer_confirmation(true);
}

/// The feedback of the last action in the history, and whether it failed.
fn history_feedback(fixture: &Fixture) -> Option<(&str, bool)> {
    let notice = fixture.desktop.state.notice.as_ref()?;

    assert_eq!(notice.area, NoticeArea::History);

    Some((notice.text.as_str(), notice.failed))
}

#[test]
fn a_window_opens_with_the_newest_records() {
    let mut fixture = Fixture::new();

    saved_capture(&fixture, "capture.png");
    // The window is not there yet, and its first frame should not have to wait.
    fixture.desktop.window_is_coming();
    fixture.desktop.wait_for_history();
    assert_eq!(fixture.desktop.state.history.recent.len(), 1);

    fixture.desktop.window_shown();
    assert!(fixture.desktop.state.history.is_loaded(), "it asks once");

    fixture.desktop.window_closed();
    fixture.desktop.window_shown();
    assert!(fixture.desktop.state.history.is_checking());
}

#[test]
fn the_drawing_of_the_desktop_is_renewed_when_somebody_comes_back() {
    let mut fixture = opened(|_| {});
    let is_asked = |fixture: &mut Fixture| {
        fixture.desktop.window_activated();

        let effects = perform(fixture);

        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LookAtDesktop))
    };

    assert!(is_asked(&mut fixture));

    // The windows of ShareR are on their way, and so is the picture.
    fixture.desktop.capture_region();
    assert!(!is_asked(&mut fixture));
}

#[test]
fn closing_to_tray_preserves_settings_and_setup_drafts() {
    for (dirty, setup) in [(true, false), (false, true), (false, false)] {
        let mut fixture = opened(|_| {});
        let desktop = &mut fixture.desktop;

        if dirty {
            desktop.edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
        }

        if setup {
            desktop.restart_setup();
            desktop.edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Litterbox));
            desktop.edit_wizard_endpoint(UNSAVED_ENDPOINT.to_owned());
        }

        desktop.close_requested();
        let effects = perform(&mut fixture);

        if !dirty && !setup {
            assert!(matches!(effects.as_slice(), [Effect::CloseWindow]));
            assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);

            continue;
        }

        assert!(matches!(effects.as_slice(), [Effect::HideWindow]));
        assert_eq!(fixture.desktop.state.window, WindowPresence::Hidden);
        handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Show));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowWindow]
        ));
        let state = &fixture.desktop.state;

        assert_eq!(state.window, WindowPresence::Shown);
        assert_eq!(state.settings.dirty, dirty);
        assert_eq!(state.wizard.visible, setup);

        if dirty {
            assert_eq!(state.settings.draft.uploader_url, UNSAVED_ENDPOINT);
        }

        if setup {
            assert_eq!(state.wizard.draft.uploader_url, UNSAVED_ENDPOINT);
            assert_eq!(state.wizard.provider, Some(UploaderKind::Litterbox));
        }
    }
}

#[test]
fn cancelled_quit_returns_to_settings_without_discarding_the_draft() {
    let mut fixture = opened(|_| {});

    fixture
        .desktop
        .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
    fixture.desktop.show_page(Page::Capture);
    fixture.desktop.quit_requested();
    assert!(fixture.desktop.state.confirmation.is_some());
    fixture.desktop.answer_confirmation(false);
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow]
    ));
    let state = &fixture.desktop.state;

    assert_eq!(state.window, WindowPresence::Shown);
    assert_eq!(state.page, Page::Settings);
    assert!(state.settings.dirty);
    assert_eq!(state.settings.draft.uploader_url, UNSAVED_ENDPOINT);

    fixture.desktop.quit_requested();
    fixture.desktop.answer_confirmation(true);
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow, Effect::Quit]
    ));

    // Saved settings do not trigger a question.
    fixture.desktop.save_settings();
    assert!(!fixture.desktop.state.settings.dirty);
    fixture.desktop.quit_requested();
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

#[test]
fn history_action_feedback_preserves_capture_and_upload_status() {
    let situations: [(&str, Step); 3] = [
        ("Capture failed", |fixture| {
            handle(
                fixture,
                failed(FailureStage::Capture, "No screen could be captured"),
            );
        }),
        ("Uploaded", |fixture| {
            let entry = uploaded_capture(fixture, "latest.png");

            handle(fixture, succeeded(entry));
        }),
        ("Uploading…", Fixture::upload_clipboard),
    ];
    let history_actions: [(&str, bool, Step); 2] = [
        (FILE_NOT_FOUND, true, open_vanished_file),
        ("History entry removed", false, |fixture| {
            saved_capture(fixture, "unwanted.png");
            remove_from_history(fixture, "unwanted.png");
        }),
    ];

    for (headline, happen) in situations {
        let mut fixture = opened(|_| {});

        happen(&mut fixture);
        let status = fixture.desktop.state.status.clone();
        let work = fixture.desktop.state.work.clone();
        let outcome = fixture.desktop.state.latest.outcome.clone();

        assert_eq!(status.headline, headline);

        for (feedback, is_failure, act) in history_actions {
            act(&mut fixture);
            assert_eq!(history_feedback(&fixture), Some((feedback, is_failure)));
            assert_eq!(fixture.desktop.state.status, status);
            assert_eq!(fixture.desktop.state.work, work);
            assert_eq!(fixture.desktop.state.latest.outcome, outcome);
        }
    }
}

#[test]
fn new_upload_clears_previous_history_feedback() {
    let mut fixture = opened(|_| {});
    let entry = uploaded_capture(&fixture, "latest.png");

    fixture.desktop.show_page(Page::History);
    open_vanished_file(&mut fixture);
    assert_eq!(history_feedback(&fixture), Some((FILE_NOT_FOUND, true)));
    fixture.desktop.upload_clipboard();
    assert!(fixture.jobs.try_recv().is_ok());
    assert!(fixture.desktop.state.work.is_busy());
    assert_eq!(history_feedback(&fixture), None);

    // Completing the job cannot reveal feedback from the previous history action.
    handle(&mut fixture, succeeded(entry));
    assert!(!fixture.desktop.state.work.is_busy());
    assert_eq!(history_feedback(&fixture), None);
    assert_eq!(fixture.desktop.state.status.headline, "Uploaded");
}

#[test]
fn deleted_history_file_invalidates_latest_activity_only_when_the_path_matches() {
    // Row identifiers can be reused, so neither an equal nor a different one proves anything.
    for receipt_names_its_row in [true, false] {
        let mut fixture = opened(|_| {});
        let latest = saved_capture(&fixture, "latest.png");
        let other = saved_capture(&fixture, "other.png");
        let entry_id = if receipt_names_its_row {
            latest.id
        } else {
            other.id
        };
        let outcome = Status::new(Tone::Success, SAVED, "");

        handle(
            &mut fixture,
            succeeded(HistoryEntry {
                id: entry_id,
                ..latest.clone()
            }),
        );

        delete_local_file(&mut fixture, "other.png");
        assert!(!Path::new(&other.local_path).exists());
        assert_eq!(
            fixture.desktop.state.latest.receipt.local_path,
            latest.local_path
        );
        assert_eq!(fixture.desktop.state.latest.outcome, outcome);
        assert_eq!(*fixture.desktop.state.status, outcome);

        delete_local_file(&mut fixture, "latest.png");
        assert!(!Path::new(&latest.local_path).exists());
        assert_eq!(fixture.desktop.state.latest.receipt.local_path, "");
        let outcome = &fixture.desktop.state.latest.outcome;

        assert_eq!(outcome.headline, SAVED);
        assert!(outcome.detail.contains("The file no longer exists"));
        assert_eq!(&*fixture.desktop.state.status, outcome);
    }
}

#[test]
fn capture_completion_releases_stop_control_and_failure_preserves_previous_receipt() {
    let mut fixture = opened(|_| {});
    let entry = uploaded_capture(&fixture, "previous.webp");

    handle(&mut fixture, succeeded(entry.clone()));
    let receipt = fixture.desktop.state.latest.receipt.clone();
    let outcome = fixture.desktop.state.latest.outcome.clone();

    record_region(&mut fixture);
    assert!(fixture.desktop.recording_stop.is_some());

    handle(&mut fixture, capture_complete(false));
    assert!(!fixture.desktop.state.work.is_recording());
    assert!(fixture.desktop.state.work.is_busy());
    assert!(fixture.desktop.recording_stop.is_none());

    handle(
        &mut fixture,
        failed(FailureStage::Capture, "capture unavailable"),
    );
    assert!(!fixture.desktop.state.work.is_busy());
    assert_eq!(fixture.desktop.state.status.headline, "Capture failed");
    assert_eq!(fixture.desktop.state.status.detail, "capture unavailable");
    let latest = &fixture.desktop.state.latest;

    assert_eq!(latest.receipt.link, PUBLIC_LINK);
    assert_eq!(latest.receipt.local_path, entry.local_path);
    assert_eq!(latest.receipt.delete_url, DELETION_LINK);
    assert!(latest.receipt.history_saved);
    assert_eq!(latest.receipt, receipt);
    assert_eq!(latest.outcome, outcome);
    assert!(latest.ended.is_some());
}

#[test]
fn removing_latest_history_marks_its_receipt_unsaved_without_losing_recovery_links() {
    let mut fixture = opened(|_| {});
    let entry = uploaded_capture(&fixture, "capture.webp");

    saved_capture(&fixture, "unrelated.png");
    handle(&mut fixture, succeeded(entry.clone()));

    remove_from_history(&mut fixture, "unrelated.png");
    assert_eq!(
        history_feedback(&fixture),
        Some(("History entry removed", false))
    );
    assert!(fixture.desktop.state.latest.receipt.history_saved);

    remove_from_history(&mut fixture, "capture.webp");
    let receipt = fixture.desktop.state.latest.receipt.clone();

    assert!(!receipt.history_saved);
    assert_eq!(receipt.delete_url, DELETION_LINK);
    assert_eq!(receipt.local_path, entry.local_path);
    assert_eq!(receipt.link, PUBLIC_LINK);

    // The next window must not claim that the history still has it.
    fixture.desktop.close_requested();
    perform(&mut fixture);
    assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);
    fixture.desktop.window_shown();
    assert_eq!(fixture.desktop.state.latest.receipt, receipt);
}

#[test]
fn an_open_setup_a_job_and_a_question_let_no_job_start() {
    let mut fixture = opened(|_| {});
    // Without a result that can still be uploaded, "Upload" would do nothing anyway.
    let latest = saved_capture(&fixture, "latest.png");

    handle(&mut fixture, succeeded(latest));
    assert!(upload_source_of_latest(&fixture.desktop).is_ok());

    fixture.desktop.restart_setup();
    assert_no_job_can_start(&mut fixture);
    fixture.desktop.skip_setup();

    fixture.desktop.upload_clipboard();
    assert!(fixture.jobs.try_recv().is_ok());
    assert_no_job_can_start(&mut fixture);
    handle(
        &mut fixture,
        failed(FailureStage::Upload, "server unavailable"),
    );

    saved_capture(&fixture, "capture.png");
    let token = row(&mut fixture, "capture.png");

    fixture.desktop.ask_remove_history_entry(token);
    assert_no_job_can_start(&mut fixture);
    fixture.desktop.answer_confirmation(false);

    assert!(fixture.desktop.can_start_job());
    fixture.desktop.capture_region();
    requested_region(&mut fixture);
}

/// Try the buttons, and the tray menu, which runs the same actions as the shortcuts.
fn assert_no_job_can_start(fixture: &mut Fixture) {
    let work = fixture.desktop.state.work.clone();
    let file = fixture.directory.path().join("file.bin");
    let desktop = &mut fixture.desktop;

    assert!(!desktop.can_start_job());
    desktop.capture_region();
    desktop.capture_screen();
    desktop.toggle_recording();
    desktop.upload_clipboard();
    desktop.choose_file();
    desktop.upload_file(file);
    desktop.upload(CaptureTarget::Latest);
    assert!(desktop.take_effects().is_empty());

    for action in [
        TrayAction::Region,
        TrayAction::Screenshot,
        TrayAction::Recording,
        TrayAction::Clipboard,
        TrayAction::ChooseFile,
    ] {
        handle(fixture, DesktopEvent::TrayMenu(action));
        // The window shows what is in the way.
        assert!(matches!(perform(fixture).as_slice(), [Effect::ShowWindow]));
    }

    assert_eq!(fixture.desktop.state.work, work);
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn windows_gets_the_identifier_of_the_macos_bundle() {
    let bundle = include_str!("../../../assets/macos/Info.plist");
    let identifier = format!(
        "<key>CFBundleIdentifier</key>\n    <string>{}</string>",
        crate::app::APP_IDENTIFIER
    );

    assert!(bundle.replace("\r\n", "\n").contains(&identifier));
}
