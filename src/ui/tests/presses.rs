//! One press does one thing, and it is what the control under the pointer says.

use std::time::Duration;

use gpui_kit::{ElementId, Pixels, Point, TestAppContext, test::TestQueryExt as _};
use sharer::{history::HistoryEntry, upload::UploaderKind};

use super::{capture::refuse_capture, harness::TestApp, setup::click};
use crate::app::{
    desktop::Desktop,
    job::FailureStage,
    shell::testing::finish_record,
    state::{HistoryLoad, Page, SettingsSection, Work},
};

fn place(app: &mut TestApp<'_>, id: impl Into<ElementId>) -> Point<Pixels> {
    app.find(id).bounds().center()
}

fn press(app: &mut TestApp<'_>, place: Point<Pixels>, click_count: usize) {
    app.with(|window, cx| click(window, place, click_count, cx));
    app.settle();
}

/// A list with records, the newest first.
fn history(app: &mut TestApp<'_>, count: i64) -> Vec<i64> {
    let records: Vec<_> = (0..count)
        .map(|index| {
            let name = format!("capture-{index}.png");

            HistoryEntry {
                created_at: 1_700_000_000 - index * 60,
                ..HistoryEntry::local(name.clone(), 2048, &app.test.file(&name))
            }
        })
        .collect();
    let ids = app.test.archive(&records);

    app.change(Desktop::retry_history);
    app.answer_history();
    app.change(|desktop| desktop.show_page(Page::History));
    ids
}

fn of(kind: &'static str, id: i64) -> ElementId {
    (kind, id.unsigned_abs()).into()
}

#[gpui_kit::test]
fn a_double_click_in_a_menu_does_not_answer_its_question(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = history(&mut app, 3);

    app.click(of("history-more", ids[0]));

    let entry = (0..20_usize)
        .rev()
        .find(|place| app.shows(("menu-entry", *place)))
        .unwrap_or_default();
    let entry = place(&mut app, ("menu-entry", entry));

    press(&mut app, entry, 1);

    let answer = place(&mut app, "confirmation-accept");

    press(&mut app, answer, 2);
    assert!(
        app.state(|state| state.confirmation.is_some()),
        "nobody has read it"
    );

    press(&mut app, answer, 1);
    assert!(app.state(|state| state.confirmation.is_none()));
}

/// The capture without a file and the unsaved settings each have a question of their own.
#[gpui_kit::test]
fn a_double_click_answers_only_one_of_two_questions(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    refuse_capture(&mut app);
    app.change(|desktop| {
        desktop.show_page(Page::Settings);
        desktop.edit_settings(|draft| draft.privacy.remove_exif ^= true);
    });
    app.change(Desktop::quit_requested);
    assert!(app.says("Quit without this capture?"));

    let first = place(&mut app, "confirmation-accept");

    press(&mut app, first, 1);
    assert!(app.says("Save your changes before you quit?"));

    let second = place(&mut app, "confirmation-accept");

    press(&mut app, second, 2);
    assert!(
        app.state(|state| state.settings.dirty),
        "nobody has read it"
    );
}

#[gpui_kit::test]
fn a_double_click_on_a_link_that_ends_does_not_upload(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();

    let link = place(&mut app, "open-link");

    press(&mut app, link, 1);
    app.change(|desktop| desktop.state.latest.receipt.link_ends_at = Some(1));
    press(&mut app, link, 2);
    assert!(app.offers("upload-result"));
    assert!(app.test.jobs.try_recv().is_err());
}

/// Let every link in the list end, as time does it.
fn end_links(app: &mut TestApp<'_>) {
    app.change(|desktop| {
        for row in &mut desktop.state.history.rows {
            row.link_ends_at = Some(1);
        }
    });
}

#[gpui_kit::test]
fn a_double_click_on_a_link_in_the_list_does_not_upload(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = history(&mut app, 3);

    app.test
        .publish(ids[0], "https://files.example/capture-0.png");
    app.change(Desktop::retry_history);
    app.answer_history();
    app.click(of("history-row", ids[0]));

    // Somebody goes on pressing, and one press counts because it comes late.
    for pause in [Duration::ZERO, Duration::from_secs(1)] {
        app.change(|desktop| desktop.state.history.rows[0].link_ends_at = None);

        let link = place(&mut app, "open-link");

        press(&mut app, link, 1);
        app.wait(pause);
        press(&mut app, link, 2);
        end_links(&mut app);

        let upload = place(&mut app, "upload-result");

        assert_eq!(upload, link, "it comes up under the pointer");
        press(&mut app, upload, 3);
        assert!(app.test.jobs.try_recv().is_err(), "after {pause:?}");
    }

    app.wait(Duration::from_secs(1));

    let upload = place(&mut app, "upload-result");

    press(&mut app, upload, 1);
    assert!(app.test.jobs.try_recv().is_ok(), "a new press means it");
}

/// The first press has found another picture than the one on the page.
#[gpui_kit::test]
fn a_double_click_does_not_upload_a_file_that_has_just_changed(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    double_click_on_changed_file(&mut app, "upload-result");
}

/// The slip stays there until the window has come.
#[gpui_kit::test]
fn a_double_click_on_the_slip_does_not_upload_a_file_that_has_just_changed(
    cx: &mut TestAppContext,
) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
    });
    let name = "capture.png";
    let entry = HistoryEntry::local(name.to_owned(), 3, &app.test.file(name));

    app.slip(|desktop| finish_record(desktop, entry, None));
    double_click_on_changed_file(&mut app, "slip-upload");
}

fn double_click_on_changed_file(app: &mut TestApp<'_>, button: &'static str) {
    let upload = place(app, button);

    press(app, upload, 1);
    assert!(app.test.jobs.try_recv().is_ok());
    app.fail(FailureStage::Changed, "");
    assert_eq!(place(app, button), upload, "it is still under the pointer");
    press(app, upload, 2);
    assert!(app.test.jobs.try_recv().is_err(), "nobody has seen it");
    app.wait(Duration::from_secs(1));
    press(app, upload, 1);
    assert!(app.test.jobs.try_recv().is_ok(), "a new press means it");
}

#[gpui_kit::test]
fn a_double_click_on_a_recent_capture_only_shows_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = history(&mut app, 3);

    app.change(|desktop| desktop.show_page(Page::Capture));

    let row = place(&mut app, of("recent", ids[2]));

    press(&mut app, row, 1);

    while app.test.jobs.try_recv().is_ok() {}

    let upload = place(&mut app, "upload-result");

    press(&mut app, upload, 2);
    assert!(app.test.jobs.try_recv().is_err(), "nobody wanted a link");
}

/// Whoever goes on pressing after a wrong upload has begun wants it to stop.
#[gpui_kit::test]
fn a_button_that_has_just_come_up_can_be_pressed_after_a_moment(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = history(&mut app, 3);

    app.change(|desktop| desktop.show_page(Page::Capture));
    app.click(of("recent", ids[2]));

    let upload = place(&mut app, "upload-result");

    press(&mut app, upload, 1);

    let cancel = place(&mut app, "cancel-upload");

    for click_count in [2, 3] {
        press(&mut app, cancel, click_count);
        assert!(app.offers("cancel-upload"), "press {click_count}");
    }

    app.wait(Duration::from_secs(1));
    press(&mut app, cancel, 4);
    assert!(!app.offers("cancel-upload"));

    // The next one would begin the same upload once more.
    app.change(|desktop| desktop.state.work = Work::Idle);
    app.wait(Duration::from_secs(1));

    while app.test.jobs.try_recv().is_ok() {}

    press(&mut app, upload, 5);
    assert!(app.test.jobs.try_recv().is_err());
}

#[gpui_kit::test]
fn a_double_click_on_a_button_of_a_row_does_not_open_the_row(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = history(&mut app, 3);
    let copy = place(&mut app, of("history-copy", ids[1]));

    press(&mut app, copy, 1);
    press(&mut app, copy, 2);
    assert_eq!(app.state(|state| state.page), Page::History);
    assert_eq!(
        app.find(of("history-row", ids[1])).selected(),
        Some(true),
        "the button is about this row"
    );
}

#[gpui_kit::test]
fn whoever_cancels_a_check_presses_no_record_below_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = history(&mut app, 40);

    app.click(of("history-row", ids[0]));
    app.change(|desktop| desktop.state.history.load = HistoryLoad::Checking);
    app.wait(Duration::from_millis(320));
    app.click("cancel-search");
    app.change(Desktop::retry_history);
    app.answer_history();
    assert_eq!(
        app.find(of("history-row", ids[0])).selected(),
        Some(true),
        "the same record is chosen"
    );
}

/// The settings in a window that is too low for them, with a change that is not saved.
fn low_settings(app: &mut TestApp<'_>) {
    app.resize((860., 600.));
    app.change(|desktop| {
        desktop.show_page(Page::Settings);
        desktop.show_settings(SettingsSection::General);
    });
    app.change(|desktop| desktop.edit_settings(|draft| draft.privacy.remove_exif ^= true));
    assert!(app.shows("save-settings"));
}

/// Press a control as the toolkit does it for assistive technology: at its middle, in one go.
fn ask_for(app: &mut TestApp<'_>, place: Point<Pixels>) {
    press(app, place, 1);
    app.settle();
    app.settle();
}

#[gpui_kit::test]
fn what_is_out_of_view_can_be_pressed_through_accessibility(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    low_settings(&mut app);

    for control in ["show-notifications", "sound"] {
        let before = app.state(|state| format!("{:?}", state.settings.draft));
        let hidden = place(&mut app, control);

        ask_for(&mut app, hidden);
        assert!(app.state(|state| state.settings.dirty), "{control}: saved");
        assert_ne!(
            app.state(|state| format!("{:?}", state.settings.draft)),
            before,
            "{control}"
        );
    }
}

#[gpui_kit::test]
fn what_lies_over_the_hidden_part_can_still_be_pressed(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    low_settings(&mut app);

    let save = place(&mut app, "save-settings");

    ask_for(&mut app, save);
    assert!(app.state(|state| !state.settings.dirty), "saved");

    // Now there is something above the column as well.
    app.press("end");
    app.settle();

    let tab = app.with(|window, _| window.find_by_label("History").bounds().center());

    ask_for(&mut app, tab);
    assert_eq!(app.state(|state| state.page), Page::History);
}
