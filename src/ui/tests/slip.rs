//! What the slip on the desktop says, offers, and how long it stays.

use std::time::{Duration, Instant};

use gpui_kit::{TestAppContext, px};
use sharer::{
    history::HistoryEntry,
    presentation::{COMPUTER, by_system},
    upload::UploaderKind,
};

use super::harness::{LINK, TestApp, plain_shortcuts, uploading};
use crate::{
    app::{
        desktop::{Desktop, DesktopEvent},
        job::{FailureStage, JobResult},
        shell::testing::{finish, finish_capture, finish_record},
        slip::Slip,
        state::{
            Copied, DeadShortcut, Failure, JobFile, Page, RecordingWork, RefusedFolder,
            ShortcutSlot, WindowPresence, Work,
        },
    },
    tray::TrayAction,
    ui::words,
};

/// Shorter than the time that a slip stays.
const A_WHILE: Duration = Duration::from_secs(4);
/// Together with [`A_WHILE`] it is longer.
const MORE: Duration = Duration::from_secs(3);

/// A capture from the tray has been saved, and its picture is on the clipboard.
fn saved(desktop: &mut Desktop) {
    finish_capture(desktop, Some(Copied::Image), "");
}

fn region() -> JobFile {
    JobFile {
        name: "region.png".to_owned(),
        ..JobFile::default()
    }
}

fn recording() -> Work {
    Work::Recording(RecordingWork {
        started: Instant::now(),
        limit: Duration::from_secs(300),
        size: None,
        uploads: false,
    })
}

fn slip(app: &mut TestApp<'_>) -> Option<Slip> {
    app.state(|state| state.slip.as_deref().copied())
}

#[gpui_kit::test]
fn a_saved_capture_offers_what_people_do_next(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
    });

    app.slip(saved);
    assert_eq!(slip(&mut app), Some(Slip::Result));
    assert_eq!(
        spoken(&mut app),
        format!("Saved on this {COMPUTER}. region.png. Image copied")
    );
    assert_eq!(app.find("slip-copy").label(), Some("Copy image"));
    assert_eq!(app.find("slip-open").label(), Some("Open"));
    assert_eq!(app.find("slip-upload").label(), Some("Upload to Litterbox"));

    app.click("slip-body");
    assert_eq!(slip(&mut app), None);
    assert!(app.effects().contains(&"ShowWindow".to_owned()));
}

#[gpui_kit::test]
fn what_the_clipboard_has_of_an_hdr_capture_is_named(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        let name = "region-hdr.jpg";
        let entry = HistoryEntry::local(name.to_owned(), 3, name.as_ref());

        finish_record(desktop, entry, Some(Copied::Image));
    });
    assert_eq!(
        spoken(&mut app),
        format!("Saved on this {COMPUTER}. region-hdr.jpg. Standard version copied")
    );
}

/// The answer to a shortcut that came too early leaves together with the job.
#[gpui_kit::test]
fn a_result_says_that_the_next_request_did_not_start(cx: &mut TestAppContext) {
    const NOTE: &str = "The next request did not start. Try again.";

    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        desktop.state.work = Work::Saving;
        desktop.run(TrayAction::Screenshot);
        saved(desktop);
    });
    assert_eq!(slip(&mut app), Some(Slip::Result));
    assert_eq!(
        spoken(&mut app),
        format!("Saved on this {COMPUTER}. Image copied. {NOTE}")
    );
    assert!(app.shows("slip-open"));

    // It breaks before it is cut off, so it only must not run into the button.
    let note = app.find("slip-more").bounds();
    let button = app.find("slip-copy").bounds();

    assert!(
        note.bottom() + px(4.) <= button.top(),
        "{note:?}, {button:?}"
    );

    app.change(saved);
    assert!(!spoken(&mut app).contains(NOTE));
}

#[gpui_kit::test]
fn a_slip_leaves_after_it_could_be_read(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(saved);
    app.wait(A_WHILE);
    assert_eq!(slip(&mut app), Some(Slip::Result));

    // Another one has its whole time again.
    app.change(saved);
    app.wait(A_WHILE);
    assert_eq!(slip(&mut app), Some(Slip::Result));
    app.wait(MORE);
    assert_eq!(slip(&mut app), None);
}

#[gpui_kit::test]
fn a_slip_leaves_after_the_pointer_has_left_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(saved);
    app.point_at("slip-body");

    // Elsewhere the window has to know that the pointer is there, which that of a test denies.
    if cfg!(target_os = "macos") {
        app.wait(A_WHILE + MORE);
        assert_eq!(slip(&mut app), Some(Slip::Result), "somebody reads it");
    }

    app.point_elsewhere();

    let place = app.with(|window, _| window.mouse_position());

    assert!(place.x < px(0.), "the next frame looks for it at {place:?}");
    app.wait(A_WHILE + MORE);
    assert_eq!(slip(&mut app), None);
}

#[gpui_kit::test]
fn a_slip_waits_for_the_upload_that_was_started_on_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(saved);
    app.change(|desktop| {
        desktop.state.latest.is_source = true;
        desktop.state.job_file = Some(region());
        desktop.state.work = uploading();
    });
    app.wait(A_WHILE + MORE);
    assert!(app.says("Uploading 40%. region.png"));
    assert!(!app.shows("slip-copy"));

    app.click("slip-show");
    assert!(app.effects().contains(&"ShowWindow".to_owned()));
    assert!(app.state(|state| state.work.is_uploading()));
}

#[gpui_kit::test]
fn an_upload_that_began_by_itself_does_not_stay_in_the_way(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        desktop.state.work = Work::Saving;
        desktop.handle(
            DesktopEvent::Job(JobResult::FileReady {
                file: region(),
                saved: None,
            }),
            Instant::now(),
        );
    });
    assert_eq!(slip(&mut app), Some(Slip::Sending));
    assert!(app.says("Uploading 0%. region.png"));
    app.wait(A_WHILE + MORE);
    assert_eq!(slip(&mut app), None);
    assert!(app.state(|state| state.work.is_uploading()));

    // Its end is news again.
    app.slip(|desktop| finish_capture(desktop, Some(Copied::Link), LINK));
    let spoken = app.find("slip-body").label().unwrap().to_owned();

    assert!(spoken.ends_with("region.png. Link copied"), "{spoken}");
    assert_eq!(app.find("slip-copy").label(), Some("Copy link"));
    assert_eq!(app.find("slip-open").label(), Some("Open link"));
    assert!(!app.shows("slip-upload"));
}

#[gpui_kit::test]
fn a_refused_shortcut_can_stop_the_recording(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        desktop.state.work = Work::Recording(RecordingWork {
            started: Instant::now(),
            limit: Duration::from_secs(600),
            size: None,
            uploads: false,
        });
        desktop.run(TrayAction::Clipboard);
    });
    assert!(app.says("Stop the recording first. A recording is running."));
    app.click("slip-stop");
    assert_eq!(slip(&mut app), None);
}

#[gpui_kit::test]
fn a_recording_says_how_it_ends(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, plain_shortcuts);
    let begin = |desktop: &mut Desktop| {
        desktop.state.work = recording();
        desktop.tell_of_recording();
    };

    app.slip(begin);
    assert_eq!(slip(&mut app), Some(Slip::Recording));
    assert_eq!(
        spoken(&mut app),
        "Recording. Ctrl+Shift+F9 stops it. Stops automatically at 5:00."
    );
    app.wait(A_WHILE + MORE);
    assert_eq!(slip(&mut app), None, "it is no control panel");

    app.slip(begin);
    app.click("slip-stop");
    assert_eq!(slip(&mut app), None);
}

/// The button lies on the card, which would open the window.
#[gpui_kit::test]
fn closing_a_slip_does_nothing_else(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.test.forget_tray();
    app.change(Desktop::close_requested);
    app.slip(|_| {});
    assert_eq!(slip(&mut app), Some(Slip::StillRunning));
    app.effects();
    app.click("slip-close");
    assert_eq!(slip(&mut app), None);
    assert!(!app.effects().contains(&"ShowWindow".to_owned()));
}

/// Neither a tray nor a shortcut can end it, and the window would lie over the region.
#[gpui_kit::test]
fn a_recording_that_nothing_else_can_end_keeps_its_slip(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| config.shortcuts.recording.clear());

    app.slip(|desktop| {
        desktop.state.tray_available = false;
        desktop.state.work = recording();
        desktop.tell_of_recording();
    });
    assert_eq!(
        spoken(&mut app),
        "Recording. Stop it here or in ShareR. Stops automatically at 5:00."
    );
    assert_eq!(app.find("slip-time").label(), Some("0:00"));
    assert!(!app.shows("slip-close"));
    app.wait(A_WHILE + MORE);
    assert_eq!(slip(&mut app), Some(Slip::Recording));

    // The icon has come, and with it another way to end the recording.
    app.change(|desktop| desktop.state.tray_available = true);
    assert!(app.shows("slip-close"));
    app.wait(A_WHILE + MORE);
    assert_eq!(slip(&mut app), None);
}

/// The reason why nothing else can start takes the place of the clock only for a moment.
#[gpui_kit::test]
fn a_refused_command_leaves_a_way_to_end_the_recording(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| config.shortcuts.recording.clear());

    app.slip(|desktop| {
        desktop.state.tray_available = false;
        desktop.state.work = recording();
        desktop.tell_of_recording();
    });

    for is_closed in [false, true] {
        app.change(|desktop| desktop.run(TrayAction::Screenshot));
        assert!(matches!(slip(&mut app), Some(Slip::Refused(_))));

        if is_closed {
            app.click("slip-close");
        } else {
            app.wait(A_WHILE + MORE);
        }

        assert_eq!(slip(&mut app), Some(Slip::Recording), "{is_closed}");
        assert!(app.shows("slip-time") && app.shows("slip-stop"));
    }

    app.wait(A_WHILE + MORE);
    assert_eq!(slip(&mut app), Some(Slip::Recording));

    // The reason itself leads to the end of the recording as well.
    app.change(|desktop| desktop.run(TrayAction::Screenshot));
    app.click("slip-stop");
    assert_eq!(slip(&mut app), None);
}

#[gpui_kit::test]
fn dead_shortcuts_are_named_and_can_be_changed(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, plain_shortcuts);

    app.slip(|desktop| {
        desktop
            .state
            .settings
            .dead_shortcuts
            .insert(ShortcutSlot::Region, DeadShortcut::Taken);
        desktop.started_hidden();
    });
    assert_eq!(slip(&mut app), Some(Slip::DeadShortcuts));
    assert_eq!(
        spoken(&mut app),
        "A shortcut does not work. Ctrl+Shift+F8 is used by another app. \
         Capture region needs other keys."
    );
    assert_eq!(app.find("slip-keys").label(), Some("Change keys"));
    app.click("slip-keys");
    assert_eq!(slip(&mut app), None);
    assert_eq!(app.state(|state| state.page), Page::Settings);
    assert!(app.effects().contains(&"ShowWindow".to_owned()));
}

#[gpui_kit::test]
fn the_first_closed_window_says_that_sharer_stays(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.test.forget_tray();
    app.change(Desktop::close_requested);
    app.slip(|_| {});
    assert_eq!(slip(&mut app), Some(Slip::StillRunning));
    // Most people see it with the shortcuts that their system came with.
    assert_eq!(
        spoken(&mut app),
        by_system(
            "ShareR keeps running. Its icon is in the menu bar. Cmd+Shift+2 still captures.",
            "ShareR keeps running. Its icon is in the tray. Ctrl+PrtSc still captures."
        )
    );
    app.effects();
    app.click("slip-quit");
    assert_eq!(slip(&mut app), None);
    assert!(app.effects().contains(&"Quit".to_owned()));
}

/// Keys that are cut off cannot be pressed.
#[gpui_kit::test]
fn the_longest_keys_have_room(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        "Ctrl+Alt+Shift+NumpadMultiply".clone_into(&mut config.shortcuts.region);
    });

    app.test.forget_tray();
    app.change(Desktop::close_requested);
    app.slip(|_| {});
    assert_eq!(
        spoken(&mut app),
        by_system(
            "ShareR keeps running. Its icon is in the menu bar. \
             Ctrl+Option+Shift+Numpad Multiply still captures.",
            "ShareR keeps running. Its icon is in the tray. \
             Ctrl+Alt+Shift+Numpad Multiply still captures."
        )
    );

    // The line breaks and is never cut off, so it only must not run into the button.
    let keys = app.find("slip-more").bounds();
    let button = app.find("slip-quit").bounds();

    assert!(
        keys.bottom() + px(4.) <= button.top(),
        "{keys:?}, {button:?}"
    );
}

/// A setup that was opened again stops the shortcuts as the first one does.
#[gpui_kit::test]
fn a_window_that_is_closed_during_another_setup_says_how_to_go_on(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.test.forget_tray();
    app.change(Desktop::close_requested);
    // A window with an open setup is only hidden, but here it closes.
    app.slip(Desktop::restart_setup);
    assert_eq!(
        spoken(&mut app),
        "ShareR keeps running. Finish or cancel the setup to capture."
    );
    assert_eq!(app.find("slip-setup").label(), Some("Continue setup"));

    app.click("slip-setup");
    assert!(app.state(|state| state.wizard.visible));
}

/// Before the setup is finished no shortcut captures anything, and nobody may believe that one does.
#[gpui_kit::test]
fn a_window_that_is_closed_during_the_setup_says_how_to_go_on(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| config.behavior.onboarding_complete = false);

    app.test.forget_tray();

    for _ in 0..2 {
        app.change(Desktop::close_requested);
        app.slip(|_| {});
        assert_eq!(slip(&mut app), Some(Slip::StillRunning));
        assert_eq!(
            spoken(&mut app),
            "ShareR keeps running. Finish the setup to capture."
        );
        assert_eq!(app.find("slip-setup").label(), Some("Continue setup"));
        assert!(app.offers("slip-quit"));
        app.effects();

        app.click("slip-setup");
        assert_eq!(slip(&mut app), None);
        assert!(app.effects().contains(&"ShowWindow".to_owned()));
        assert!(app.state(|state| state.wizard.visible));
        app.open_again();
    }
}

fn spoken(app: &mut TestApp<'_>) -> String {
    app.find("slip-body").label().unwrap().to_owned()
}

/// An upload can fail long after it was started, when nobody looks at the screen.
#[gpui_kit::test]
fn a_failed_upload_stays_until_somebody_has_seen_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
    });

    app.slip(|desktop| {
        finish(desktop, "", |capture| {
            capture.upload_failure = Some(Failure::new(FailureStage::Upload, "no connection"));
        });
    });
    app.wait(A_WHILE + A_WHILE + A_WHILE);
    assert_eq!(slip(&mut app), Some(Slip::Failure));
    assert_eq!(
        spoken(&mut app),
        format!("Upload failed. No connection. Your file is safe on this {COMPUTER}.")
    );
    assert_eq!(app.find("slip-retry").label(), Some("Try again"));
    assert!(!app.shows("slip-remedy"));
    assert!(!app.effects().contains(&"ShowWindow".to_owned()));

    app.click("slip-body");
    assert_eq!(slip(&mut app), None);
    assert_eq!(app.state(|state| state.page), Page::Capture);
    assert!(app.effects().contains(&"ShowWindow".to_owned()));
}

/// Nobody may believe that a file is there when it is not.
#[gpui_kit::test]
fn a_failed_upload_without_a_file_gives_no_comfort(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        finish(desktop, "", |capture| {
            capture.entry.local_path.clear();
            capture.upload_failure = Some(Failure::new(FailureStage::Upload, "no connection"));
        });
    });
    assert_eq!(spoken(&mut app), "Upload failed. No connection.");
}

/// The picture is safe in another folder, and only the setting has to be put right.
#[gpui_kit::test]
fn a_refused_folder_leads_to_its_setting(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        finish(desktop, "", |capture| {
            capture.refused_folder = Some(RefusedFolder {
                path: "/media/full".to_owned(),
                reason: "no space left on the drive".to_owned(),
            });
        });
    });
    assert_eq!(slip(&mut app), Some(Slip::Failure));

    let words = spoken(&mut app);

    assert!(
        words.starts_with("Not saved in /media/full. No space left on the drive. Saved in "),
        "{words}"
    );
    assert_eq!(
        app.find("slip-remedy").label(),
        Some("Change folder\u{2026}")
    );
    app.click("slip-remedy");
    assert_eq!(slip(&mut app), None);
    assert!(app.effects().contains(&"ShowWindow".to_owned()));

    app.open_again();
    assert_eq!(app.state(|state| state.page), Page::Settings);
    assert!(app.is_focused("folder"));
}

/// Another attempt would end like the last one.
#[gpui_kit::test]
fn a_refused_key_leads_to_the_key(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Custom;
        "https://files.example/upload".clone_into(&mut config.uploader_url);
        "X-Token".clone_into(&mut config.upload_header_name);
        "old".clone_into(&mut config.upload_header_value);
    });

    app.slip(|desktop| {
        finish(desktop, "", |capture| {
            capture.upload_failure = Some(Failure::new(FailureStage::UploadKey, "wrong key"));
        });
    });
    assert!(!app.shows("slip-retry"));
    assert_eq!(
        app.find("slip-remedy").label(),
        Some("Check the key\u{2026}")
    );
    app.click("slip-remedy");
    app.open_again();
    assert_eq!(app.find("header-value").focused(), Some(true));
}

/// Nobody can ever delete the upload without this link.
#[gpui_kit::test]
fn a_deletion_link_that_was_not_recorded_can_be_copied(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        finish(desktop, LINK, |capture| {
            capture.entry.delete_url = "https://files.example/delete".to_owned();
            capture.history_warning = Some("Could not write the history: disk full".to_owned());
        });
    });
    assert_eq!(slip(&mut app), Some(Slip::Failure));
    assert_eq!(app.find("slip-copy").label(), Some("Copy deletion link"));
    assert!(!spoken(&mut app).contains("https://"));

    // The page says it as well, until something else is on it.
    app.open_again();
    let note = app.find(("result-problem", 1_usize));
    let hint = note.label().unwrap();

    assert!(hint.starts_with(words::DELETION_LINK_AT_RISK), "{hint}");
}

/// The link is there. Only the clipboard was in use by another program.
#[gpui_kit::test]
fn a_link_that_was_not_copied_can_be_copied_from_the_slip(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.slip(|desktop| {
        finish(desktop, LINK, |capture| {
            capture.clipboard_warning =
                Some("Could not copy the link: another program uses the clipboard".to_owned());
        });
    });
    assert_eq!(slip(&mut app), Some(Slip::Failure));
    assert_eq!(app.find("slip-copy").label(), Some("Copy link"));
    assert_eq!(
        spoken(&mut app),
        "Could not copy the link. Another program uses the clipboard."
    );
}

/// The Capture page has its own line for it, and it leaves together with the reason.
#[gpui_kit::test]
fn the_capture_page_does_not_call_a_refusal_a_failure(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop.state.work = uploading();
        desktop.run(TrayAction::Region);
    });
    assert!(app.says("Wait until the upload is finished"));
    assert!(!app.says("Something went wrong"));
    assert_eq!(
        app.state(|state| state.window),
        WindowPresence::Shown,
        "the window tells it"
    );

    app.change(|desktop| {
        desktop.handle(
            DesktopEvent::Job(JobResult::Error {
                failure: Failure::new(FailureStage::UploadCancelled, "Upload canceled"),
                payload: None,
            }),
            Instant::now(),
        );
    });
    assert!(!app.says("Wait until the upload is finished"));
}
