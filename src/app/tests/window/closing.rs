//! Every way to close the window or to leave the application.

use std::{mem, sync::mpsc, thread, time::Duration};

use sharer::{
    config::ShortcutConfig,
    history::{HistoryFilter, HistorySort, HistorySortColumn},
    upload::UploadPayload,
};

use super::{
    super::support::{Fixture, forget_tray, processed},
    PUBLIC_LINK, Step, UNSAVED_ENDPOINT, capture_complete, choose_region, failed, handle, opened,
    perform, record_region, remove_from_history, requested_region, row, saved_capture, succeeded,
    uploaded_capture,
};
use crate::{
    app::{
        desktop::{Desktop, DesktopEvent, Effect, TrayIcon},
        ffmpeg_setup::EncoderEvent,
        job::{FailureStage, JobResult, JobSource, ProcessedUpload},
        quitting::BLOCKED_BY_ENCODER,
        slip::Slip,
        state::{
            Failure, HistoryLoad, NoticeArea, Page, Receipt, SettingsSection, ShortcutSlot,
            UpdateState, WindowPresence, Work,
        },
    },
    tray::TrayAction,
    update::UpdateCheck,
};

/// Capture a region up to the point where its file is written.
fn save_region(fixture: &mut Fixture) {
    fixture.desktop.capture_region();
    let request = requested_region(fixture);

    choose_region(fixture, &request);
    perform(fixture);
    assert_eq!(fixture.desktop.state.work, Work::Saving);
}

fn upload_clipboard(fixture: &mut Fixture) {
    fixture.upload_clipboard();
    assert!(fixture.desktop.state.work.is_uploading());
}

fn offer_encoder(fixture: &mut Fixture) {
    fixture.desktop.offer_encoder_from(None);
    assert_eq!(fixture.desktop.state.work, Work::EncoderSetup);
}

fn finish_recording(fixture: &mut Fixture) {
    record_region(fixture);
    handle(fixture, capture_complete(false));
    assert_eq!(fixture.desktop.state.work, Work::Encoding);
}

/// Work that goes on until its file is complete.
const FINISHING: [Step; 2] = [save_region, finish_recording];

/// The answer to a refused close or quit. The headline still names the running work.
fn assert_refusal_is_explained(fixture: &Fixture, headline: &str, reason: &str) {
    let state = &fixture.desktop.state;
    let notice = state.notice.as_ref().unwrap();

    assert_eq!(state.status.headline, headline);
    assert_eq!(state.status.detail, reason);
    assert_eq!(notice.area, NoticeArea::Application);
    assert_eq!(notice.text, reason);
    assert!(notice.failed);
}

const fn is_leaving(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::Quit | Effect::CloseWindow | Effect::HideWindow
    )
}

/// The title of the question that is open.
fn asked(fixture: &Fixture) -> &'static str {
    fixture
        .desktop
        .state
        .confirmation
        .as_ref()
        .expect("there must be a question")
        .title
}

/// The one question that protects unsaved settings.
fn assert_asks_about_the_draft(fixture: &Fixture) {
    let state = &fixture.desktop.state;
    let question = state.confirmation.as_ref().unwrap();

    assert_eq!(question.title, "Save your changes before you quit?");
    assert_eq!(question.target, "Unsaved settings");
    assert_eq!(question.action_label, "Discard and quit");
    assert_eq!(state.window, WindowPresence::Shown);
    assert_eq!(state.page, Page::Settings);
    assert_eq!(state.settings.draft.uploader_url, UNSAVED_ENDPOINT);
}

#[test]
fn closing_the_window_to_the_tray_lets_running_work_go_on() {
    for start in [
        save_region,
        record_region,
        finish_recording,
        upload_clipboard as Step,
    ] {
        let mut fixture = opened(|_| {});

        start(&mut fixture);
        perform(&mut fixture);
        let work = fixture.desktop.state.work.clone();

        fixture.desktop.close_requested();
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::CloseWindow]
        ));
        assert_eq!(fixture.desktop.state.work, work);
        assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);
        assert!(!fixture.desktop.cancellation.is_cancelled());

        // Its end needs no window, and does not quit either.
        let entry = saved_capture(&fixture, "capture.png");

        handle(&mut fixture, succeeded(entry));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowSlip]
        ));
    }
}

/// The dialog has buttons of its own that end the setup.
#[test]
fn the_encoder_setup_is_the_only_work_that_refuses_to_quit() {
    for minimize_to_tray in [true, false] {
        let mut fixture = opened(|config| config.behavior.minimize_to_tray = minimize_to_tray);

        offer_encoder(&mut fixture);
        let headline = fixture.desktop.state.status.headline.clone();

        for leave in [
            Desktop::close_requested,
            Desktop::quit_requested as fn(&mut Desktop),
        ] {
            leave(&mut fixture.desktop);
            let effects = perform(&mut fixture);

            assert!(!effects.iter().any(is_leaving), "{effects:?}");
            assert_eq!(fixture.desktop.state.work, Work::EncoderSetup);
            assert_refusal_is_explained(&fixture, &headline, BLOCKED_BY_ENCODER);
        }
    }
}

/// The dialog only tells that the download is over, so it must not swallow the question.
#[test]
fn quitting_with_the_finished_encoder_setup_open_asks_at_once() {
    let edit_settings = |fixture: &mut Fixture| {
        fixture
            .desktop
            .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
    };
    let refuse_capture = |fixture: &mut Fixture| {
        save_region(fixture);
        let failure = JobResult::Error {
            failure: Failure::new(FailureStage::Save, "The disk is full"),
            payload: Some(Box::new(UploadPayload::from_bytes(
                vec![1],
                "region.png".to_owned(),
                "image/png".to_owned(),
            ))),
        };

        handle(fixture, DesktopEvent::Job(failure));
    };

    for (lose, title) in [
        (edit_settings as Step, "Save your changes before you quit?"),
        (refuse_capture, "Quit without this capture?"),
    ] {
        let mut fixture = opened(|_| {});

        lose(&mut fixture);
        offer_encoder(&mut fixture);
        let finished = EncoderEvent::Finished {
            cancelled: false,
            result: Ok("ffmpeg".into()),
        };

        handle(&mut fixture, DesktopEvent::Encoder(finished));
        assert!(fixture.desktop.state.encoder.is_some());
        fixture.effects();

        fixture.desktop.quit_requested();
        assert_eq!(asked(&fixture), title);
        assert_eq!(fixture.desktop.state.encoder, None);
        assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));
        fixture.desktop.answer_confirmation(true);
        assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));
    }
}

#[test]
fn quitting_waits_until_a_file_is_complete() {
    for start in FINISHING {
        let mut fixture = opened(|_| {});

        start(&mut fixture);
        perform(&mut fixture);
        handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Quit));
        assert!(perform(&mut fixture).is_empty());
        assert!(fixture.desktop.quits_when_done());

        // Taking it back is always possible.
        fixture.desktop.stay_open();
        assert!(!fixture.desktop.quits_when_done());
        fixture.desktop.quit_requested();

        let entry = saved_capture(&fixture, "capture.png");

        handle(&mut fixture, succeeded(entry));
        assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));

        // Nobody would hear of a failure, so it keeps the application open.
        let mut fixture = opened(|_| {});

        start(&mut fixture);
        fixture.desktop.quit_requested();
        fixture.desktop.window_closed();
        fixture.effects();
        handle(&mut fixture, failed(FailureStage::Save, "The disk is full"));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::OfferWindow]
        ));
        assert!(!fixture.desktop.quits_when_done());
    }
}

#[test]
fn quitting_during_a_recording_asks_and_then_keeps_the_recording() {
    let mut fixture = opened(|config| config.behavior.minimize_to_tray = false);

    record_region(&mut fixture);
    perform(&mut fixture);

    // Without a tray the button of the window asks the same.
    for leave in [
        Desktop::quit_requested,
        Desktop::close_requested as fn(&mut Desktop),
    ] {
        leave(&mut fixture.desktop);
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowWindow]
        ));
        assert_eq!(asked(&fixture), "Stop the recording and quit?");
        fixture.desktop.answer_confirmation(false);
        assert!(fixture.desktop.state.work.is_recording());
    }

    fixture.desktop.quit_requested();
    fixture.effects();
    fixture.desktop.answer_confirmation(true);
    assert_eq!(fixture.desktop.state.work, Work::Encoding);
    assert!(fixture.effects().is_empty());

    let entry = saved_capture(&fixture, "recording.webp");

    handle(&mut fixture, succeeded(entry));
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

/// Only a new failure would keep it open.
#[test]
fn quitting_a_recording_without_a_frame_waits_for_nothing() {
    let mut fixture = opened(|config| config.behavior.minimize_to_tray = false);

    save_region(&mut fixture);
    handle(&mut fixture, failed(FailureStage::Save, "The disk is full"));
    record_region(&mut fixture);
    fixture.desktop.window_closed();
    fixture.desktop.quit_requested();
    fixture.effects();
    fixture.desktop.answer_confirmation(true);
    handle(&mut fixture, failed(FailureStage::CaptureCanceled, ""));
    assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));
}

#[test]
fn quitting_during_an_upload_offers_to_wait_for_the_link() {
    let start = || {
        let mut fixture = opened(|_| {});

        fixture.upload_clipboard();
        let job = fixture.jobs.try_recv().unwrap();

        fixture.desktop.quit_requested();
        assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));
        assert_eq!(asked(&fixture), "Quit before the upload is finished?");
        assert!(!job.cancellation.is_cancelled());

        (fixture, job)
    };

    // No answer at all lets the upload go on.
    let (mut fixture, job) = start();

    fixture.desktop.answer_confirmation(false);
    assert!(!job.cancellation.is_cancelled());
    assert!(!fixture.desktop.quits_when_done());

    // Waiting ends with the link, and then with the application.
    let (mut fixture, job) = start();

    fixture.desktop.quit_when_done();
    assert_eq!(
        fixture.desktop.state.confirmation.as_ref().map(|_| ()),
        None
    );
    assert!(!job.cancellation.is_cancelled());
    let entry = uploaded_capture(&fixture, "latest.png");

    handle(&mut fixture, succeeded(entry));
    assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));

    // Quitting anyway does not wait for the host, whatever the result is.
    for stage in [
        FailureStage::UploadCancelled,
        FailureStage::UploadUnanswered,
    ] {
        let (mut fixture, job) = start();

        fixture.desktop.answer_confirmation(true);
        assert!(job.cancellation.is_abandoned());
        assert!(fixture.effects().is_empty());
        assert!(matches!(
            fixture.desktop.state.work,
            Work::Uploading(upload) if upload.cancelling && upload.abandoned
        ));
        handle(&mut fixture, failed(stage, "The upload was canceled"));
        assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));
    }

    // The end of the upload answers the question by itself.
    let (mut fixture, _job) = start();
    let entry = uploaded_capture(&fixture, "latest.png");

    handle(&mut fixture, succeeded(entry));
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(fixture.effects().is_empty());
}

/// A photo whose metadata nobody can remove, copied or from an older capture.
fn undecided(fixture: &Fixture, is_capture: bool) -> DesktopEvent {
    let failure = Failure::new(FailureStage::Metadata, "The metadata cannot be removed");
    let photo = Some(Box::new(UploadPayload::from_bytes(
        vec![1],
        "photo.heic".to_owned(),
        "image/heic".to_owned(),
    )));

    DesktopEvent::Job(if is_capture {
        JobResult::Success(Box::new(ProcessedUpload {
            upload_failure: Some(failure),
            undecided: photo,
            ..processed(saved_capture(fixture, "photo.heic"))
        }))
    } else {
        JobResult::Error {
            failure,
            payload: photo,
        }
    })
}

#[test]
fn a_question_about_metadata_replaces_the_one_about_the_upload_that_is_over() {
    for is_capture in [false, true] {
        let start = || {
            let mut fixture = opened(|_| {});

            fixture.upload_clipboard();
            fixture.jobs.try_recv().unwrap();
            fixture
        };
        let mut fixture = start();

        fixture.desktop.quit_requested();
        let result = undecided(&fixture, is_capture);

        handle(&mut fixture, result);
        assert_eq!(asked(&fixture), "Upload with metadata?");
        fixture.desktop.answer_confirmation(false);
        assert!(fixture.jobs.try_recv().is_err(), "nobody has agreed");
        assert!(fixture.desktop.state.confirmation.is_none());

        // Every other question is still about something.
        let mut fixture = start();

        saved_capture(&fixture, "capture.png");
        let token = row(&mut fixture, "capture.png");

        fixture.desktop.ask_remove_history_entry(token);
        let title = asked(&fixture);
        let result = undecided(&fixture, is_capture);

        handle(&mut fixture, result);
        assert_eq!(asked(&fixture), title);

        // Whoever has given the upload up decides about the draft, and about nothing else.
        let mut fixture = start();

        fixture
            .desktop
            .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
        fixture.desktop.quit_requested();
        fixture.desktop.answer_confirmation(true);
        let result = undecided(&fixture, is_capture);

        handle(&mut fixture, result);
        perform(&mut fixture);
        assert_asks_about_the_draft(&fixture);
    }
}

/// "Quit" after "Cancel upload" does not ask for the same decision again.
#[test]
fn quitting_a_canceled_upload_no_longer_waits_for_its_links() {
    let mut fixture = opened(|_| {});

    fixture.upload_clipboard();
    let job = fixture.jobs.try_recv().unwrap();

    fixture.desktop.cancel_upload();
    assert!(job.cancellation.is_cancelled() && !job.cancellation.is_abandoned());
    fixture.desktop.quit_requested();
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(job.cancellation.is_abandoned());
}

#[test]
fn a_draft_written_during_an_upload_is_not_lost_when_quitting_after_it() {
    let mut fixture = opened(|_| {});

    fixture.desktop.upload_clipboard();
    fixture
        .desktop
        .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
    fixture.desktop.quit_requested();
    fixture.desktop.answer_confirmation(true);
    fixture.effects();

    handle(
        &mut fixture,
        failed(FailureStage::UploadCancelled, "The upload was canceled"),
    );
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow]
    ));
    assert_asks_about_the_draft(&fixture);
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

#[test]
fn work_that_started_behind_the_question_is_finished_before_the_quit() {
    let mut fixture = opened(|_| {});

    fixture
        .desktop
        .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
    fixture.desktop.quit_requested();
    perform(&mut fixture);

    fixture.desktop.state.work = Work::Saving;
    fixture.desktop.answer_confirmation(true);
    assert!(perform(&mut fixture).is_empty());

    let entry = saved_capture(&fixture, "capture.png");

    // The draft was given up, so nobody asks about it again.
    handle(&mut fixture, succeeded(entry));
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

#[test]
fn an_idle_window_closes_only_while_a_tray_icon_can_bring_it_back() {
    let mut fixture = opened(|_| {});

    fixture.desktop.close_requested();
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::CloseWindow]
    ));

    let mut fixture = opened(|config| config.behavior.minimize_to_tray = false);

    fixture.desktop.close_requested();
    assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));

    let mut fixture = Fixture::new();

    fixture.desktop.window_shown();
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    assert!(fixture.desktop.config().behavior.minimize_to_tray);
    fixture.desktop.close_requested();
    assert!(matches!(fixture.effects().as_slice(), [Effect::Quit]));
}

#[test]
fn closing_without_a_tray_asks_before_unsaved_settings_are_lost() {
    let mut fixture = Fixture::new();

    fixture.desktop.window_shown();
    fixture
        .desktop
        .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());

    // Closing again while the question is open asks it again instead of agreeing to it.
    for _ in 0..2 {
        fixture.desktop.close_requested();
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowWindow]
        ));
        assert_asks_about_the_draft(&fixture);
    }

    fixture.desktop.answer_confirmation(false);
    assert!(perform(&mut fixture).is_empty());
    assert!(fixture.desktop.state.settings.dirty);

    fixture.desktop.close_requested();
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow, Effect::Quit]
    ));
}

#[test]
fn an_open_setup_does_not_hold_the_application_back() {
    let mut fixture = Fixture::with_config(|config| config.behavior.onboarding_complete = false);

    fixture.desktop.window_shown();
    assert!(fixture.desktop.state.wizard.visible);
    fixture.desktop.close_requested();
    fixture.desktop.quit_requested();
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::Quit, Effect::Quit]
    ));
}

#[test]
fn closing_the_window_answers_an_open_question_with_no() {
    let mut fixture = opened(|_| {});

    saved_capture(&fixture, "capture.png");
    let token = row(&mut fixture, "capture.png");

    fixture.desktop.ask_remove_history_entry(token);
    assert!(fixture.desktop.state.confirmation.is_some());
    fixture.desktop.close_requested();
    assert!(fixture.desktop.state.confirmation.is_none());
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::CloseWindow]
    ));

    fixture.desktop.window_shown();
    row(&mut fixture, "capture.png");
}

#[test]
fn global_shortcuts_return_when_the_window_leaves_while_one_is_recorded() {
    let ways_to_leave: [fn(&mut Desktop); 2] = [Desktop::close_requested, Desktop::window_closed];

    for leave in ways_to_leave {
        // Registering a real shortcut would need a display server.
        let mut fixture = opened(|config| {
            config.shortcuts = ShortcutConfig {
                region: String::new(),
                recording: String::new(),
                screen: String::new(),
                clipboard: String::new(),
            };
        });

        fixture
            .desktop
            .start_shortcut_recording(ShortcutSlot::Region);
        assert!(fixture.desktop.hotkeys.is_none());
        leave(&mut fixture.desktop);
        let settings = &fixture.desktop.state.settings;

        assert_eq!(settings.recording, None);
        assert_eq!(settings.hotkeys.headline, "Shortcuts disabled");
        assert!(fixture.desktop.hotkeys.is_some());
    }
}

#[test]
fn an_idle_application_quits_from_the_tray_without_opening_a_window() {
    let mut fixture = Fixture::new();

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Ready));
    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Quit));
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

#[test]
fn a_draft_hidden_in_the_tray_comes_back_before_the_application_quits() {
    let mut fixture = opened(|_| {});

    fixture
        .desktop
        .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
    fixture.desktop.close_requested();
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::HideWindow]
    ));

    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Quit));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow]
    ));
    assert_asks_about_the_draft(&fixture);
    fixture.desktop.answer_confirmation(true);
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

#[test]
fn a_closed_window_forgets_the_view_but_keeps_the_latest_result() {
    let mut fixture = opened(|_| {});
    let entry = uploaded_capture(&fixture, "latest.png");

    handle(&mut fixture, succeeded(entry));
    handle(&mut fixture, DesktopEvent::Update(UpdateCheck::Current));
    let receipt = fixture.desktop.state.latest.receipt.clone();
    let outcome = fixture.desktop.state.latest.outcome.clone();

    handle(
        &mut fixture,
        failed(FailureStage::Upload, "server unavailable"),
    );
    assert!(fixture.desktop.state.latest.ended.is_some());
    fixture.desktop.state.settings.section = SettingsSection::Upload;
    fixture.desktop.show_page(Page::History);
    fixture
        .desktop
        .search_history("latest".to_owned(), HistoryFilter::Uploaded);
    fixture.desktop.sort_history(HistorySortColumn::Filename);
    remove_from_history(&mut fixture, "latest.png");
    fixture.desktop.close_requested();
    perform(&mut fixture);

    let state = &fixture.desktop.state;

    assert_eq!(state.window, WindowPresence::Closed);
    assert_eq!(state.page, Page::Capture);
    assert_eq!(state.settings.section, SettingsSection::default());
    assert_eq!(state.notice, None);
    assert!(state.latest.preview.is_empty());
    assert_eq!(state.history.rows, []);
    assert!(state.history.is_unfiltered());
    assert_eq!(state.history.sort, HistorySort::default());
    assert_eq!(state.history.load, HistoryLoad::Idle);

    // The status describes the result again, because nothing else is left of the failure.
    assert_eq!(*state.status, outcome);
    assert_eq!(state.latest.outcome, outcome);
    assert_eq!(state.latest.ended, None);
    assert_eq!(
        state.latest.receipt,
        Receipt {
            entry_id: 0,
            history_saved: false,
            ..receipt
        }
    );
    assert_eq!(state.update, UpdateState::Current);
    assert!(state.tray_available);

    fixture.desktop.window_shown();
    assert!(fixture.desktop.state.history.is_checking());
    assert!(!fixture.desktop.state.latest.preview.is_empty());
}

#[test]
fn a_closed_window_without_any_result_starts_over() {
    let mut fixture = opened(|_| {});
    let welcome = fixture.desktop.state.status.clone();

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    fixture.desktop.region_cancelled(&request);
    perform(&mut fixture);
    assert_ne!(*fixture.desktop.state.status, *welcome);
    fixture.desktop.close_requested();
    perform(&mut fixture);
    assert_eq!(*fixture.desktop.state.status, *welcome);
}

#[test]
fn a_window_that_vanishes_takes_its_drafts_and_questions_along() {
    let mut fixture = opened(|_| {});
    let saved = fixture.desktop.config().uploader_url.clone();

    fixture
        .desktop
        .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
    fixture.desktop.quit_requested();
    fixture.desktop.window_closed();
    let state = &fixture.desktop.state;

    assert!(!state.settings.dirty);
    assert_eq!(state.settings.draft.uploader_url, saved);
    assert!(state.confirmation.is_none());

    fixture.desktop.window_shown();
    fixture.desktop.restart_setup();
    fixture.desktop.window_closed();
    assert!(!fixture.desktop.state.wizard.visible);
    assert!(fixture.desktop.can_start_job());
}

#[test]
fn work_outlives_a_window_that_vanishes() {
    let mut fixture = opened(|_| {});
    let entry = uploaded_capture(&fixture, "latest.png");

    fixture.upload_clipboard();
    let status = fixture.desktop.state.status.clone();

    fixture.desktop.window_closed();
    assert!(fixture.desktop.state.work.is_uploading());
    assert_eq!(fixture.desktop.state.status, status);
    assert!(!fixture.desktop.cancellation.is_cancelled());

    // A success needs no window, and nobody loads a history that nobody can see.
    handle(&mut fixture, succeeded(entry));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowSlip]
    ));
    assert_eq!(fixture.desktop.state.latest.receipt.link, PUBLIC_LINK);
    assert!(!fixture.desktop.state.history.is_checking());
}

#[test]
fn saving_before_quitting_only_quits_when_everything_was_saved() {
    let mut fixture = opened(|_| {});

    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = true);
    fixture.desktop.quit_requested();
    fixture.effects();
    fixture.desktop.save_and_quit();
    assert!(matches!(fixture.effects()[..], [Effect::Quit]));
    assert!(fixture.saved_config().behavior.completion_sound);

    let mut fixture = opened(|_| {});

    fixture.desktop.edit_settings(|draft| {
        draft.behavior.save_captures = false;
        draft.behavior.auto_upload_captures = false;
    });
    fixture.desktop.quit_requested();
    fixture.effects();
    fixture.desktop.save_and_quit();
    assert!(fixture.effects().is_empty());
    assert!(fixture.desktop.state.confirmation.is_none());
    assert!(fixture.desktop.state.settings.dirty);
    assert_ne!(fixture.desktop.state.settings.refusal(), "");

    // Nothing was asked, so there is nothing to answer.
    fixture.desktop.save_and_quit();
    assert!(fixture.effects().is_empty());
}

#[test]
fn the_first_close_says_once_that_the_application_goes_on() {
    for has_draft in [false, true] {
        let mut fixture = opened(|_| {});

        forget_tray(fixture.directory.path());

        if has_draft {
            fixture
                .desktop
                .edit_settings(|draft| draft.behavior.completion_sound = true);
        }

        fixture.desktop.close_requested();
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::CloseWindow | Effect::HideWindow]
        ));
        assert!(matches!(fixture.effects().as_slice(), [Effect::ShowSlip]));
        assert_eq!(
            fixture.desktop.state.slip.as_deref(),
            Some(&Slip::StillRunning)
        );

        // The way to the window, and closing it again: nobody has to hear it twice.
        fixture.desktop.open_from_slip();
        assert!(fixture.desktop.state.slip.is_none());
        perform(&mut fixture);
        fixture.desktop.close_requested();
        perform(&mut fixture);
        assert!(fixture.effects().is_empty());
    }
}

#[test]
fn whoever_wants_no_notifications_hears_nothing_at_the_first_close() {
    let mut fixture = opened(|config| config.behavior.show_notifications = false);

    forget_tray(fixture.directory.path());
    fixture.desktop.close_requested();
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::CloseWindow]
    ));
    assert!(fixture.desktop.state.slip.is_none());
}

#[test]
fn quitting_from_the_first_close_still_asks_about_the_draft() {
    let mut fixture = opened(|_| {});

    forget_tray(fixture.directory.path());
    fixture.desktop.close_requested();
    perform(&mut fixture);
    fixture.effects();
    fixture.desktop.quit_from_slip();
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::CloseSlip, Effect::Quit]
    ));

    let mut fixture = opened(|_| {});

    forget_tray(fixture.directory.path());
    fixture
        .desktop
        .edit_settings(|draft| draft.behavior.completion_sound = true);
    fixture.desktop.close_requested();
    perform(&mut fixture);
    fixture.effects();
    fixture.desktop.quit_from_slip();
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::CloseSlip, Effect::ShowWindow]
    ));
    assert!(fixture.desktop.state.confirmation.is_some());
}

/// At the end of a session, Windows ends every program a few seconds after it has told it so.
#[test]
fn a_recording_is_saved_before_the_system_ends_the_session() {
    let mut fixture = opened(|_| {});

    record_region(&mut fixture);
    let jobs = mem::replace(&mut fixture.jobs, mpsc::channel().1);
    let file = fixture.directory.path().join("recording.webp");
    let (at_work, worker_end) = mpsc::channel();
    let worker = thread::spawn({
        let file = file.clone();

        move || {
            let _at_work = at_work;

            while let Ok(job) = jobs.recv() {
                let JobSource::Recording { stop, .. } = job.source else {
                    panic!("only a recording was asked for");
                };

                stop.recv().unwrap();
                assert!(
                    job.cancellation.is_abandoned(),
                    "no time is left for a host"
                );
                // Writing it down takes a moment.
                thread::sleep(Duration::from_millis(50));
                std::fs::write(&file, "frames").unwrap();
            }
        }
    });

    fixture.desktop.worker_end = worker_end;
    fixture.desktop.finish_before_the_end();
    assert!(file.exists());
    worker.join().unwrap();
}
