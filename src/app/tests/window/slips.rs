//! What the desktop tells while the main window is away.

use sharer::{
    config::AppConfig,
    history::HistoryEntry,
    upload::{UploadPayload, UploaderKind},
};

use super::{
    super::support::{Fixture, processed},
    Step, capture_complete, failed, handle, opened, perform, record_region, requested_region, row,
    saved_capture, succeeded, uploaded_capture,
};
use crate::{
    app::{
        artifact::CaptureTarget,
        desktop::{DesktopEvent, Effect, TrayIcon},
        job::{FailureStage, JobResult, JobSource, ProcessedUpload},
        slip::Slip,
        state::{
            DeadShortcut, Failure, JobFile, NoticeArea, Page, RefusedFolder, ShortcutSlot,
            Unfinished, WindowPresence,
        },
    },
    cli::Task,
    single_instance::Request,
    tray::TrayAction,
};

/// The application waits in the tray, without a window.
fn waiting(change: impl FnOnce(&mut AppConfig)) -> Fixture {
    let mut fixture = Fixture::with_config(change);

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Ready));
    fixture
}

fn press(fixture: &mut Fixture, action: TrayAction) {
    handle(fixture, DesktopEvent::TrayMenu(action));
}

/// The worker is about to send a file, which is a new capture if it has a record.
fn sending(name: &str, saved: Option<HistoryEntry>) -> DesktopEvent {
    DesktopEvent::Job(JobResult::FileReady {
        file: JobFile {
            name: name.to_owned(),
            ..JobFile::default()
        },
        saved: saved.map(Box::new),
    })
}

/// What a slip says, and what the platform has to do for it.
fn told(fixture: &mut Fixture) -> (Option<Slip>, String) {
    let effects = perform(fixture);
    let effects = effects
        .iter()
        .map(|effect| match effect {
            Effect::ShowSlip => "show",
            Effect::CloseSlip => "close",
            Effect::ShowWindow => "window",
            Effect::OfferWindow => "offer",
            _ => "other",
        })
        .collect::<Vec<_>>();

    (
        fixture.desktop.state.slip.as_deref().copied(),
        effects.join(" "),
    )
}

fn assert_told(fixture: &mut Fixture, slip: Option<Slip>, effects: &str) {
    assert_eq!(told(fixture), (slip, effects.to_owned()));
}

/// Capture the screen from the tray up to the moment that the picture is safe.
fn begin_capture(fixture: &mut Fixture) {
    press(fixture, TrayAction::Region);
    let request = requested_region(fixture);

    super::choose_region(fixture, &request);
    handle(fixture, capture_complete(false));
    assert_told(fixture, None, "");
}

#[test]
fn a_capture_without_a_window_is_told_on_the_desktop() {
    let mut fixture = waiting(|_| {});

    begin_capture(&mut fixture);
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert_told(&mut fixture, Some(Slip::Result), "show");
    assert!(fixture.desktop.state.latest.preview.is_loading());

    // Nothing keeps the picture once nobody can see it.
    fixture.desktop.dismiss_slip();
    assert_told(&mut fixture, None, "close");
    assert!(!fixture.desktop.preview_is_pending());
    fixture.desktop.dismiss_slip();
    assert_told(&mut fixture, None, "");
}

/// Nothing else would say that the screen is being filmed, or how that ends.
#[test]
fn a_recording_without_a_window_is_told_on_the_desktop() {
    let mut fixture = waiting(|_| {});

    record_region(&mut fixture);
    assert_told(&mut fixture, Some(Slip::Recording), "show");

    // The picture has no file yet from which it could come back.
    fixture.desktop.dismiss_slip();
    assert_told(&mut fixture, None, "close");
    let is_pictured = |fixture: &Fixture| {
        let landing = fixture.desktop.state.landing.as_ref();

        landing.is_some_and(|landing| landing.picture().is_some())
    };

    assert!(is_pictured(&fixture));
    fixture.desktop.window_shown();
    fixture.desktop.window_closed();
    assert!(is_pictured(&fixture), "the window can be opened again");

    press(&mut fixture, TrayAction::Recording);
    assert!(!is_pictured(&fixture), "nobody looks at it");
}

/// Its display can be unplugged, or somebody closes it.
#[test]
fn a_recording_never_loses_the_only_way_to_end_it() {
    let mut fixture = Fixture::with_config(|config| config.shortcuts.recording.clear());

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    fixture.effects();
    record_region(&mut fixture);
    assert_told(&mut fixture, Some(Slip::Recording), "show");
    fixture.desktop.dismiss_slip();
    assert_told(&mut fixture, Some(Slip::Recording), "close show");

    // The display that is left is recorded as a whole.
    fixture.desktop.dismiss_slip();
    fixture.effects();
    fixture.desktop.slip_failed();
    assert_told(&mut fixture, None, "close offer");
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
}

/// A panel can crash or be restarted while it has the only icon that ends the recording.
#[test]
fn a_recording_that_loses_the_tray_gets_another_way_to_end_it() {
    let lose_tray = |fixture: &mut Fixture| {
        handle(fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    };
    let mut fixture = waiting(|config| config.shortcuts.recording.clear());

    record_region(&mut fixture);
    fixture.effects();
    fixture.desktop.dismiss_slip();
    assert_told(&mut fixture, None, "close");
    lose_tray(&mut fixture);
    assert_told(&mut fixture, Some(Slip::Recording), "show");

    // One that is still there stays, and so does a refusal, which goes over into it.
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Ready));
    lose_tray(&mut fixture);
    assert_told(&mut fixture, Some(Slip::Recording), "");
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Ready));
    press(&mut fixture, TrayAction::Screenshot);
    let (refusal, _) = told(&mut fixture);

    assert!(matches!(refusal, Some(Slip::Refused(_))));
    lose_tray(&mut fixture);
    assert_told(&mut fixture, refusal, "");

    // Without slips it is the window.
    let mut fixture = waiting(|config| {
        config.shortcuts.recording.clear();
        config.behavior.show_notifications = false;
    });

    record_region(&mut fixture);
    assert_told(&mut fixture, None, "");
    lose_tray(&mut fixture);
    assert_told(&mut fixture, None, "offer");
}

#[test]
fn a_recording_that_can_be_ended_without_the_tray_does_not_miss_it() {
    // The shortcut works, or the window has a button.
    for is_open in [false, true] {
        let mut fixture = waiting(|config| {
            if is_open {
                config.shortcuts.recording.clear();
            }
        });

        record_region(&mut fixture);
        fixture.effects();

        if is_open {
            fixture.desktop.window_shown();
            fixture.desktop.window_minimized(true);
        } else {
            fixture.desktop.dismiss_slip();
        }

        fixture.effects();
        handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
        assert_told(&mut fixture, None, "");
    }
}

#[test]
fn a_recording_that_ends_early_takes_its_slip_along() {
    let mut fixture = waiting(|_| {});

    record_region(&mut fixture);
    assert_told(&mut fixture, Some(Slip::Recording), "show");
    press(&mut fixture, TrayAction::Recording);
    assert_told(&mut fixture, None, "close");
}

#[test]
fn a_recording_tells_nothing_twice_and_nothing_unwanted() {
    let mut fixture = waiting(|config| config.behavior.show_notifications = false);

    record_region(&mut fixture);
    assert_told(&mut fixture, None, "");

    // The window has the clock and the button.
    let mut fixture = opened(|_| {});

    record_region(&mut fixture);
    perform(&mut fixture);
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
    fixture.desktop.tell_of_recording();
    assert_told(&mut fixture, None, "");

    // Behind another program nobody sees them.
    fixture.desktop.window_put_back();
    fixture.desktop.tell_of_recording();
    assert_told(&mut fixture, Some(Slip::Recording), "show");
    fixture.desktop.open_from_slip();
    assert_eq!(fixture.desktop.state.page, Page::Capture);
    assert_told(&mut fixture, None, "close window");
}

#[test]
fn an_upload_of_a_capture_is_told_from_its_start_to_its_end() {
    let mut fixture = waiting(|_| {});

    begin_capture(&mut fixture);
    let saved = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, sending("capture.png", Some(saved)));
    assert_told(&mut fixture, Some(Slip::Sending), "show");

    let uploaded = uploaded_capture(&fixture, "uploaded.png");

    handle(&mut fixture, succeeded(uploaded));
    let (slip, effects) = told(&mut fixture);

    // The same window goes on with the result.
    assert_eq!(slip, Some(Slip::Result));
    assert!(effects.ends_with("show"), "{effects}");
}

#[test]
fn an_upload_that_was_started_on_a_slip_stays_on_it() {
    let mut fixture = waiting(|_| {});

    begin_capture(&mut fixture);
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert_told(&mut fixture, Some(Slip::Result), "show");
    fixture.desktop.upload(CaptureTarget::Latest);
    assert!(fixture.jobs.try_iter().count() > 0);
    handle(&mut fixture, sending("capture.png", None));
    assert_told(&mut fixture, Some(Slip::Result), "");

    // The upload of something else is no news about the capture.
    handle(
        &mut fixture,
        failed(FailureStage::UploadCancelled, "Upload canceled"),
    );
    assert_told(&mut fixture, Some(Slip::Result), "");
    press(&mut fixture, TrayAction::Clipboard);
    handle(&mut fixture, sending("clipboard.txt", None));
    assert_told(&mut fixture, Some(Slip::Sending), "show");
    handle(
        &mut fixture,
        failed(FailureStage::UploadCancelled, "Upload canceled"),
    );
    assert_told(&mut fixture, None, "close");
}

#[test]
fn a_window_that_is_open_tells_everything_itself() {
    let mut fixture = opened(|_| {});
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, sending("capture.png", Some(entry.clone())));
    handle(&mut fixture, succeeded(entry.clone()));
    assert_told(&mut fixture, None, "");

    // Nobody looks at a minimized window either.
    fixture.desktop.window_minimized(true);
    handle(&mut fixture, succeeded(entry));
    assert_told(&mut fixture, Some(Slip::Result), "show");
    fixture.desktop.window_minimized(false);
    assert_told(&mut fixture, None, "close");
}

#[test]
fn a_failure_is_told_on_the_desktop_too() {
    let mut fixture = waiting(|_| {});

    begin_capture(&mut fixture);
    handle(&mut fixture, failed(FailureStage::Save, "The disk is full"));
    assert_told(&mut fixture, Some(Slip::Failure), "show");
    fixture.desktop.open_from_slip();
    assert_told(&mut fixture, None, "close window");
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);

    // Neither is a file in another folder a reason to come between the user and his work.
    fixture.desktop.close_requested();
    perform(&mut fixture);
    begin_capture(&mut fixture);
    let entry = saved_capture(&fixture, "capture.png");

    fixture.finish_job(ProcessedUpload {
        refused_folder: Some(RefusedFolder {
            path: "/media/full".to_owned(),
            reason: "No space left on device".to_owned(),
        }),
        ..processed(entry)
    });
    assert_told(&mut fixture, Some(Slip::Failure), "show");
    fixture.desktop.dismiss_slip();
    fixture.effects();

    // The answer to an action from the tray has nowhere else to go.
    fixture
        .desktop
        .notify(NoticeArea::Application, "Could not open the folder", true);
    assert_told(&mut fixture, None, "window");
}

/// Every failure leaves behind what is needed for another attempt.
#[test]
fn whatever_has_failed_can_be_tried_again_from_the_slip() {
    let mut fixture = waiting(|config| config.uploader_kind = UploaderKind::Litterbox);
    let entry = saved_capture(&fixture, "capture.png");
    let failure = Failure::new(FailureStage::Upload, "No connection");

    // The upload of a capture that is safe goes on where the result is told.
    fixture.finish_job(ProcessedUpload {
        upload_failure: Some(failure.clone()),
        ..processed(entry)
    });
    assert_told(&mut fixture, Some(Slip::Failure), "show");
    fixture.desktop.retry_from_slip();
    assert_told(&mut fixture, Some(Slip::Result), "close show");
    assert!(matches!(
        fixture.jobs.try_recv().unwrap().source,
        JobSource::History(_)
    ));
    handle(
        &mut fixture,
        failed(FailureStage::UploadTimedOut, "No answer"),
    );
    assert_told(&mut fixture, Some(Slip::Failure), "show");

    // A chosen file is found again.
    let file = fixture.directory.path().join("file.bin");

    fixture.desktop.upload_file(file.clone());
    fixture.jobs.try_recv().unwrap();
    handle(&mut fixture, failed(FailureStage::Upload, "No connection"));
    told(&mut fixture);
    fixture.desktop.retry_from_slip();
    assert_told(&mut fixture, Some(Slip::Sending), "close show");
    assert!(matches!(
        fixture.jobs.try_recv().unwrap().source,
        JobSource::File(path) if path == file
    ));
    handle(
        &mut fixture,
        failed(FailureStage::UploadCancelled, "Upload canceled"),
    );
    assert_told(&mut fixture, None, "close");

    // A capture that no folder has taken is only in memory.
    begin_capture(&mut fixture);
    fixture.jobs.try_iter().count();
    handle(
        &mut fixture,
        DesktopEvent::Job(JobResult::Error {
            failure: Failure::new(FailureStage::Save, "The disk is full"),
            payload: Some(Box::new(UploadPayload::from_bytes(
                vec![1],
                "region.png".to_owned(),
                "image/png".to_owned(),
            ))),
        }),
    );
    assert_told(&mut fixture, Some(Slip::Failure), "show");
    assert_eq!(
        fixture.desktop.state.latest.unfinished(),
        Some(Unfinished::Capture)
    );
    fixture.desktop.retry_from_slip();
    assert_told(&mut fixture, None, "close");
    assert!(matches!(
        fixture.jobs.try_recv().unwrap().source,
        JobSource::Prepared { .. }
    ));
    assert_eq!(fixture.desktop.state.held, []);

    // The same key would be refused once more.
    fixture.finish_job(ProcessedUpload {
        upload_failure: Some(Failure::new(FailureStage::UploadKey, "Wrong key")),
        ..processed(saved_capture(&fixture, "other.png"))
    });
    assert_eq!(fixture.desktop.state.latest.unfinished(), None);
}

#[test]
fn a_question_is_asked_in_the_window() {
    let failure = Failure::new(FailureStage::Metadata, "The metadata cannot be removed");
    let photo = || {
        Some(Box::new(UploadPayload::from_bytes(
            vec![1],
            "photo.heic".to_owned(),
            "image/heic".to_owned(),
        )))
    };

    for is_capture in [false, true] {
        let mut fixture = waiting(|_| {});

        press(&mut fixture, TrayAction::Clipboard);
        let result = if is_capture {
            JobResult::Success(Box::new(ProcessedUpload {
                upload_failure: Some(failure.clone()),
                undecided: photo(),
                ..processed(saved_capture(&fixture, "capture.png"))
            }))
        } else {
            JobResult::Error {
                failure: failure.clone(),
                payload: photo(),
            }
        };

        handle(&mut fixture, DesktopEvent::Job(result));
        assert_told(&mut fixture, None, "window");
        assert!(fixture.desktop.state.confirmation.is_some());
    }
}

/// That question is about something else, and the upload may have begun long ago.
#[test]
fn a_failure_behind_another_question_only_offers_the_window() {
    let mut fixture = opened(|_| {});

    saved_capture(&fixture, "capture.png");
    let token = row(&mut fixture, "capture.png");

    fixture.upload_clipboard();
    fixture.effects();
    fixture.desktop.ask_remove_history_entry(token);
    fixture.desktop.window_left_behind();
    handle(&mut fixture, failed(FailureStage::Upload, "No connection"));
    assert_told(&mut fixture, None, "offer");
    assert!(fixture.desktop.state.confirmation.is_some());
}

#[test]
fn a_shortcut_that_comes_too_early_says_what_to_wait_for() {
    let mut fixture = waiting(|_| {});

    press(&mut fixture, TrayAction::Clipboard);
    assert_told(&mut fixture, None, "");
    press(&mut fixture, TrayAction::Screenshot);
    let reason = fixture.desktop.state.work.refusal().unwrap();

    assert_told(&mut fixture, Some(Slip::Refused(reason)), "show");
    assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);

    // With the end of the upload there is nothing to wait for.
    handle(
        &mut fixture,
        failed(FailureStage::UploadCancelled, "Upload canceled"),
    );
    assert_told(&mut fixture, None, "close");
}

/// The answer would leave together with the job, before anybody could read it.
#[test]
fn a_shortcut_shortly_before_the_result_is_answered_together_with_it() {
    let shortcut: Step = |fixture| press(fixture, TrayAction::Screenshot);
    let another_start: Step = |fixture| {
        let start = Request::Start(Task::Region);

        handle(fixture, DesktopEvent::Asked(start));
    };
    let is_told = |fixture: &Fixture| fixture.desktop.state.refused_next;
    let begin_next = |fixture: &mut Fixture| {
        fixture.desktop.dismiss_slip();
        told(fixture);
        begin_capture(fixture);
        assert!(!is_told(fixture));
    };

    for ask in [shortcut, another_start] {
        let mut fixture = waiting(|_| {});

        begin_next(&mut fixture);
        ask(&mut fixture);
        let entry = saved_capture(&fixture, "capture.png");

        // Nothing was drawn meanwhile.
        handle(&mut fixture, succeeded(entry.clone()));
        assert_eq!(told(&mut fixture).0, Some(Slip::Result));
        assert!(is_told(&fixture));
        assert_eq!(fixture.jobs.try_iter().count(), 1);

        // The next one has its own result, and also its own way there.
        begin_next(&mut fixture);
        ask(&mut fixture);
        let (refusal, _) = told(&mut fixture);

        handle(&mut fixture, sending("capture.png", Some(entry.clone())));
        assert_told(&mut fixture, refusal, "");
        handle(&mut fixture, succeeded(entry.clone()));
        assert_eq!(told(&mut fixture).0, Some(Slip::Result));
        assert!(is_told(&fixture));

        begin_next(&mut fixture);
        handle(&mut fixture, succeeded(entry));
        assert!(!is_told(&fixture));

        // A failure is more important.
        begin_next(&mut fixture);
        ask(&mut fixture);
        handle(&mut fixture, failed(FailureStage::Save, "The disk is full"));
        assert_eq!(told(&mut fixture).0, Some(Slip::Failure));
        assert!(!is_told(&fixture));
    }
}

#[test]
fn an_open_window_names_the_reason_for_a_refusal() {
    let mut fixture = opened(|_| {});

    fixture.desktop.upload_clipboard();
    press(&mut fixture, TrayAction::Region);
    let reason = fixture.desktop.state.work.refusal().unwrap();
    let notice = fixture.desktop.state.notice.as_deref().unwrap();

    assert_eq!(notice.text, reason);
    assert_told(&mut fixture, None, "window");
}

#[test]
fn a_recording_refuses_everything_else_until_it_stops() {
    let mut fixture = opened(|_| {});

    record_region(&mut fixture);
    fixture.desktop.window_closed();
    fixture.effects();
    press(&mut fixture, TrayAction::Clipboard);
    assert_told(
        &mut fixture,
        Some(Slip::Refused("Stop the recording first")),
        "show",
    );

    handle(&mut fixture, capture_complete(false));
    assert_told(&mut fixture, None, "close");
}

#[test]
fn what_waits_for_an_answer_is_shown_in_the_window() {
    let mut fixture = waiting(|_| {});

    // The setup is not finished with a slip.
    fixture.desktop.restart_setup();
    press(&mut fixture, TrayAction::Screenshot);
    assert_eq!(fixture.desktop.state.slip, None);
    assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);
    assert_told(&mut fixture, None, "window");
}

#[test]
fn without_notifications_whatever_must_be_seen_opens_the_window() {
    let mut fixture = waiting(|config| config.behavior.show_notifications = false);

    begin_capture(&mut fixture);
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, sending("capture.png", Some(entry.clone())));
    press(&mut fixture, TrayAction::Region);
    assert_told(&mut fixture, None, "window");

    fixture.desktop.close_requested();
    perform(&mut fixture);
    handle(&mut fixture, succeeded(entry));
    assert_told(&mut fixture, None, "");
    begin_capture(&mut fixture);
    handle(&mut fixture, failed(FailureStage::Save, "The disk is full"));
    // The user goes on with something else, and has not asked for it.
    assert_told(&mut fixture, None, "offer");
}

#[test]
fn a_hidden_start_tells_about_shortcuts_that_do_nothing() {
    for (shows, effects) in [(true, "show"), (false, "offer")] {
        let mut fixture = waiting(|config| config.behavior.show_notifications = shows);

        fixture.desktop.started_hidden();
        assert_told(&mut fixture, None, "");

        fixture
            .desktop
            .state
            .settings
            .dead_shortcuts
            .insert(ShortcutSlot::Region, DeadShortcut::Taken);
        fixture.desktop.started_hidden();
        assert_told(&mut fixture, shows.then_some(Slip::DeadShortcuts), effects);

        if shows {
            // The keys can be changed there.
            fixture.desktop.open_from_slip();
            assert_eq!(fixture.desktop.state.page, Page::Settings);
            assert_told(&mut fixture, None, "close window");
        }
    }
}

#[test]
fn only_what_must_be_seen_opens_the_window_where_no_slip_can_be_shown() {
    let mut fixture = waiting(|_| {});
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert_told(&mut fixture, Some(Slip::Result), "show");
    fixture.desktop.slip_failed();
    assert_told(&mut fixture, None, "close");

    press(&mut fixture, TrayAction::Clipboard);
    press(&mut fixture, TrayAction::Clipboard);
    let (slip, _) = told(&mut fixture);

    assert!(matches!(slip, Some(Slip::Refused(_))), "{slip:?}");
    fixture.desktop.slip_failed();
    assert_told(&mut fixture, None, "close window");
    fixture.desktop.close_requested();
    perform(&mut fixture);
    handle(&mut fixture, failed(FailureStage::Upload, "No connection"));
    assert_told(&mut fixture, Some(Slip::Failure), "show");
    fixture.desktop.slip_failed();
    assert_told(&mut fixture, None, "close offer");
}

#[test]
fn whoever_quits_hears_nothing_more() {
    let mut fixture = waiting(|_| {});

    begin_capture(&mut fixture);
    fixture.desktop.quit_requested();
    fixture.effects();
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert_eq!(fixture.desktop.state.slip, None);
}
