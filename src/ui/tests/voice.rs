//! What a screen reader says by itself while the focus stays where it is.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{TestAppContext, test::TestWindowExt as _};
use sharer::{
    history::{HistoryEntry, HistoryFilter},
    presentation::{COMPUTER, by_system},
    upload::{UploadPayload, UploaderKind},
};

use super::harness::{LINK, TestApp, plain_shortcuts, recording, uploading};
use crate::{
    app::{
        desktop::{Desktop, DesktopEvent},
        job::{FailureStage, JobResult},
        shell::{
            self,
            testing::{finish_canceled_upload, finish_capture},
        },
        state::{
            Copied, DeadShortcut, Failure, NoticeArea, Page, ShortcutSlot, Status, Tone,
            UploadWork, Work,
        },
    },
    ui::{tell_of_recording, voice},
};

/// Longer than the first words of a new window take.
const INTRODUCTION: Duration = Duration::from_secs(1);
/// Longer than news wait for the focus.
const FOCUS_SETTLES: Duration = Duration::from_millis(250);

/// A window that has been introduced.
fn listening(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
        plain_shortcuts(config);
    });

    app.wait(INTRODUCTION);
    assert_eq!(said(&mut app), None);
    app
}

/// What was said last, after the pause before it.
fn said(app: &mut TestApp<'_>) -> Option<(String, bool)> {
    app.wait(FOCUS_SETTLES);
    just_said(app)
}

fn just_said(app: &mut TestApp<'_>) -> Option<(String, bool)> {
    app.with(|_, cx| voice::last(cx).map(|(words, is_urgent)| (words.into(), is_urgent)))
}

/// Said when nothing else is being read.
#[track_caller]
fn politely(app: &mut TestApp<'_>, words: &str) {
    assert_eq!(said(app), Some((words.to_owned(), false)));
}

/// Said at once.
#[track_caller]
fn urgently(app: &mut TestApp<'_>, words: &str) {
    assert_eq!(said(app), Some((words.to_owned(), true)));
}

fn work(app: &mut TestApp<'_>, work: Work) {
    app.change(|desktop| desktop.state.work = work);
}

#[gpui_kit::test]
fn the_steps_of_an_upload_are_told_and_not_its_percents(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    work(&mut app, uploading());
    politely(&mut app, "Uploading to Litterbox");

    work(
        &mut app,
        Work::Uploading(UploadWork {
            progress: 0.9,
            ..UploadWork::default()
        }),
    );
    politely(&mut app, "Uploading to Litterbox");

    work(
        &mut app,
        Work::Uploading(UploadWork {
            progress: 1.,
            transferred: Some(Instant::now()),
            ..UploadWork::default()
        }),
    );
    politely(&mut app, "Sent. Waiting for Litterbox.");

    app.change(|desktop| finish_capture(desktop, Some(Copied::Link), LINK));

    politely(
        &mut app,
        "Public link. No known expiration. region.png. Link copied",
    );
}

/// Afterwards nothing else says how it ends.
#[gpui_kit::test]
fn a_recording_tells_what_stops_it(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    work(&mut app, recording());
    politely(&mut app, "Recording. Ctrl+Shift+F9 stops it.");

    // Another program has the keys.
    work(&mut app, Work::Idle);
    app.change(|desktop| {
        let dead = &mut desktop.state.settings.dead_shortcuts;

        dead.insert(ShortcutSlot::Recording, DeadShortcut::Taken);
    });
    app.wait(FOCUS_SETTLES);
    work(&mut app, recording());
    politely(
        &mut app,
        by_system(
            "Recording. Stop it in ShareR or from the menu bar.",
            "Recording. Stop it in ShareR or from the tray.",
        ),
    );

    // Not every desktop has one.
    work(&mut app, Work::Idle);
    app.change(|desktop| desktop.state.tray_available = false);
    work(&mut app, recording());
    politely(&mut app, "Recording. Stop it in ShareR.");
}

/// On X11 the window is away while the whole display is recorded, and nobody sees that it runs.
#[gpui_kit::test]
fn the_hidden_window_tells_that_a_recording_runs(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.change(|desktop| {
        desktop.window_hidden();
        desktop.state.work = recording();
    });
    assert_eq!(said(&mut app), None);

    app.with(tell_of_recording);
    assert!(app.tells_screen_reader("Recording. Ctrl+Shift+F9 stops it."));
    politely(&mut app, "Recording. Ctrl+Shift+F9 stops it.");

    // The window says how it ends, and nothing twice.
    app.change(|desktop| {
        desktop.window_shown();
        finish_capture(desktop, None, "");
    });
    politely(&mut app, &format!("Saved on this {COMPUTER}. region.png"));
}

#[gpui_kit::test]
fn every_saved_capture_is_told(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.change(|desktop| finish_capture(desktop, Some(Copied::Image), ""));
    politely(
        &mut app,
        &format!("Saved on this {COMPUTER}. region.png. Image copied"),
    );

    // A second one has the same words, and they are news again.
    app.change(|desktop| {
        finish_capture(desktop, Some(Copied::Image), "");
        desktop.state.latest.receipt.local_path = "other.png".to_owned();
    });
    politely(
        &mut app,
        &format!("Saved on this {COMPUTER}. other.png. Image copied"),
    );
}

#[gpui_kit::test]
fn failures_and_refusals_interrupt(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.change(|desktop| {
        desktop.tell(Status::new(
            Tone::Failure,
            "Folder not opened",
            "the disk is gone",
        ));
    });
    urgently(&mut app, "Folder not opened. The disk is gone.");

    app.change(|desktop| {
        desktop.notify(
            NoticeArea::History,
            "Could not delete the file: it is in use",
            true,
        );
    });
    urgently(&mut app, "Could not delete the file. It is in use.");
}

#[gpui_kit::test]
fn a_search_tells_what_it_has_found(cx: &mut TestAppContext) {
    let mut app = listening(cx);
    let records = ["red.png", "green.png", "greener.png"]
        .map(|name| HistoryEntry::local(name.to_owned(), 2048, name.as_ref()));

    app.test.archive(&records);
    app.change(Desktop::retry_history);
    app.answer_history();
    assert_eq!(said(&mut app), None);
    app.change(|desktop| desktop.show_page(Page::History));
    politely(&mut app, "3 entries");

    for (query, words) in [
        ("green", "2 matches"),
        ("blue", "No matches"),
        // The answer to an emptied field is the whole list.
        ("", "3 entries"),
    ] {
        app.change(|desktop| desktop.search_history(query.to_owned(), HistoryFilter::default()));
        assert!(just_said(&mut app).is_none_or(|(before, _)| before != words));
        app.answer_history();
        politely(&mut app, words);
    }
}

#[gpui_kit::test]
fn the_draft_tells_its_changes_and_its_keys(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.change(|desktop| desktop.show_page(Page::Settings));
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.privacy.remove_exif = !draft.privacy.remove_exif);
    });
    politely(&mut app, "1 unsaved change");

    app.click("shortcut-region");
    politely(
        &mut app,
        by_system(
            "Press the new keys. Delete removes the shortcut, Esc keeps the old one.",
            "Press the new keys. Backspace removes the shortcut, Esc keeps the old one.",
        ),
    );
    app.press("a");

    let (_, is_urgent) = said(&mut app).unwrap();

    assert!(is_urgent);
}

#[gpui_kit::test]
fn a_new_window_repeats_nothing_but_what_needs_attention(cx: &mut TestAppContext) {
    let mut app = listening(cx);
    let failed: fn(&mut Desktop) = |desktop| {
        desktop.tell(Status::new(Tone::Failure, "Recording failed", ""));
    };

    app.change(|desktop| finish_capture(desktop, Some(Copied::Image), ""));
    app.reopen();
    app.wait(INTRODUCTION);
    assert_eq!(said(&mut app), None);

    app.change(failed);
    urgently(&mut app, "Recording failed");
    app.reopen();
    app.wait(INTRODUCTION);
    assert_eq!(said(&mut app), None);

    // It has happened while the window was closed.
    app.close();
    app.cx.update(|cx| shell::act(cx, failed));
    app.open_again();
    assert_eq!(said(&mut app), None);
    app.wait(INTRODUCTION);
    urgently(&mut app, "Recording failed");
}

/// A capture takes the window away, and its result comes with the window.
#[gpui_kit::test]
fn the_result_of_a_capture_waits_for_the_window(cx: &mut TestAppContext) {
    let mut app = listening(cx);
    let result = format!("Saved on this {COMPUTER}. region.png. Image copied");

    // On most desktops it is the same window.
    app.change(Desktop::window_hidden);
    app.change(|desktop| finish_capture(desktop, Some(Copied::Image), ""));
    assert_eq!(said(&mut app), None);
    app.change(Desktop::window_shown);
    politely(&mut app, &result);

    // Elsewhere it is a new one.
    app.hide_during(|desktop| finish_capture(desktop, Some(Copied::Image), ""));
    assert_eq!(said(&mut app), None);
    app.wait(INTRODUCTION);
    politely(&mut app, &result);
}

/// The capture was saved before, so its place alone would be no answer.
#[gpui_kit::test]
fn a_canceled_upload_is_confirmed(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    // An upload of its own.
    app.upload_clipboard();
    app.fail(FailureStage::UploadCancelled, "upload canceled");
    politely(&mut app, "Upload canceled");

    // One that belongs to the capture.
    app.change(finish_canceled_upload);
    politely(
        &mut app,
        &format!("Upload canceled. Saved on this {COMPUTER}. region.png"),
    );
}

/// Nothing is wrong. Somebody only has to look at the picture and press once more.
#[gpui_kit::test]
fn a_file_that_has_changed_is_told_calmly(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.show_saved_capture();
    app.change(|desktop| desktop.state.work = uploading());
    app.fail(FailureStage::Changed, "");
    assert_eq!(
        app.find("failed-action").label(),
        Some("The file has changed since it was shown. Upload sends it as it is now.")
    );
    politely(
        &mut app,
        "The file has changed since it was shown. Upload sends it as it is now.",
    );
    assert!(app.offers("upload-result"));

    // Elsewhere it lies over the page.
    app.change(|desktop| desktop.show_page(Page::History));
    app.fail(FailureStage::Changed, "");
    assert!(app.shows("notice-message"));
}

/// What stands on the page again is not news, and sounds as if it was about the question.
#[gpui_kit::test]
fn a_question_is_not_preceded_by_an_old_result(cx: &mut TestAppContext) {
    let mut app = listening(cx);
    let ask = |app: &mut TestApp<'_>| {
        // The dialog reads itself.
        let told = just_said(app);

        app.click("upload-clipboard");
        app.change(|desktop| {
            let text = UploadPayload::from_bytes(
                b"Meeting notes".to_vec(),
                "clipboard.txt".to_owned(),
                "text/plain; charset=utf-8".to_owned(),
            );

            desktop.handle(
                DesktopEvent::Job(JobResult::Error {
                    failure: Failure::new(FailureStage::Unseen, "a text"),
                    payload: Some(Box::new(text)),
                }),
                Instant::now(),
            );
        });
        assert!(app.shows("confirmation-cancel"));
        assert_eq!(said(app), told);
        app.click("confirmation-cancel");
        assert_eq!(said(app), told);
    };

    // Only the sentence about where captures stay is there.
    ask(&mut app);

    app.change(|desktop| finish_capture(desktop, None, LINK));
    politely(&mut app, "Public link. No known expiration. region.png");
    ask(&mut app);

    app.upload_clipboard();
    app.fail(FailureStage::Upload, "the host does not answer");

    let (words, is_urgent) = said(&mut app).unwrap();

    assert!(is_urgent, "{words}");
    ask(&mut app);
}

/// A screen reader stops speaking when the focus moves, so it gets the words afterwards.
#[gpui_kit::test]
fn news_come_after_the_focus_has_moved(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.change(|desktop| {
        desktop.show_page(Page::Settings);
        desktop.tell(Status::new(Tone::Failure, "Folder not opened", ""));
    });
    assert_eq!(app.focused_name().as_deref(), Some("Settings, General"));
    assert_eq!(just_said(&mut app), None);
    urgently(&mut app, "Folder not opened");
}

/// Both in one piece would make it read something else in the page, or nothing.
#[gpui_kit::test]
fn the_focus_comes_after_the_page(cx: &mut TestAppContext) {
    let mut app = listening(cx);
    let first_frame = Rc::new(Cell::new(None));

    app.with(|window, cx| {
        let seen = Rc::clone(&first_frame);

        shell::act(cx, |desktop| desktop.show_page(Page::Settings));
        // The window hears of the page first, and draws it after that.
        window.defer(cx, move |window, cx| {
            window.defer(cx, move |window, cx| {
                window.render_frame(cx);

                let tree = window.debug_a11y_tree_json().unwrap_or_default();

                seen.set(Some((
                    tree.contains("Settings, General"),
                    window.focused(cx).is_some(),
                )));
            });
        });
    });

    assert_eq!(first_frame.get(), Some((true, false)));
    assert_eq!(app.focused_name().as_deref(), Some("Settings, General"));
}
