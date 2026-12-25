//! What the page says while there is nothing to list.

use std::time::Duration;

use gpui_kit::{TestAppContext, test::TestWindowExt as _};
use sharer::clipboard::stand_in;

use super::{
    super::harness::{SEARCH, TestApp},
    NOON, at, is_selected, many, open, saved,
};
use crate::{
    app::{
        desktop::Desktop,
        state::{HistoryLoad, NoticeArea, Page},
    },
    ui::theme::layout,
};

/// Longer than the page waits before it says that it is loading.
const PATIENCE: Duration = Duration::from_millis(320);

fn check(desktop: &mut Desktop) {
    desktop.state.history.rows.clear();
    desktop.state.history.load = HistoryLoad::Checking;
}

#[gpui_kit::test]
fn an_empty_history_leads_to_the_first_capture(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    open(&mut app, &[]);

    assert!(app.shows("history-empty"));
    assert!(!app.shows("filter-all"), "there is nothing to filter");

    app.click("go-to-capture");
    assert_eq!(app.state(|state| state.page), Page::Capture);
}

#[gpui_kit::test]
fn an_empty_history_promises_a_copy_only_where_one_is_kept(cx: &mut TestAppContext) {
    for (is_kept, says) in [
        (true, "Every capture is saved here first"),
        (false, "saved here only if an upload fails"),
    ] {
        let mut app = TestApp::open_with(cx, |config| {
            config.behavior.auto_upload_captures = true;
            config.behavior.save_captures = is_kept;
        });

        open(&mut app, &[]);

        let told = app.find("where-captures-go");

        assert!(told.label().is_some_and(|told| told.contains(says)));
    }
}

#[gpui_kit::test]
fn a_search_without_a_match_can_be_given_up(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);

    app.press(SEARCH);
    app.write("nothing like this");
    app.click("filter-uploaded");
    app.answer_history();

    assert!(app.shows("history-no-match"));
    assert!(app.says("0 matches"));
    assert!(!app.shows("record-name"), "there is nothing to describe");

    app.click("clear-search");
    app.answer_history();
    assert!(app.shows(at("history-row", ids[0])));
    assert_eq!(app.find("history-count").label(), Some("2 entries"));
}

#[gpui_kit::test]
fn old_rows_stay_until_the_new_ones_are_there(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);

    app.change(check);
    assert!(app.shows(at("history-row", ids[0])));
    assert!(!app.shows("history-progress"), "most answers come at once");

    app.wait(PATIENCE);
    assert!(app.shows(at("history-row", ids[0])));
    assert!(app.shows("history-progress"));
    assert_eq!(
        app.find("history-progress").label(),
        Some("Checking history. You can change the search, or cancel it.")
    );

    app.click("cancel-search");
    assert!(app.shows("history-cancelled"));
    assert!(!app.shows(at("history-row", ids[0])));
}

#[gpui_kit::test]
fn a_press_on_the_progress_does_not_choose_the_row_below_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 30);
    let ids = open(&mut app, &records);
    let newest = ids[29];

    app.change(check);
    app.wait(PATIENCE);

    let sheet = app.find("history-progress").bounds();
    let is_covered = |id: &i64| {
        app.with(|window, _| {
            window
                .try_find(at("history-row", *id))
                .is_some_and(|row| row.bounds().contains(&sheet.center()))
        })
    };

    assert!(ids.iter().any(is_covered), "a row lies below it");
    app.click("history-progress");
    assert!(is_selected(&mut app, newest));
}

#[gpui_kit::test]
fn other_pages_are_offered_again_when_this_one_is_there(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 60);

    open(&mut app, &records);

    for (query, page) in [("", Some("Page 1 of 3")), ("capture", None)] {
        app.change(check);
        app.change(|desktop| desktop.state.history.query = query.to_owned());
        assert!(
            app.offers("history-next"),
            "most answers come at once, and a button that blinks is worse"
        );

        app.wait(PATIENCE);
        assert!(!app.offers("history-next"));
        assert!(!app.shows("history-total"));
        // The number of the last search is not that of the next one.
        assert_eq!(app.find("history-page").label(), page);

        app.change(Desktop::retry_history);
        app.answer_history();
        assert!(app.offers("history-next"));
        assert!(app.shows("history-total"));
    }
}

#[gpui_kit::test]
fn a_cancelled_search_names_no_total_and_can_be_repeated(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);

    // The first page takes long: there is nothing to show meanwhile.
    app.test.archive(&records);
    app.change(Desktop::retry_history);
    app.answer_history();
    app.change(check);
    app.change(|desktop| desktop.show_page(Page::History));
    assert!(app.shows("history-blank"));

    app.wait(PATIENCE);
    assert!(app.shows("history-checking"));

    app.click("cancel-search");
    assert_eq!(
        app.find("history-cancelled").label(),
        Some("Search canceled. Try again, or change the search.")
    );
    assert_eq!(app.state(|state| state.history.total), 2);
    assert!(
        !app.says("2 entries"),
        "the number is that of the last search"
    );

    app.click("retry-search");
    app.answer_history();
    assert!(!app.shows("history-cancelled"));
    assert!(app.says("2 entries"));
}

#[gpui_kit::test]
fn a_failed_search_can_be_repeated(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];
    let ids = open(&mut app, &records);

    app.change(|desktop| {
        desktop.state.history.rows.clear();
        desktop.state.history.load = HistoryLoad::Failed;
        desktop.state.history.failure = "database disk image is malformed".to_owned();
    });

    let label = app.find("history-failed").label().map(ToOwned::to_owned);

    assert_eq!(
        label.as_deref(),
        Some(
            "Could not load history. The history could not be read, but nothing was deleted. Try \
             again, or restart ShareR."
        )
    );
    assert!(!app.says("database disk image is malformed"));
    assert_eq!(app.messages(), 0);

    // It helps whoever reads a report about it.
    app.click("copy-failure");
    assert_eq!(
        stand_in::read().as_deref(),
        Some("database disk image is malformed")
    );

    app.click("retry-search");
    app.answer_history();
    assert!(app.shows(at("history-row", ids[0])));
}

#[gpui_kit::test]
fn a_failed_action_is_told_beside_the_list(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    open(&mut app, &[]);
    app.change(|desktop| {
        desktop.notify(NoticeArea::History, "Could not open the file", true);
    });

    assert_eq!(app.messages(), 1);
}

#[gpui_kit::test]
fn a_message_stays_above_whatever_lies_at_the_lower_edge(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 40);

    open(&mut app, &records);

    app.change(|desktop| {
        desktop.notify(NoticeArea::History, "Could not open the file", true);
    });

    let free = |app: &mut TestApp<'_>, id: &'static str| {
        let edge = app.find("notice-message").bounds().bottom();

        app.find(id).bounds().top() - edge
    };

    assert!(free(&mut app, "history-next") >= layout::MESSAGE);

    app.change(check);
    app.wait(PATIENCE);
    assert!(free(&mut app, "history-progress") >= layout::MESSAGE);

    app.resize((640., 460.));
    assert!(free(&mut app, "record-bar") >= layout::MESSAGE);
}

#[gpui_kit::test]
fn tab_does_not_stop_where_nothing_can_be_done(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    open(&mut app, &[]);
    assert!(app.shows("history-empty"));

    let mut places = Vec::new();

    for _ in 0..12 {
        app.press("tab");
        places.push(app.focused());
    }

    assert!(
        places.iter().all(|place| !place.is_empty()),
        "every stop is a control: {places:?}"
    );
}
