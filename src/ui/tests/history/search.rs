//! Searching, filtering, and ordering.

use std::time::Duration;

use chrono::Utc;
use gpui_kit::{TestAppContext, test::TestQueryExt as _};
use sharer::{
    config::HistoryView,
    history::{HistoryFilter, HistorySortColumn, SortDirection},
};

use super::{
    super::harness::{SEARCH, TestApp},
    DAY, NOON, at, is_selected, many, open, saved, shared,
};
use crate::app::{desktop::Desktop, state::Page};

/// Long enough for the pause after the last letter.
const PAUSE: Duration = Duration::from_millis(200);

fn query(app: &mut TestApp<'_>) -> String {
    app.state(|state| state.history.query.clone())
}

/// What can be read in the open menu or on the page.
fn reads(app: &mut TestApp<'_>, words: &str) -> bool {
    app.painted().iter().any(|text| text == words)
}

/// What stands in the search field, applied or not.
fn typed(app: &mut TestApp<'_>) -> String {
    app.with(|window, _| {
        window
            .elements()
            .iter()
            .find(|element| element.label() == Some("Search history") && element.value().is_some())
            .and_then(|element| element.value().map(ToOwned::to_owned))
            .unwrap_or_default()
    })
}

#[gpui_kit::test]
fn typed_text_is_applied_after_a_pause(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        saved(&app, "map.png", NOON + 60),
    ];
    let ids = open(&mut app, &records);

    app.press(SEARCH);
    app.write("cha");
    assert_eq!(query(&mut app), "", "nobody asks for half a word");

    app.wait(PAUSE);
    assert_eq!(query(&mut app), "cha");
    // The rows are still those of the whole archive, and nobody has matched anything yet.
    assert_eq!(app.find("history-count").label(), Some("2 entries"));

    app.answer_history();
    assert!(app.shows(at("history-row", ids[0])));
    assert!(!app.shows(at("history-row", ids[1])));
    assert!(is_selected(&mut app, ids[0]));
    assert_eq!(app.find("history-count").label(), Some("1 match"));
}

#[gpui_kit::test]
fn an_emptied_search_lists_everything_at_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];

    open(&mut app, &records);
    app.press(SEARCH);
    app.write("cha");
    app.wait(PAUSE);
    app.answer_history();

    for _ in 0..3 {
        app.press("backspace");
    }

    assert_eq!(query(&mut app), "", "nobody types on after that");
}

#[gpui_kit::test]
fn typed_text_survives_a_page_that_loads_again(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];

    open(&mut app, &records);
    app.press(SEARCH);
    app.write("map");

    // An upload has finished: the controller loads the page with the old search again.
    app.change(Desktop::retry_history);
    app.answer_history();
    assert_eq!(typed(&mut app), "map");

    app.wait(PAUSE);
    assert_eq!(query(&mut app), "map");
    assert_eq!(typed(&mut app), "map");
}

#[gpui_kit::test]
fn enter_and_filters_apply_the_text_at_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        shared(&app, "map.png", NOON + 60),
    ];
    let ids = open(&mut app, &records);

    app.press(SEARCH);
    app.write("png");
    app.press("enter");
    assert_eq!(query(&mut app), "png");

    app.answer_history();
    app.write(" ");
    app.click("filter-local");
    assert_eq!(
        app.state(|state| state.history.filter),
        HistoryFilter::LocalOnly
    );

    app.answer_history();
    assert!(app.shows(at("history-row", ids[0])));
    assert!(!app.shows(at("history-row", ids[1])));

    app.click("filter-uploaded");
    app.answer_history();
    assert!(app.shows(at("history-row", ids[1])));
    assert!(app.says("Not uploaded, 1"));
}

/// The words of the headings can be typed as well, so the menu only writes them.
#[gpui_kit::test]
fn a_period_is_a_search_and_can_be_taken_back(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let now = Utc::now().timestamp();
    let records = [saved(&app, "old.png", NOON), saved(&app, "new.png", now)];
    let ids = open(&mut app, &records);
    let choose = |app: &mut TestApp<'_>, period| {
        app.click("history-days");
        app.click_label(period);
        app.answer_history();
    };

    choose(&mut app, "This month");
    assert_eq!(typed(&mut app), "This month");
    assert!(!app.shows(at("history-row", ids[0])));
    assert!(app.shows(at("history-row", ids[1])));

    choose(&mut app, "Any time");
    assert_eq!(typed(&mut app), "");
    assert!(app.shows(at("history-row", ids[0])));

    // Whoever looks for a name does not lose it.
    app.press(SEARCH);
    app.write("old");
    choose(&mut app, "Any time");
    assert_eq!(typed(&mut app), "old");
}

#[gpui_kit::test]
fn escape_clears_the_field_and_then_leaves_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];
    let ids = open(&mut app, &records);

    app.press(SEARCH);
    app.write("chart");
    app.press("escape");
    assert_eq!(typed(&mut app), "");
    assert_ne!(app.find(at("history-row", ids[0])).focused(), Some(true));

    app.press("escape");
    assert_eq!(app.find(at("history-row", ids[0])).focused(), Some(true));
}

#[gpui_kit::test]
fn the_text_and_the_filter_survive_a_visit_to_another_page(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        saved(&app, "map.png", NOON + 60),
    ];

    open(&mut app, &records);
    app.press(SEARCH);
    app.write("chart");
    app.press("enter");
    app.answer_history();

    app.click_label("Settings");
    app.click_label("History");

    assert_eq!(typed(&mut app), "chart");
    assert_eq!(app.find("history-count").label(), Some("1 match"));
}

#[gpui_kit::test]
fn the_order_is_chosen_by_field_and_direction(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "b.png", NOON), saved(&app, "a.png", NOON - DAY)];
    let ids = open(&mut app, &records);
    let sort = |app: &mut TestApp<'_>| {
        app.state(|state| (state.history.sort.column, state.history.sort.direction))
    };
    let first = |app: &mut TestApp<'_>| app.state(|state| state.history.rows[0].token.entry_id);

    assert_eq!(
        sort(&mut app),
        (HistorySortColumn::CreatedAt, SortDirection::Descending)
    );

    app.click("history-sort");
    app.click_label("Name");
    app.answer_history();
    assert_eq!(
        sort(&mut app),
        (HistorySortColumn::Filename, SortDirection::Ascending)
    );
    assert_eq!(first(&mut app), ids[1]);

    app.click("history-sort");
    app.click_label("Z to A");
    app.answer_history();
    assert_eq!(first(&mut app), ids[0]);

    // The same field again changes nothing.
    app.click("history-sort");
    app.click_label("Name");
    assert!(app.state(|state| state.history.is_loaded()));
    assert_eq!(first(&mut app), ids[0]);
}

#[gpui_kit::test]
fn the_directions_are_named_after_what_comes_first(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 27);

    open(&mut app, &records);

    for (field, first, second) in [
        ("Name", "A to Z", "Z to A"),
        ("Size", "Largest first", "Smallest first"),
        (
            "Link expiration",
            "Expires soonest first",
            "Expires latest first",
        ),
        ("Date", "Newest first", "Oldest first"),
    ] {
        app.click("history-sort");
        app.click_label(field);
        app.answer_history();
        app.click("history-sort");
        assert!(app.says(first), "{field}: {first}");
        assert!(app.says(second), "{field}: {second}");
        app.press("escape");
    }

    // The way to the other pages keeps its sense.
    assert_eq!(app.find("history-next").label(), Some("Older"));
    app.click("history-sort");
    app.click_label("Oldest first");
    app.answer_history();
    assert_eq!(app.find("history-next").label(), Some("Newer"));
    assert_eq!(app.find("history-previous").label(), Some("Older"));
    assert_eq!(
        app.find("history-previous").description(),
        None,
        "nothing comes up below a pointer that has just turned to the last page"
    );
}

#[gpui_kit::test]
fn numbers_of_the_last_search_do_not_stand_beside_the_next_one(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 27);

    open(&mut app, &records);
    assert!(app.says("Not uploaded, 27"));

    app.press(SEARCH);
    app.write("capture-2");
    app.press("enter");
    app.wait(Duration::from_millis(320));
    assert!(!app.says("Not uploaded, 27"));
    assert!(!reads(&mut app, "27 entries"));

    app.answer_history();
    assert!(app.says("Not uploaded, 8"));
}

#[gpui_kit::test]
fn other_pages_are_offered_only_if_there_are_any(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);

    open(&mut app, &records);
    assert!(!app.shows("history-next"));

    let records = many(&app, 27);

    open(&mut app, &records);
    assert!(app.says("30 entries"));
    assert!(app.says("Page 1 of 2"));
    assert_eq!(app.find("history-next").label(), Some("Older"));
    assert!(!app.offers("history-previous"));

    // Text that was typed before counts first: it begins at its own first page.
    app.press(SEARCH);
    app.write("capture-2");
    app.click("history-next");
    app.answer_history();
    assert_eq!(app.state(|state| state.history.page), 0);
    assert!(app.says("9 matches"));

    app.press(SEARCH);
    app.press("escape");
    app.press("enter");
    app.answer_history();
    app.click("history-next");
    app.answer_history();
    assert_eq!(app.state(|state| state.history.page), 1);
    assert!(app.offers("history-previous"));
    assert!(!app.offers("history-next"));
}

#[gpui_kit::test]
fn pictures_are_remembered_and_keep_the_selection(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[1]));
    app.click_label("Grid");
    assert!(is_selected(&mut app, ids[1]));
    assert_eq!(
        app.state(|state| state.settings.draft.history_view),
        HistoryView::Pictures
    );

    // Older and newer are left and right here.
    app.press("right");
    assert!(is_selected(&mut app, ids[0]));

    app.reopen();
    app.answer_history();
    app.change(|desktop| desktop.show_page(Page::History));
    assert!(app.shows(at("history-row", ids[2])));
    app.press("left");
    app.press("right");
    assert!(
        is_selected(&mut app, ids[1]),
        "the keys are those of pictures"
    );

    app.click_label("List");
    assert_eq!(
        app.state(|state| state.settings.draft.history_view),
        HistoryView::List
    );
}
