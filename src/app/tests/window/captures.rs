//! When a capture hides the window, what brings it back, and how it opens from the tray.

use std::sync::mpsc;

use sharer::{
    capture::Canceled,
    history::HistoryEntry,
    presentation::TRAY,
    upload::{UploadPayload, UploaderKind},
};

use super::{
    super::support::{Fixture, UNSAVED, entry_count, processed},
    UNSAVED_ENDPOINT, capture_complete, choose_region, failed, handle, opened, perform,
    record_region, requested_region, saved_capture, succeeded, uploaded_capture,
};
use crate::{
    app::{
        capture::ScreenCapture,
        desktop::{DesktopEvent, Effect, Restart, TrayIcon},
        job::{FailureStage, JobResult, JobSource, ProcessedUpload},
        region::NO_RECORDING,
        result::SAVED,
        slip::Slip,
        state::{
            Failure, Page, SelectionPurpose, SettingsSection, Status, Tone, WindowPresence, Work,
        },
    },
    cli::Task,
    single_instance::Request,
    tray::TrayAction,
};

/// The application waits in the tray.
fn in_the_tray() -> Fixture {
    let mut fixture = Fixture::new();

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Ready));
    fixture
}

/// Start a capture of the whole screen. The window has left the screen for it.
fn requested_screen(fixture: &mut Fixture) -> ScreenCapture {
    fixture.desktop.capture_screen();
    let mut effects = perform(fixture);

    assert_eq!(effects.len(), 1, "{effects:?}");

    match effects.pop() {
        Some(Effect::CaptureScreen(capture)) => *capture,
        effect => panic!("expected a screen capture, got {effect:?}"),
    }
}

fn picture() -> UploadPayload {
    UploadPayload::from_bytes(
        vec![1, 2, 3],
        "capture.png".to_owned(),
        "image/png".to_owned(),
    )
}

/// Nobody receives the next job.
fn stop_worker(fixture: &mut Fixture) {
    fixture.jobs = mpsc::channel().1;
}

/// The error that anyone who looks at the application must be able to read.
fn assert_failure_is_visible(fixture: &Fixture, headline: &str, detail: &str) {
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
    assert_failed(fixture, headline, detail);
}

/// The error comes on a slip, and the window stays where it is.
fn assert_failure_is_told(fixture: &mut Fixture, headline: &str, detail: &str) {
    let window = fixture.desktop.state.window;

    assert!(matches!(perform(fixture).as_slice(), [Effect::ShowSlip]));
    assert_eq!(fixture.desktop.state.window, window);
    assert_eq!(fixture.desktop.state.slip.as_deref(), Some(&Slip::Failure));
    assert_failed(fixture, headline, detail);
}

fn assert_failed(fixture: &Fixture, headline: &str, detail: &str) {
    let state = &fixture.desktop.state;

    assert_eq!(*state.status, Status::new(Tone::Failure, headline, detail));
    assert_eq!(state.work, Work::Idle);
}

#[test]
fn the_window_comes_back_with_the_choice() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    assert_eq!(
        fixture.desktop.state.work,
        Work::Selecting(SelectionPurpose::Screenshot)
    );
    let request = requested_region(&mut fixture);

    assert!(request.restore_window);
    assert_eq!(fixture.desktop.state.window, WindowPresence::Hidden);

    // Whatever the tray offers must not get into the picture.
    for action in [TrayAction::Clipboard, TrayAction::ChooseFile] {
        handle(&mut fixture, DesktopEvent::TrayMenu(action));
    }

    assert!(perform(&mut fixture).is_empty());
    choose_region(&mut fixture, &request);
    // The window has something to show before it is there, and nobody has written the file yet.
    assert!(fixture.desktop.state.landing.is_some());
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::RestoreWindow]
    ));
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
    assert_eq!(fixture.desktop.state.work, Work::Saving);
    let job = fixture.jobs.try_recv().unwrap();

    assert!(matches!(job.source, JobSource::RegionCapture { .. }));
    assert!(fixture.jobs.try_recv().is_err());

    // Another capture has to wait for the file. The window only shows what is being done.
    for action in [TrayAction::Region, TrayAction::Screenshot] {
        handle(&mut fixture, DesktopEvent::TrayMenu(action));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowWindow]
        ));
        assert_eq!(fixture.desktop.state.work, Work::Saving);
    }

    // The worker does not bring the window to the front a second time.
    handle(&mut fixture, capture_complete(false));
    assert!(perform(&mut fixture).is_empty());
    assert_eq!(fixture.desktop.state.work, Work::Saving);

    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert!(perform(&mut fixture).is_empty());
    assert_eq!(fixture.desktop.state.status.headline, SAVED);
}

#[test]
fn the_shortcut_of_a_selection_also_ends_it() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    assert!(!fixture.desktop.is_selection_withdrawn());
    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Region));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::LeaveSelection]
    ));
    assert!(fixture.desktop.is_selection_withdrawn());

    fixture.desktop.region_cancelled(&request);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::RestoreWindow]
    ));
    assert_eq!(fixture.desktop.state.work, Work::Idle);

    // The next selection begins without that memory.
    fixture.desktop.capture_region();
    assert!(!fixture.desktop.is_selection_withdrawn());
}

#[test]
fn another_capture_takes_the_place_of_a_selection() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Screenshot));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::LeaveSelection]
    ));

    // The window does not come back in between, or it would be in the picture.
    fixture.desktop.region_cancelled(&request);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::CaptureScreen(capture)] if capture.restore_window
    ));
    assert_eq!(fixture.desktop.state.work, Work::CapturingScreen);
}

/// The shell only hides such a window, so that the draft lives on.
#[test]
fn a_window_that_was_closed_with_a_draft_does_not_come_back() {
    let captures: [fn(&mut Fixture, bool); 2] = [
        |fixture, succeeds| {
            let capture = requested_screen(fixture);

            assert!(!capture.restore_window);
            let result = if succeeds {
                Ok((picture(), None))
            } else {
                Err(anyhow::anyhow!("no display was found"))
            };

            fixture.desktop.screen_captured(capture, result);
        },
        |fixture, succeeds| {
            fixture.desktop.capture_region();
            let request = requested_region(fixture);

            assert!(!request.restore_window);

            if succeeds {
                choose_region(fixture, &request);
            } else {
                fixture
                    .desktop
                    .region_failed(&request, &anyhow::anyhow!("no display was found"));
            }
        },
    ];

    for capture in captures {
        let mut fixture = opened(|_| {});

        fixture
            .desktop
            .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
        fixture.desktop.close_requested();
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::HideWindow]
        ));

        capture(&mut fixture, true);
        assert!(perform(&mut fixture).is_empty());
        let entry = saved_capture(&fixture, "capture.png");

        handle(&mut fixture, succeeded(entry));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowSlip]
        ));
        assert_eq!(fixture.desktop.state.window, WindowPresence::Hidden);

        capture(&mut fixture, false);
        assert_failure_is_told(&mut fixture, "Capture failed", "no display was found");
        assert!(fixture.desktop.state.settings.dirty);
    }
}

#[test]
fn the_window_comes_back_after_two_selections() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    let mut request = requested_region(&mut fixture);

    // As if a recording had been selected, which Wayland refuses in a test.
    request.purpose = SelectionPurpose::Recording;
    fixture.desktop.state.work = Work::Selecting(SelectionPurpose::Recording);
    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Region));
    perform(&mut fixture);
    fixture.desktop.region_cancelled(&request);

    let next = requested_region(&mut fixture);

    assert_eq!(next.purpose, SelectionPurpose::Screenshot);
    assert!(next.restore_window);
    fixture.desktop.region_cancelled(&next);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::RestoreWindow]
    ));
}

#[test]
fn a_recording_keeps_the_window_away_until_its_last_frame() {
    let mut fixture = opened(|_| {});

    record_region(&mut fixture);
    // The shell shows the window only beside the region.
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::StandBeside(_)]
    ));
    assert_eq!(fixture.desktop.state.window, WindowPresence::Hidden);
    let job = fixture.jobs.try_recv().unwrap();

    let JobSource::Recording {
        stop,
        restore_window: true,
        ..
    } = job.source
    else {
        panic!(
            "expected a recording without the window, got {:?}",
            job.source
        );
    };

    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Recording));
    assert!(stop.try_recv().is_ok());
    assert_eq!(fixture.desktop.state.work, Work::Encoding);
    assert!(perform(&mut fixture).is_empty(), "frames are still taken");
    handle(&mut fixture, capture_complete(true));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::RestoreWindow]
    ));
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
}

#[test]
fn a_recording_shows_the_pointer_unless_it_was_turned_off() {
    for is_wanted in [true, false] {
        let mut fixture = opened(|config| config.behavior.record_pointer = is_wanted);

        record_region(&mut fixture);
        let job = fixture.jobs.try_recv().unwrap();

        let JobSource::Recording { shows_pointer, .. } = job.source else {
            panic!("expected a recording, got {:?}", job.source);
        };

        assert_eq!(shows_pointer, is_wanted);
    }
}

/// The window lies over the region, and the desktop has neither a tray nor shortcuts.
#[test]
fn a_recording_that_nothing_else_can_stop_keeps_its_slip_or_brings_the_window() {
    for (has_place, has_slips, has_keys) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (false, false, true),
    ] {
        let case = format!("place {has_place}, slips {has_slips}, keys {has_keys}");
        let mut fixture = opened(|config| {
            config.behavior.show_notifications = has_slips;

            if !has_keys {
                config.shortcuts.recording.clear();
            }
        });

        handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
        record_region(&mut fixture);
        assert!(
            matches!(fixture.effects().as_slice(), [Effect::StandBeside(_)]),
            "{case}"
        );
        assert_eq!(fixture.desktop.state.window, WindowPresence::Hidden);
        fixture.desktop.tell_of_recording();

        let keeps_slip = has_place && has_slips;

        if has_slips {
            assert!(matches!(fixture.effects().as_slice(), [Effect::ShowSlip]));
            assert_eq!(fixture.desktop.is_slip_needed(), !has_keys);
        }

        if has_slips && !has_place {
            fixture.desktop.slip_failed();
        }

        let comes_back = fixture
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::RestoreWindow));

        assert_eq!(comes_back, !keeps_slip && !has_keys, "{case}");

        // The window has a button of its own.
        fixture.desktop.window_put_back();
        assert!(!fixture.desktop.is_slip_needed(), "{case}");
    }
}

#[test]
fn leaving_the_overlay_brings_the_window_back_with_the_previous_result() {
    let mut fixture = opened(|_| {});
    let entry = uploaded_capture(&fixture, "latest.png");

    handle(&mut fixture, succeeded(entry));
    let receipt = fixture.desktop.state.latest.receipt.clone();

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    fixture.desktop.region_cancelled(&request);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::RestoreWindow]
    ));
    let state = &fixture.desktop.state;

    assert_eq!(state.window, WindowPresence::Shown);
    assert_eq!(state.work, Work::Idle);
    assert_eq!(*state.status, Status::ready("Region selection canceled"));
    assert_eq!(state.latest.receipt, receipt);
    assert_eq!(state.latest.ended, None);
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn a_region_that_cannot_be_captured_brings_the_window_back_with_the_reason() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    fixture
        .desktop
        .region_failed(&request, &anyhow::anyhow!("no display was found"));
    let effects = perform(&mut fixture);

    assert!(
        matches!(effects.first(), Some(Effect::RestoreWindow)),
        "{effects:?}"
    );
    assert_failure_is_visible(&fixture, "Capture failed", "no display was found");
}

/// Wayland desktops may ask before a program gets a picture.
#[test]
fn a_question_of_the_desktop_that_is_answered_with_no_is_no_failure() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    fixture.desktop.region_failed(&request, &Canceled.into());
    assert_eq!(
        *fixture.desktop.state.status,
        Status::ready("Region selection canceled")
    );
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::RestoreWindow]
    ));

    fixture.desktop.capture_screen();
    let Some(Effect::CaptureScreen(capture)) = fixture.effects().pop() else {
        panic!("the picture of the screen was not requested");
    };

    fixture
        .desktop
        .screen_captured(*capture, Err(Canceled.into()));
    assert_eq!(
        *fixture.desktop.state.status,
        Status::ready("Screenshot canceled")
    );
    assert!(!fixture.desktop.state.work.is_busy());
}

/// The screen and the encoder take a while to open. It can be stopped before that.
#[test]
fn a_recording_without_a_single_frame_is_canceled() {
    let mut fixture = opened(|_| {});
    let entry = uploaded_capture(&fixture, "latest.png");

    handle(&mut fixture, succeeded(entry));
    let receipt = fixture.desktop.state.latest.receipt.clone();

    record_region(&mut fixture);
    perform(&mut fixture);
    fixture.desktop.toggle_recording();
    handle(&mut fixture, capture_complete(true));
    handle(&mut fixture, failed(FailureStage::CaptureCanceled, ""));

    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::RestoreWindow]
    ));
    let state = &fixture.desktop.state;

    assert_eq!(state.work, Work::Idle);
    assert_eq!(*state.status, Status::ready("Recording canceled"));
    assert_eq!(state.latest.receipt, receipt);
    assert_eq!(state.latest.ended, None);
    assert!(state.landing.is_none());
}

#[test]
fn captures_from_the_tray_open_no_window_even_if_they_fail() {
    let mut fixture = in_the_tray();

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    assert!(!request.restore_window);
    fixture.desktop.region_cancelled(&request);
    assert!(perform(&mut fixture).is_empty());

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    choose_region(&mut fixture, &request);
    // Nobody sees the picture arrive, so nothing is kept for it.
    assert!(fixture.desktop.state.landing.is_none());
    assert!(perform(&mut fixture).is_empty());
    assert!(fixture.jobs.try_recv().is_ok());
    handle(&mut fixture, capture_complete(false));
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowSlip]
    ));
    assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);
    fixture.desktop.dismiss_slip();
    fixture.effects();

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    fixture
        .desktop
        .region_failed(&request, &anyhow::anyhow!("no display was found"));
    assert_failure_is_told(&mut fixture, "Capture failed", "no display was found");
    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    choose_region(&mut fixture, &request);
    handle(&mut fixture, failed(FailureStage::Save, "the disk is full"));
    assert_failure_is_told(&mut fixture, "Save failed", "the disk is full");
}

#[test]
fn a_minimized_window_stays_minimized() {
    let mut fixture = opened(|_| {});

    fixture.desktop.window_minimized(true);
    assert_eq!(fixture.desktop.state.window, WindowPresence::Minimized);

    for (failure, slip) in [
        (None, Slip::Result),
        (Some("the folder is not writable"), Slip::Failure),
    ] {
        handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Screenshot));

        // The shell leaves a minimized window where the user put it.
        let Some(Effect::CaptureScreen(capture)) = fixture.effects().pop() else {
            panic!("expected a screen capture");
        };

        fixture
            .desktop
            .screen_captured(*capture, Ok((picture(), None)));
        let result = match failure {
            Some(reason) => failed(FailureStage::Save, reason),
            None => succeeded(saved_capture(&fixture, "capture.png")),
        };

        handle(&mut fixture, result);
        assert!(
            perform(&mut fixture)
                .iter()
                .all(|effect| !matches!(effect, Effect::ShowWindow | Effect::OfferWindow))
        );
        assert_eq!(fixture.desktop.state.slip.as_deref(), Some(&slip));
        assert_eq!(fixture.desktop.state.window, WindowPresence::Minimized);
    }

    assert_failed(&fixture, "Save failed", "the folder is not writable");

    // The user has brought it back by himself.
    fixture.desktop.window_activated();
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
    assert_eq!(fixture.desktop.state.slip, None);
}

#[test]
fn a_window_behind_another_program_goes_back_there() {
    let mut fixture = opened(|_| {});

    fixture.desktop.window_left_behind();

    for failure in [None, Some("the folder is not writable")] {
        handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Region));
        let request = requested_region(&mut fixture);

        // It is taken out of the picture, so it has to come back.
        assert!(request.restore_window);
        choose_region(&mut fixture, &request);
        assert!(matches!(
            fixture.effects().as_slice(),
            [Effect::RestoreWindow]
        ));
        fixture.desktop.window_put_back();
        assert_eq!(fixture.desktop.state.window, WindowPresence::Behind);

        if let Some(reason) = failure {
            handle(&mut fixture, failed(FailureStage::Save, reason));
            assert_failure_is_told(&mut fixture, "Save failed", reason);
        } else {
            let entry = saved_capture(&fixture, "capture.png");

            handle(&mut fixture, succeeded(entry));
            assert!(matches!(
                perform(&mut fixture).as_slice(),
                [Effect::ShowSlip]
            ));
            assert_eq!(fixture.desktop.state.slip.as_deref(), Some(&Slip::Result));
        }

        fixture.desktop.dismiss_slip();
        fixture.effects();
    }

    // A selection that was left is not worth a word.
    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Region));
    let request = requested_region(&mut fixture);

    fixture.desktop.region_cancelled(&request);
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::RestoreWindow]
    ));
    fixture.desktop.window_put_back();
    assert_eq!(fixture.desktop.state.slip, None);

    // Whoever clicks on it sees the rest there.
    fixture.desktop.window_minimized(false);
    assert_eq!(fixture.desktop.state.window, WindowPresence::Behind);
    fixture.desktop.window_activated();
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
}

#[test]
fn a_command_does_what_the_shortcut_does() {
    let mut fixture = in_the_tray();
    let ask = |task| DesktopEvent::Asked(Request::Start(task));

    handle(&mut fixture, ask(Task::Region));
    let region = requested_region(&mut fixture);

    // The same once more ends the selection, and another one takes its place.
    handle(&mut fixture, ask(Task::Screen));
    assert!(fixture.desktop.is_selection_withdrawn());
    drop(region);

    let mut fixture = in_the_tray();

    record_region(&mut fixture);
    handle(&mut fixture, ask(Task::Recording));
    assert!(matches!(fixture.desktop.state.work, Work::Encoding));
}

/// Nothing on this computer can draw the overlays.
fn fail_selection(fixture: &mut Fixture) {
    let request = requested_region(fixture);

    fixture
        .desktop
        .region_failed(&request, &anyhow::anyhow!("no graphics adapter"));
}

/// What becomes of an action before the window fails.
type Course = fn(&mut Fixture);

/// Without graphics, `ShareR` starts once more to draw in software.
#[test]
fn another_start_repeats_only_an_action_that_has_not_happened() {
    let cases: [(Task, Course, bool); 11] = [
        (Task::Region, fail_selection, true),
        // One more start only wants to see the window, at whatever moment it comes.
        (
            Task::Region,
            |fixture| handle(fixture, DesktopEvent::Asked(Request::Show)),
            true,
        ),
        (
            Task::Region,
            |fixture| {
                fail_selection(fixture);
                handle(fixture, DesktopEvent::Asked(Request::Show));
            },
            true,
        ),
        (
            Task::Region,
            |fixture| {
                let request = requested_region(fixture);

                fixture.desktop.region_cancelled(&request);
            },
            false,
        ),
        (
            Task::Region,
            |fixture| {
                let request = requested_region(fixture);

                choose_region(fixture, &request);
            },
            false,
        ),
        (
            Task::Region,
            |fixture| {
                let mut request = requested_region(fixture);

                request.purpose = SelectionPurpose::Recording;
                choose_region(fixture, &request);
            },
            false,
        ),
        // An older capture gets its folder meanwhile.
        (
            Task::Region,
            |fixture| {
                fail_selection(fixture);
                fixture.desktop.hold(picture(), FailureStage::Save);
                fixture.desktop.retry_held();
                assert_eq!(fixture.desktop.state.work, Work::Saving);

                let entry = saved_capture(fixture, "capture.png");

                handle(fixture, succeeded(entry));
            },
            true,
        ),
        // Somebody is asked about the text, and the clipboard can have another one by now.
        (
            Task::Clipboard,
            |fixture| {
                handle(fixture, capture_complete(false));
                handle(fixture, failed(FailureStage::Unseen, ""));
            },
            false,
        ),
        // The host may have it all the same.
        (
            Task::Clipboard,
            |fixture| handle(fixture, failed(FailureStage::Upload, "No connection")),
            false,
        ),
        (
            Task::Clipboard,
            |fixture| {
                let entry = uploaded_capture(fixture, "clipboard.png");

                handle(fixture, succeeded(entry));
            },
            false,
        ),
        // Nobody waits for it any more.
        (
            Task::Region,
            |fixture| {
                fail_selection(fixture);
                handle(fixture, DesktopEvent::TrayMenu(TrayAction::Show));
            },
            false,
        ),
    ];

    for (index, (task, happen, is_owed)) in cases.into_iter().enumerate() {
        for start in [
            DesktopEvent::Started(task),
            DesktopEvent::Asked(Request::Start(task)),
        ] {
            let mut fixture = in_the_tray();

            handle(&mut fixture, start);
            assert_eq!(fixture.desktop.pending.owed, Some(task), "{index}");
            happen(&mut fixture);
            assert_eq!(
                fixture.desktop.pending.owed,
                is_owed.then_some(task),
                "{index}"
            );
        }
    }
}

#[test]
fn another_start_owes_nothing_for_a_recording_that_was_stopped() {
    let mut fixture = in_the_tray();

    record_region(&mut fixture);
    handle(
        &mut fixture,
        DesktopEvent::Asked(Request::Start(Task::Recording)),
    );
    assert!(matches!(fixture.desktop.state.work, Work::Encoding));
    assert_eq!(fixture.desktop.pending.owed, None);
}

#[test]
fn another_start_owes_nothing_to_somebody_who_quits() {
    let mut fixture = in_the_tray();

    handle(&mut fixture, DesktopEvent::Started(Task::Region));
    // The window can ask for that as well, and then nothing comes from the tray.
    fixture.desktop.quit_requested();
    assert_eq!(fixture.desktop.pending.owed, None);
}

/// What `ShareR` is busy with, and what it still owes to an earlier start because of that.
type Occupation = (fn(&mut Fixture), Option<Task>);

/// Whoever was told to wait asks again. Nobody expects it from the next program.
#[test]
fn another_start_owes_nothing_that_was_refused() {
    let occupations: [Occupation; 5] = [
        (|fixture| fixture.desktop.upload_clipboard(), None),
        (record_region, None),
        (|fixture| fixture.desktop.state.wizard.visible = true, None),
        // This is still to be done.
        (
            |fixture| handle(fixture, DesktopEvent::Started(Task::Screen)),
            Some(Task::Screen),
        ),
        (
            |fixture| handle(fixture, DesktopEvent::Started(Task::Clipboard)),
            Some(Task::Clipboard),
        ),
    ];

    for (index, (occupy, owed)) in occupations.into_iter().enumerate() {
        for task in [Task::Screen, Task::Region, Task::Clipboard] {
            let mut fixture = in_the_tray();

            occupy(&mut fixture);
            handle(&mut fixture, DesktopEvent::Asked(Request::Start(task)));
            assert_eq!(fixture.desktop.pending.owed, owed, "{index}, {task:?}");
        }
    }
}

/// While a region is selected, only another capture takes its place.
#[test]
fn another_start_owes_what_takes_the_place_of_a_selection() {
    for (task, owed) in [
        (Task::Screen, Some(Task::Screen)),
        (Task::Recording, Some(Task::Recording)),
        // Once more the same means that nobody wants it any more.
        (Task::Region, None),
        // Nothing uploads the clipboard now, so nothing does it later.
        (Task::Clipboard, Some(Task::Region)),
    ] {
        let mut fixture = in_the_tray();

        handle(&mut fixture, DesktopEvent::Started(Task::Region));
        handle(&mut fixture, DesktopEvent::Asked(Request::Start(task)));
        assert_eq!(fixture.desktop.pending.owed, owed, "{task:?}");
    }
}

/// The question is lost with this program, but the next one cannot upload anything else.
#[test]
fn another_start_does_not_read_the_clipboard_once_more() {
    let mut fixture = Fixture::new();

    fixture.desktop.pending.restart = Restart::Possible;
    handle(&mut fixture, DesktopEvent::Started(Task::Clipboard));
    // The worker has read it.
    handle(&mut fixture, capture_complete(false));
    assert_eq!(fixture.desktop.pending.owed, None);
    handle(
        &mut fixture,
        DesktopEvent::Job(JobResult::Error {
            failure: Failure::new(FailureStage::Unseen, ""),
            payload: Some(Box::new(UploadPayload::from_bytes(
                b"a note".to_vec(),
                "clipboard.txt".to_owned(),
                "text/plain".to_owned(),
            ))),
        }),
    );
    assert!(fixture.desktop.state.confirmation.is_some());
    assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));
    fail_window(&mut fixture);
    assert!(matches!(fixture.effects().as_slice(), [Effect::Abort(_)]));
    assert_eq!(fixture.desktop.pending.restart, Restart::Decided);
    assert_eq!(fixture.desktop.pending.owed, None);
}

/// The first window comes in the middle of what another start has asked for.
#[test]
fn a_window_that_never_opens_leaves_the_action_to_another_start() {
    for task in [Task::Region, Task::Screen] {
        for start in [
            DesktopEvent::Started(task),
            DesktopEvent::Asked(Request::Start(task)),
        ] {
            let mut fixture = Fixture::new();

            fixture.desktop.pending.restart = Restart::Possible;
            handle(&mut fixture, start);
            assert!(fixture.desktop.is_picturing());
            fixture.effects();
            fail_window(&mut fixture);
            assert!(matches!(fixture.effects().as_slice(), [Effect::Abort(_)]));
            assert_eq!(fixture.desktop.pending.restart, Restart::Decided);
            assert_eq!(fixture.desktop.pending.owed, Some(task));
        }
    }
}

/// Another start gets its answer before anybody reads its request.
#[test]
fn a_request_at_the_last_moment_is_left_to_another_start() {
    let mut fixture = Fixture::new();

    fixture.desktop.pending.restart = Restart::Possible;
    fail_window(&mut fixture);
    assert!(matches!(fixture.effects().as_slice(), [Effect::Abort(_)]));

    for request in [Request::Start(Task::Clipboard), Request::Show] {
        handle(&mut fixture, DesktopEvent::Asked(request));
    }

    assert_eq!(fixture.desktop.pending.owed, Some(Task::Clipboard));
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert!(fixture.jobs.try_recv().is_err());
}

#[test]
fn a_desktop_without_recordings_says_so_at_once() {
    let mut fixture = in_the_tray();

    fixture.desktop.state.abilities.records = false;
    handle(
        &mut fixture,
        DesktopEvent::Asked(Request::Start(Task::Recording)),
    );
    assert_failure_is_told(&mut fixture, "Capture failed", NO_RECORDING);
}

#[test]
fn nothing_brings_the_window_into_a_picture() {
    let requests: [fn() -> DesktopEvent; 2] = [
        || DesktopEvent::Asked(Request::Show),
        || DesktopEvent::TrayMenu(TrayAction::Show),
    ];

    for request in requests {
        let mut fixture = in_the_tray();

        fixture.desktop.capture_region();
        let region = requested_region(&mut fixture);

        handle(&mut fixture, request());
        assert!(perform(&mut fixture).is_empty(), "the overlay is open");

        // The picture is complete with the choice, and nobody has to ask again.
        choose_region(&mut fixture, &region);
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowWindow]
        ));
        assert!(perform(&mut fixture).is_empty(), "once is enough");

        // A picture of the whole screen has no such moment before it is taken.
        let mut fixture = in_the_tray();
        let capture = requested_screen(&mut fixture);

        handle(&mut fixture, request());
        assert!(perform(&mut fixture).is_empty(), "the screen is captured");
        fixture
            .desktop
            .screen_captured(capture, Ok((picture(), None)));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowWindow]
        ));
        assert!(perform(&mut fixture).is_empty(), "once is enough");
    }
}

#[test]
fn quitting_ends_a_selection_first() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    fixture.desktop.quit_requested();
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::LeaveSelection]
    ));
    fixture.desktop.region_cancelled(&request);
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

#[test]
fn quitting_during_a_capture_keeps_the_picture() {
    let mut fixture = opened(|_| {});
    let capture = requested_screen(&mut fixture);

    fixture.desktop.quit_requested();
    assert!(perform(&mut fixture).is_empty());
    fixture
        .desktop
        .screen_captured(capture, Ok((picture(), None)));
    assert!(perform(&mut fixture).is_empty(), "it is not saved yet");
    let entry = saved_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));

    // Nobody would hear that there is no picture, so that keeps the application open.
    let mut fixture = opened(|_| {});
    let capture = requested_screen(&mut fixture);

    fixture.desktop.quit_requested();
    fixture
        .desktop
        .screen_captured(capture, Err(anyhow::anyhow!("no display was found")));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::OfferWindow]
    ));
    assert_eq!(fixture.desktop.state.status.headline, "Capture failed");
}

#[test]
fn a_window_that_opens_later_shows_the_last_failure_and_no_older_one() {
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_screen();
    requested_screen(&mut fixture);
    fixture.fail_job(FailureStage::Save, "The disk is full");
    perform(&mut fixture);
    fixture.desktop.capture_region();
    let request = requested_region(&mut fixture);

    fixture
        .desktop
        .region_failed(&request, &anyhow::anyhow!("no display was found"));
    let last = fixture.desktop.state.status.clone();

    assert_eq!(last.headline, "Capture failed");
    fixture.desktop.window_closed();
    assert_eq!(fixture.desktop.state.status, last);
}

#[test]
fn a_stopped_worker_does_not_keep_the_window_hidden() {
    for purpose in [SelectionPurpose::Screenshot, SelectionPurpose::Recording] {
        let mut fixture = opened(|_| {});

        stop_worker(&mut fixture);
        fixture.desktop.capture_region();
        let mut request = requested_region(&mut fixture);

        request.purpose = purpose;
        choose_region(&mut fixture, &request);
        let effects = perform(&mut fixture);

        assert!(
            matches!(effects.first(), Some(Effect::RestoreWindow)),
            "{effects:?}"
        );
        assert_failure_is_visible(
            &fixture,
            "Capture failed",
            "The background worker has stopped. Restart ShareR.",
        );
        assert!(fixture.desktop.recording_stop.is_none());
    }
}

#[test]
fn a_screen_capture_hides_the_window_and_saves_the_picture() {
    let mut fixture = opened(|_| {});
    let capture = requested_screen(&mut fixture);

    assert_eq!(fixture.desktop.state.window, WindowPresence::Hidden);
    assert_eq!(fixture.desktop.state.work, Work::CapturingScreen);
    // The shell brings the window back as soon as the picture is taken.
    fixture.desktop.window_shown();
    fixture
        .desktop
        .screen_captured(capture, Ok((picture(), None)));
    assert!(perform(&mut fixture).is_empty());
    assert_eq!(fixture.desktop.state.work, Work::Saving);
    let job = fixture.jobs.try_recv().unwrap();

    assert!(matches!(job.source, JobSource::Prepared { .. }));
}

#[test]
fn a_picture_is_kept_when_the_folder_dialog_answers_during_the_capture() {
    let mut fixture = opened(|_| {});
    let capture = requested_screen(&mut fixture);
    let chosen = fixture.directory.path().join("chosen");

    fixture.desktop.capture_folder_chosen(&chosen);
    assert!(fixture.desktop.state.settings.dirty);
    fixture.desktop.window_shown();
    fixture
        .desktop
        .screen_captured(capture, Ok((picture(), None)));

    assert_eq!(fixture.desktop.state.work, Work::Saving);
    assert!(fixture.jobs.try_recv().is_ok());
    // The folder stays an unsaved change.
    assert!(fixture.desktop.state.settings.dirty);
    assert_eq!(fixture.desktop.state.settings.refusal(), "");
}

#[test]
fn a_screen_capture_keeps_the_destination_that_it_started_with() {
    let mut fixture = opened(|config| {
        config.uploader_kind = UploaderKind::Litterbox;
        config.behavior.auto_upload_captures = true;
        config.behavior.save_captures = false;
        config.privacy.remove_exif = true;
    });
    let capture = requested_screen(&mut fixture);
    let behavior = &mut fixture.desktop.config.behavior;

    // From now on captures stay on this computer, and this one has no folder.
    behavior.auto_upload_captures = false;
    behavior.save_captures = true;
    fixture.desktop.config.privacy.remove_exif = false;
    fixture.desktop.window_shown();
    fixture
        .desktop
        .screen_captured(capture, Ok((picture(), None)));

    assert!(fixture.desktop.state.work.is_uploading());
    let job = fixture.jobs.try_recv().unwrap();

    assert_eq!(job.upload.unwrap().uploader.kind, UploaderKind::Litterbox);
    assert!(job.remove_exif);
    assert!(matches!(
        job.source,
        JobSource::Prepared {
            save_directory: None,
            ..
        }
    ));
}

#[test]
fn a_screen_capture_without_a_destination_does_not_even_start() {
    let mut fixture = opened(|_| {});

    // A configuration like this cannot be saved, but an older version may have left it.
    fixture.desktop.config.uploader_kind = UploaderKind::Custom;
    fixture.desktop.config.behavior.auto_upload_captures = true;
    fixture.desktop.capture_screen();
    let effects = perform(&mut fixture);

    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert_eq!(fixture.desktop.state.status.headline, "Settings incomplete");
    assert!(
        fixture
            .desktop
            .state
            .status
            .detail
            .starts_with("Finish setting up the upload host in Settings"),
        "{:?}",
        fixture.desktop.state.status
    );
}

#[test]
fn a_failed_screen_capture_from_the_tray_is_told_once() {
    let mut fixture = in_the_tray();
    let capture = requested_screen(&mut fixture);

    fixture
        .desktop
        .screen_captured(capture, Err(anyhow::anyhow!("no display was found")));
    assert_failure_is_told(&mut fixture, "Capture failed", "no display was found");
    fixture.desktop.dismiss_slip();
    fixture.effects();

    // Whoever takes no second one is not told about the first one again.
    let capture = requested_screen(&mut fixture);

    fixture
        .desktop
        .screen_captured(capture, Err(Canceled.into()));
    assert!(perform(&mut fixture).is_empty());
    assert_eq!(fixture.desktop.state.status.headline, "Capture failed");

    // The same failure with the window already back needs no slip.
    let capture = requested_screen(&mut fixture);

    fixture.desktop.window_shown();
    fixture
        .desktop
        .screen_captured(capture, Err(anyhow::anyhow!("no display was found")));
    assert!(perform(&mut fixture).is_empty());
    assert_failure_is_visible(&fixture, "Capture failed", "no display was found");
}

#[test]
fn a_missing_tray_opens_a_hidden_application_and_says_why() {
    for is_open in [false, true] {
        for (icon, words) in [
            (
                TrayIcon::Failed("no library".to_owned()),
                format!("ShareR has no icon in the {TRAY}: no library"),
            ),
            (
                TrayIcon::Unseen,
                format!(
                    "This desktop has no {TRAY}, so ShareR cannot run hidden. Closing the \
                     window quits ShareR."
                ),
            ),
        ] {
            let mut fixture = Fixture::new();

            if is_open {
                fixture.desktop.window_shown();
            }

            // The settings explain a desktop without a tray to whoever has the window open.
            let is_told = !is_open || icon != TrayIcon::Unseen;

            handle(&mut fixture, DesktopEvent::Tray(icon));
            let effects = perform(&mut fixture);
            let state = &fixture.desktop.state;

            assert_eq!(
                matches!(effects.as_slice(), [Effect::OfferWindow]),
                !is_open
            );
            assert_eq!(effects.is_empty(), is_open);
            assert!(!state.tray_available);
            assert_eq!(state.window, WindowPresence::Shown);
            assert_eq!(
                state.warnings.first().map(ToString::to_string),
                is_told.then_some(words)
            );
            assert!(state.warnings.len() < 2);
        }
    }
}

#[test]
fn news_about_a_missing_tray_disturbs_no_picture() {
    // The window is only away for the capture, and comes back on its own.
    let mut fixture = opened(|_| {});

    fixture.desktop.capture_region();
    requested_region(&mut fixture);
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    assert!(perform(&mut fixture).is_empty());
    assert_eq!(fixture.desktop.state.warnings, []);

    // A command has started the application with that capture.
    let mut fixture = Fixture::new();

    handle(
        &mut fixture,
        DesktopEvent::Asked(Request::Start(Task::Region)),
    );
    let region = requested_region(&mut fixture);

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    assert!(perform(&mut fixture).is_empty(), "the overlay is open");
    fixture.desktop.region_cancelled(&region);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::OfferWindow]
    ));
}

#[test]
fn a_missing_tray_opens_no_window_into_a_recording() {
    // The news come while the recorder is running, and nobody has asked for the window.
    let mut fixture = Fixture::new();

    record_region(&mut fixture);
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowSlip]
    ));
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    assert!(perform(&mut fixture).is_empty());

    handle(
        &mut fixture,
        DesktopEvent::Asked(Request::Start(Task::Recording)),
    );
    assert_eq!(fixture.desktop.state.work, Work::Encoding);
    // Frames are still taken, so nothing appears.
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::CloseSlip]
    ));

    let entry = saved_capture(&fixture, "capture.webp");

    handle(&mut fixture, capture_complete(false));
    handle(&mut fixture, succeeded(entry));
    // The window tells what a slip would have told.
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::OfferWindow]
    ));
    assert!(fixture.desktop.state.slip.is_none());

    // Whoever asks for the window has got it, and it does not come a second time.
    let mut fixture = Fixture::new();

    record_region(&mut fixture);
    perform(&mut fixture);
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    handle(&mut fixture, DesktopEvent::Asked(Request::Show));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow]
    ));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::CloseSlip]
    ));
    fixture.desktop.window_minimized(true);
    handle(&mut fixture, capture_complete(false));
    assert!(perform(&mut fixture).is_empty());

    // An icon that comes in the meantime does as well, even if it does not stay for ever.
    let mut fixture = Fixture::new();

    record_region(&mut fixture);
    perform(&mut fixture);

    for icon in [TrayIcon::Unseen, TrayIcon::Ready, TrayIcon::Unseen] {
        handle(&mut fixture, DesktopEvent::Tray(icon));
    }

    handle(&mut fixture, capture_complete(false));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::CloseSlip]
    ));

    // Without a shortcut nothing but the slip can end the recording, so it stays.
    // The news can also come before the region is chosen.
    for is_selecting in [true, false] {
        let mut fixture = Fixture::with_config(|config| config.shortcuts.recording.clear());

        if is_selecting {
            handle(
                &mut fixture,
                DesktopEvent::Asked(Request::Start(Task::Region)),
            );
            let mut region = requested_region(&mut fixture);

            region.purpose = SelectionPurpose::Recording;
            handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
            choose_region(&mut fixture, &region);
        } else {
            record_region(&mut fixture);
        }

        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowSlip]
        ));

        if !is_selecting {
            handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
        }

        assert!(perform(&mut fixture).is_empty());
        assert!(fixture.desktop.is_slip_needed());
        fixture.desktop.toggle_recording();
        assert_eq!(fixture.desktop.state.work, Work::Encoding);
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::CloseSlip]
        ));

        let entry = saved_capture(&fixture, "capture.webp");

        handle(&mut fixture, capture_complete(false));
        handle(&mut fixture, succeeded(entry));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::OfferWindow]
        ));
    }
}

/// A command has started the application for this recording, and it has never had a window.
#[test]
fn a_recording_without_a_slip_brings_a_window_that_was_never_open() {
    for (has_slips, has_tray) in [(true, false), (false, false), (false, true)] {
        let case = format!("slips {has_slips}, tray {has_tray}");
        let mut fixture = Fixture::with_config(|config| {
            config.behavior.show_notifications = has_slips;
            config.shortcuts.recording.clear();
        });

        handle(
            &mut fixture,
            DesktopEvent::Tray(if has_tray {
                TrayIcon::Ready
            } else {
                TrayIcon::Unseen
            }),
        );
        // The news about the tray have come while the region was selected.
        fixture.effects();
        fixture.desktop.window_closed();
        record_region(&mut fixture);

        if has_slips {
            assert!(matches!(fixture.effects().as_slice(), [Effect::ShowSlip]));
            // The whole display is recorded, so it has no place.
            fixture.desktop.slip_failed();
        }

        let effects = perform(&mut fixture);

        assert_eq!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::OfferWindow)),
            !has_tray,
            "{case}: {effects:?}"
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::RestoreWindow)),
            "{case}: it does nothing for a closed window"
        );
        // It has a button that ends the recording, and does not come a second time.
        handle(&mut fixture, capture_complete(false));
        assert!(perform(&mut fixture).is_empty(), "{case}");
    }
}

#[test]
fn a_tray_that_comes_or_goes_later_changes_only_what_closing_does() {
    let mut fixture = opened(|_| {});

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    assert!(!fixture.desktop.state.tray_available);
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Ready));
    fixture.desktop.close_requested();
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::CloseWindow]
    ));

    // The panel is gone, for example at the end of the session.
    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    assert!(perform(&mut fixture).is_empty());
    assert_eq!(fixture.desktop.state.warnings, []);

    handle(&mut fixture, DesktopEvent::Asked(Request::Show));
    perform(&mut fixture);
    fixture.desktop.close_requested();
    assert!(matches!(perform(&mut fixture).as_slice(), [Effect::Quit]));
}

fn fail_window(fixture: &mut Fixture) {
    fixture
        .desktop
        .window_failed(anyhow::anyhow!("no graphics adapter"));
}

#[test]
fn a_window_that_never_opened_ends_the_application_with_a_reason() {
    for icon in [None, Some(TrayIcon::Ready), Some(TrayIcon::Unseen)] {
        let mut fixture = Fixture::new();

        if let Some(icon) = icon {
            handle(&mut fixture, DesktopEvent::Tray(icon));
            fixture.effects();
        }

        fail_window(&mut fixture);
        assert!(matches!(
            fixture.effects().as_slice(),
            [Effect::Abort(error)] if error.to_string() == "no graphics adapter"
        ));
    }
}

#[test]
fn a_window_that_fails_later_ends_only_an_unreachable_application() {
    let mut fixture = opened(|_| {});

    fixture.desktop.close_requested();
    perform(&mut fixture);
    fail_window(&mut fixture);
    assert!(matches!(fixture.effects().as_slice(), [Effect::Report(_)]));
    // The next click tries again.
    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Show));
    assert!(matches!(fixture.effects().as_slice(), [Effect::ShowWindow]));

    handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
    fail_window(&mut fixture);
    assert!(matches!(fixture.effects().as_slice(), [Effect::Abort(_)]));
}

#[test]
fn a_window_that_fails_does_not_cut_off_an_upload() {
    for has_tray in [true, false] {
        let mut fixture = in_the_tray();

        fixture.upload_clipboard();
        assert!(fixture.desktop.state.work.is_uploading());
        fixture.effects();

        if !has_tray {
            handle(&mut fixture, DesktopEvent::Tray(TrayIcon::Unseen));
        }

        fail_window(&mut fixture);
        assert!(matches!(fixture.effects().as_slice(), [Effect::Report(_)]));

        let entry = uploaded_capture(&fixture, "capture.png");

        handle(&mut fixture, succeeded(entry));
        assert_eq!(
            fixture
                .effects()
                .iter()
                .any(|effect| matches!(effect, Effect::Quit)),
            !has_tray
        );
    }
}

/// A recording as MP4 needs `FFmpeg`, and only a window can offer it.
#[test]
fn an_offer_that_no_window_can_show_does_not_keep_the_application_waiting() {
    for restart in [Restart::Possible, Restart::Useless] {
        let mut fixture = Fixture::new();

        fixture.desktop.pending.restart = restart;
        fixture.desktop.pending.owed = Some(Task::Recording);
        fixture.desktop.offer_encoder_from(None);
        fixture.effects();
        fail_window(&mut fixture);
        assert!(matches!(fixture.effects().as_slice(), [Effect::Abort(_)]));
        // The next program makes the offer in a window that opens.
        assert_eq!(fixture.desktop.pending.owed, Some(Task::Recording));
    }
}

/// It would cut it off, and nobody would get the link.
#[test]
fn another_start_waits_for_the_end_of_an_upload() {
    let mut fixture = Fixture::new();

    fixture.desktop.pending.restart = Restart::Possible;
    fixture.upload_clipboard();
    fixture.effects();
    fail_window(&mut fixture);
    assert!(fixture.effects().is_empty());

    let entry = uploaded_capture(&fixture, "capture.png");

    handle(&mut fixture, succeeded(entry));
    assert!(matches!(
        fixture.effects().as_slice(),
        [Effect::CloseSlip, Effect::OfferWindow]
    ));
    fail_window(&mut fixture);
    assert!(matches!(fixture.effects().as_slice(), [Effect::Abort(_)]));
}

/// Neither another start nor macOS lets this one finish its work.
#[test]
fn links_that_only_the_page_has_are_recorded_before_a_missing_window_ends_the_application() {
    for restart in [Restart::Possible, Restart::Useless] {
        let mut fixture = Fixture::new();

        fixture.desktop.pending.restart = restart;
        fixture.finish_job(ProcessedUpload {
            history_warning: Some(UNSAVED.to_owned()),
            ..processed(HistoryEntry {
                link: "https://public.example/original".to_owned(),
                ..HistoryEntry::default()
            })
        });
        fixture.effects();
        fail_window(&mut fixture);
        assert!(matches!(fixture.effects().as_slice(), [Effect::Abort(_)]));
        assert_eq!(entry_count(&fixture.open_storage()), 1, "{restart:?}");
    }
}

#[test]
fn a_second_launch_brings_the_window_back_as_it_was() {
    let mut fixture = in_the_tray();

    handle(&mut fixture, DesktopEvent::Asked(Request::Show));
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow]
    ));
    assert_eq!(fixture.desktop.state.window, WindowPresence::Shown);
    assert!(fixture.desktop.state.history.is_checking());

    // A window that is already open may be behind others.
    fixture.desktop.show_page(Page::Settings);
    fixture.desktop.state.settings.section = SettingsSection::Upload;
    fixture
        .desktop
        .edit_custom_endpoint(UNSAVED_ENDPOINT.to_owned());
    fixture.desktop.close_requested();
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::HideWindow]
    ));

    for _ in 0..2 {
        handle(&mut fixture, DesktopEvent::Asked(Request::Show));
        assert!(matches!(
            perform(&mut fixture).as_slice(),
            [Effect::ShowWindow]
        ));
        let state = &fixture.desktop.state;

        assert_eq!(state.window, WindowPresence::Shown);
        assert_eq!(state.page, Page::Settings);
        assert_eq!(state.settings.section, SettingsSection::Upload);
        assert_eq!(state.settings.draft.uploader_url, UNSAVED_ENDPOINT);
    }
}

#[test]
fn choosing_a_file_from_the_tray_needs_a_window_only_for_a_failure() {
    let mut fixture = in_the_tray();

    handle(
        &mut fixture,
        failed(FailureStage::Upload, "server unavailable"),
    );
    perform(&mut fixture);
    fixture.desktop.close_requested();
    perform(&mut fixture);
    assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);
    assert_eq!(fixture.desktop.state.status.headline, "Upload failed");

    // The older failure is still the status, but it has nothing to do with the dialog.
    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::ChooseFile));
    let effects = perform(&mut fixture);

    assert!(
        matches!(effects.as_slice(), [Effect::PickUploadFile(_)]),
        "{effects:?}"
    );
    let file = fixture.directory.path().join("file.bin");

    fixture.desktop.upload_file(file.clone());
    assert!(perform(&mut fixture).is_empty());
    let job = fixture.jobs.try_recv().unwrap();

    assert!(matches!(&job.source, JobSource::File(path) if path == &file));

    let entry = saved_capture(&fixture, "file.bin");

    handle(&mut fixture, succeeded(entry));
    fixture.desktop.dismiss_slip();
    perform(&mut fixture);
    stop_worker(&mut fixture);
    fixture.desktop.upload_file(file);
    // Nothing but a restart of the application helps.
    assert!(matches!(
        perform(&mut fixture).as_slice(),
        [Effect::ShowWindow]
    ));
    assert_failure_is_visible(
        &fixture,
        "Upload failed",
        "The background worker has stopped. Restart ShareR.",
    );
}

#[test]
fn without_permission_no_capture_starts_and_the_page_leads_to_the_system() {
    let captures: [fn(&mut Fixture); 3] = [
        |fixture| fixture.desktop.capture_screen(),
        |fixture| fixture.desktop.capture_region(),
        |fixture| fixture.desktop.toggle_recording(),
    ];

    for capture in captures {
        let mut fixture = in_the_tray();

        fixture.desktop.screen_access = || false;
        capture(&mut fixture);

        assert_eq!(
            fixture.desktop.state.status.headline,
            FailureStage::Access.status()
        );
        assert!(fixture.desktop.state.status.tone.needs_attention());
        assert!(!fixture.desktop.state.work.is_busy());
        assert!(perform(&mut fixture).is_empty(), "nothing is hidden for it");
    }
}

#[test]
fn a_shortcut_without_permission_brings_up_the_explanation() {
    let mut fixture = in_the_tray();

    fixture.desktop.screen_access = || false;
    handle(&mut fixture, DesktopEvent::TrayMenu(TrayAction::Region));
    assert_failure_is_told(
        &mut fixture,
        FailureStage::Access.status(),
        "Allow ShareR under Privacy & Security, Screen Recording. Then quit ShareR and start it \
         again. If it is already allowed there, quit it, remove it from the list, start it, and \
         capture again.",
    );
}
