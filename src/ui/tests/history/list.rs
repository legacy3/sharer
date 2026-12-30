//! Rows, the selection, and what the keyboard does with them.

use gpui_kit::{TestAppContext, base::test_support::texts, point, px, test::TestWindowExt as _};
use sharer::{history::HistoryEntry, presentation::by_system};

use super::{
    super::harness::{SEARCH, TestApp},
    DAY, NOON, at, is_selected, many, open, saved, shared,
};
use crate::{
    app::{
        desktop::Desktop,
        picture_file::{HDR_JPEG, Head},
        shell::testing::finish_record,
        state::Page,
    },
    ui::{
        Legibility,
        widgets::verbs::{Subject, Verb},
    },
};

/// Beside the first command of a menu.
const OPEN: &str = by_system("\u{2318}O", "Ctrl+O");

#[gpui_kit::test]
fn the_newest_record_is_selected_until_another_one_is_chosen(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);

    assert!(is_selected(&mut app, ids[2]));
    assert_eq!(app.find("record-name").label(), Some("capture-2.png"));

    app.click(at("history-row", ids[0]));
    assert!(is_selected(&mut app, ids[0]));
    assert!(!is_selected(&mut app, ids[2]));
    assert_eq!(app.find("record-name").label(), Some("capture-0.png"));
}

#[gpui_kit::test]
fn a_record_leaves_the_list_only_where_it_can_be_dropped(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let record = saved(&app, "capture.png", NOON);
    let ids = open(&mut app, &[record]);

    assert_eq!(app.takes_along(at("history-row", ids[0])), !cfg!(windows));
}

#[gpui_kit::test]
fn a_record_is_found_again_when_the_page_loads_again(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[1]));
    let old = app.state(|state| state.history.rows[1].token);

    // A new capture arrives above it, and every token expires.
    let newer = saved(&app, "newer.png", NOON + DAY);
    let newer = open(&mut app, &[newer]);

    assert_ne!(app.state(|state| state.history.rows[2].token), old);
    assert!(app.shows(at("history-row", newer[0])));
    assert!(is_selected(&mut app, ids[1]));

    // Its actions use the new token.
    app.click("upload-result");
    assert!(app.test.jobs.try_recv().is_ok());
}

#[gpui_kit::test]
fn a_new_record_does_not_push_the_list_away_below_the_reader(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 24);
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[23]));

    for _ in 0..16 {
        app.press("down");
    }

    let before = app.find(at("history-row", ids[7])).bounds();
    let newer = saved(&app, "newer.png", NOON + DAY);
    let newer = open(&mut app, &[newer]);

    assert!(is_selected(&mut app, ids[7]));
    assert_eq!(app.find(at("history-row", ids[7])).bounds(), before);

    // Whoever is at the top sees it at once.
    app.press("home");
    assert!(is_selected(&mut app, newer[0]));
    assert!(app.shows(at("history-row", newer[0])));
}

#[gpui_kit::test]
fn the_neighbor_takes_the_place_of_a_removed_record(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[1]));
    app.click("remove-record");
    app.click("confirmation-accept");
    app.answer_history();

    assert!(!app.shows(at("history-row", ids[1])));
    assert!(is_selected(&mut app, ids[0]));
    assert_eq!(app.find("history-count").label(), Some("2 entries"));
}

#[gpui_kit::test]
fn the_keyboard_goes_through_all_pages(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 30);
    let ids = open(&mut app, &records);
    let newest = |rank: usize| ids[ids.len() - 1 - rank];

    app.click(at("history-row", newest(0)));
    app.press("up");
    assert!(is_selected(&mut app, newest(0)));

    app.press("down");
    assert!(is_selected(&mut app, newest(1)));

    app.press("end");
    assert!(is_selected(&mut app, newest(24)));

    app.press("home");
    app.press("pagedown");
    assert!(!is_selected(&mut app, newest(0)));

    app.press("end");
    app.press("pagedown");
    app.answer_history();
    assert_eq!(app.state(|state| state.history.page), 1);
    assert!(is_selected(&mut app, newest(25)), "the next page begins");

    app.press("pageup");
    app.answer_history();
    assert_eq!(app.state(|state| state.history.page), 0);
    assert!(is_selected(&mut app, newest(24)), "the page before ends");
}

#[gpui_kit::test]
fn enter_space_and_two_clicks_show_a_record_large(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);

    for open in ["enter", "space", "click"] {
        app.change(|desktop| desktop.show_page(Page::History));
        app.click(at("history-row", ids[0]));

        if open == "click" {
            app.with(|window, cx| window.double_click(at("history-row", ids[0]), cx));
            app.settle();
        } else {
            app.press(open);
        }

        assert_eq!(app.state(|state| state.page), Page::Capture, "{open}");
        assert_eq!(
            app.state(|state| state.latest.receipt.entry_id),
            ids[0],
            "{open}"
        );
    }
}

#[gpui_kit::test]
fn a_menu_is_about_the_row_below_the_pointer(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);

    app.with(|window, cx| window.right_click(at("history-row", ids[0]), cx));
    app.settle();
    assert!(is_selected(&mut app, ids[0]));
    assert!(app.painted().iter().any(|text| text == OPEN));

    app.press("escape");
    app.click(at("history-more", ids[1]));
    assert!(is_selected(&mut app, ids[1]));
    assert!(app.says("Show on Capture page"));
}

#[gpui_kit::test]
fn the_menu_key_opens_the_menu_of_the_selected_record(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[0]));

    for key in ["menu", "shift-f10"] {
        app.press(key);

        // It hangs from the record and not from the times beside it.
        let row = app.find(at("history-row", ids[0])).bounds();
        let command = app.with(|window, _| {
            texts(window)
                .iter()
                .find(|text| text.text() == OPEN)
                .map(|text| text.bounds().origin)
        });

        assert!(
            command.is_some_and(|command| command.x > row.left() && command.y > row.bottom()),
            "{key}"
        );

        app.press("escape");
        assert_eq!(
            app.find(at("history-row", ids[0])).focused(),
            Some(true),
            "{key}"
        );
    }
}

#[gpui_kit::test]
fn the_focus_returns_from_a_menu_to_where_it_was(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);
    let row = at("history-row", ids[1]);

    // A mouse leaves the keys with the list, whatever it presses there.
    app.click(row.clone());

    for button in [at("history-more", ids[1]), "history-sort".into()] {
        app.click(button.clone());
        assert_eq!(app.find("popup-menu").focused(), Some(true), "{button}");

        app.press("escape");
        assert_eq!(app.find(row.clone()).focused(), Some(true), "{button}");
    }

    // Pressed again, the button closes its menu.
    app.click("history-sort");
    app.click("history-sort");
    assert_eq!(app.find(row).focused(), Some(true));
}

#[gpui_kit::test]
fn a_menu_comes_down_to_its_place(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);

    app.cx.update(|cx| cx.set_reduce_motion(false));

    for by_mouse in [true, false] {
        if by_mouse {
            app.with(|window, cx| window.right_click(at("history-row", ids[1]), cx));
            app.settle();
        } else {
            app.click("history-sort");
        }

        let top = |app: &mut TestApp<'_>| app.find("popup-menu").bounds().top();
        let begins = top(&mut app);

        for _ in 0..10 {
            app.frame();
        }

        assert_eq!(top(&mut app) - begins, px(4.), "{by_mouse}");

        // What was chosen is on its way, so nothing is left to look at.
        app.press("escape");
        assert!(!app.shows("popup-menu"), "{by_mouse}");
    }
}

#[gpui_kit::test]
fn an_open_menu_keeps_its_keys(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[1]));
    app.press("shift-f10");

    // The list behind it does not move, and nothing is opened from there.
    for key in ["end", "home", "pagedown"] {
        app.press(key);
        assert!(is_selected(&mut app, ids[1]), "{key}");
        assert!(app.says("Show on Capture page"), "{key}");
    }

    // The first command is marked, so this one goes to the last.
    // The space bar chooses it, like Enter.
    app.press("up");
    app.press("space");
    assert!(app.says("Delete local file permanently?"));
}

#[gpui_kit::test]
fn a_menu_that_a_key_has_opened_begins_with_its_first_command(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);

    // Only the active window tells an element that it has the focus.
    app.with(|window, _| window.activate_window());
    app.settle();

    app.click(at("history-row", ids[1]));
    app.press("shift-f10");
    app.press("enter");
    assert_eq!(app.state(|state| state.page), Page::Capture);
}

#[gpui_kit::test]
fn a_menu_says_what_it_is_about_and_where_the_keys_are(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "harbour.png", NOON),
        saved(&app, "b.png", NOON - 1),
    ];
    let ids = open(&mut app, &records);
    let current = |app: &mut TestApp<'_>| -> Option<String> {
        let tree = app.with(|window, _| window.debug_a11y_tree_json())?;
        let tree = serde_json::from_str::<serde_json::Value>(&tree).ok()?;
        let current = tree["active_descendant_focus"].as_str()?;

        Some(tree["nodes"][current]["aria"]["label"].as_str()?.to_owned())
    };

    app.simulate_screen_reader();
    app.click(at("history-row", ids[0]));
    app.press("shift-f10");
    assert!(app.tells_screen_reader("Actions for harbour.png"));
    assert_eq!(current(&mut app).as_deref(), Some("Show on Capture page"));

    app.press("end");
    assert_eq!(
        current(&mut app).as_deref(),
        Some("Delete local file\u{2026}")
    );

    app.press("c");
    assert_eq!(current(&mut app).as_deref(), Some("Copy image"));

    app.press("c");
    assert_eq!(current(&mut app).as_deref(), Some("Copy file"));

    app.press("home");
    assert_eq!(current(&mut app).as_deref(), Some("Show on Capture page"));
}

#[gpui_kit::test]
fn tab_leaves_a_menu_for_what_follows_its_button(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);

    open(&mut app, &records);
    app.tab_to("history-sort");
    app.press("tab");

    let after = app.with(|window, cx| window.focused(cx));

    app.press("shift-tab");
    app.press("enter");
    assert!(app.shows("popup-menu"));

    app.press("tab");
    assert!(!app.shows("popup-menu"));
    assert_eq!(app.with(|window, cx| window.focused(cx)), after);

    app.press("shift-tab");
    app.press("enter");
    app.press("shift-tab");
    assert!(!app.shows("popup-menu"));
    app.press("tab");
    assert!(app.is_focused("history-sort"));
}

#[gpui_kit::test]
fn a_menu_is_never_taller_than_the_window(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 2);
    let ids = open(&mut app, &records);

    app.resize((640., 300.));
    app.click(at("history-row", ids[0]));
    app.press("shift-f10");
    app.press("end");

    let menu = app.find("popup-menu").bounds();
    let last = (0..20_usize)
        .rev()
        .find(|place| app.shows(("menu-entry", *place)))
        .map(|place| app.find(("menu-entry", place)).bounds())
        .unwrap();

    assert!(
        menu.top() >= px(0.) && menu.bottom() <= px(300.),
        "{menu:?}"
    );
    assert!(
        last.top() > menu.top() && last.bottom() < menu.bottom(),
        "{last:?} {menu:?}"
    );
}

#[gpui_kit::test]
fn a_record_from_another_page_is_revealed_in_spite_of_a_search(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let mut records = many(&app, 30);

    records[1] = shared(&app, "capture-1.png", records[1].created_at);

    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[29]));
    app.press(SEARCH);
    app.write("capture-29");
    app.press("enter");
    app.answer_history();

    // An old capture got its link just now, which does not make its record a new one.
    app.change(|desktop| {
        let entry = HistoryEntry {
            id: ids[1],
            ..records[1].clone()
        };

        desktop.show_page(Page::Capture);
        finish_record(desktop, entry, None);
    });
    app.answer_history();

    let latest = app.state(Subject::latest);

    assert!(latest.offers(Verb::ShowInHistory));
    // Nobody has compared the record with the result yet.
    assert!(!latest.offers(Verb::RemoveFromHistory));
    assert!(!latest.offers(Verb::DeleteLocalFile));

    app.click("result-menu");
    app.click_label("Show in History");
    app.settle();
    app.answer_history();

    assert_eq!(app.state(|state| state.history.page), 1);
    assert_eq!(app.state(|state| state.history.query.clone()), "");
    assert!(is_selected(&mut app, ids[1]));
}

#[gpui_kit::test]
fn a_record_without_a_date_says_so(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "old.png", 0)];
    let ids = open(&mut app, &records);

    assert_eq!(
        app.find("record-facts").label(),
        Some("PNG, 2.0 KB. Created: Unknown")
    );
    assert_eq!(
        app.find(at("history-row", ids[0])).label(),
        Some("old.png, PNG, 2.0 KB, unknown date")
    );
}

#[gpui_kit::test]
fn a_row_says_what_its_file_is_and_not_what_its_name_says(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "renamed.png", NOON)];
    let ids = open(&mut app, &records);

    app.change(|desktop| {
        let head = Head {
            extent: (640, 400),
            format: HDR_JPEG,
        };

        desktop.state.history.heads.insert(ids[0], head);
    });

    let label = app
        .find(at("history-row", ids[0]))
        .label()
        .unwrap()
        .to_owned();

    assert!(
        label.starts_with("renamed.png, HDR JPEG, 640 \u{d7} 400, 2.0 KB"),
        "{label}"
    );
    assert_eq!(
        app.find("copy-image").description(),
        Some("Copies the standard version. Copy file keeps HDR.")
    );
}

#[gpui_kit::test]
fn every_time_ends_before_its_tick(cx: &mut TestAppContext) {
    /// Between the edge of the window and the ruler, without the tick and the space before it.
    const COLUMN: (f32, f32) = (4., 62.);

    let mut app = TestApp::open(cx);
    // Wide digits, a day with its month, and a year that has passed.
    let records = [
        saved(&app, "a.png", chrono::Utc::now().timestamp() - DAY * 20),
        saved(&app, "b.png", NOON),
        saved(&app, "c.png", 0),
    ];
    let ids = open(&mut app, &records);

    for field in ["Date", "Name"] {
        app.click("history-sort");
        app.click_label(field);
        app.answer_history();

        for id in &ids {
            let time = app.find(at("history-time", *id)).bounds();
            let (first, last) = COLUMN;

            assert!(
                time.left() >= px(first) && time.right() <= px(last),
                "{field}: {time:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn a_whole_line_can_be_pressed(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);
    let line = at("history-line", ids[0]);
    let extent = app.find(line.clone()).bounds().size;

    // Beside the time, and in the space between two rows.
    for (at_left, at_top) in [(px(3.), extent.height / 2.), (px(200.), px(0.5))] {
        app.click(at("history-row", ids[2]));
        app.with(|window, cx| window.click_at(line.clone(), point(at_left, at_top), cx));
        app.settle();
        assert!(is_selected(&mut app, ids[0]));
    }
}

#[gpui_kit::test]
fn a_small_window_has_the_actions_below_the_list(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        // A host that names the end, and an upload that is still young then.
        HistoryEntry {
            uploaded_at: 4_000_000_000,
            link: "https://litter.catbox.moe/map.png".to_owned(),
            expires_at: "72 hours (requested)".to_owned(),
            ..shared(&app, "map.png", NOON + 60)
        },
        // Its link has ended long ago.
        HistoryEntry {
            link: "https://o.uguu.se/old.png".to_owned(),
            expires_at: "3 hours (host policy)".to_owned(),
            ..shared(&app, "old.png", NOON - 60)
        },
    ];
    let ids = open(&mut app, &records);

    assert!(!app.shows("record-bar"));
    app.resize((640., 460.));
    assert!(app.shows("record-bar"));
    assert!(!app.shows("record-readout"));
    assert!(app.offers("copy-link"));
    assert!(app.offers("copy-image"));

    let status = app.state(|state| state.history.rows[0].expires.clone());

    assert!(!status.is_empty());
    app.click(at("history-row", ids[0]));
    assert!(!app.shows("copy-link"));
    assert!(app.offers("copy-image"));
    assert!(app.offers("upload-result"));

    // Whoever uploads one after the other finds the same button at the same place.
    let copy = app.find("copy-image").bounds();
    let more = app.find("record-menu").bounds();

    app.click(at("history-row", ids[1]));
    assert_eq!(app.find("copy-link").bounds(), copy);
    assert_eq!(app.find("record-menu").bounds(), more);

    // The button has room for one word.
    for id in [ids[2], ids[0]] {
        app.click(at("history-row", id));
        assert_eq!(app.find("upload-result").label(), Some("Upload"));
    }

    app.change(Desktop::retry_history);
    app.answer_history();
    assert!(is_selected(&mut app, ids[0]));
}

#[gpui_kit::test]
fn the_menu_of_a_picture_covers_no_word_below_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records: Vec<_> = (0..12)
        .map(|index| HistoryEntry {
            expires_at: "3 hours (host policy)".to_owned(),
            ..shared(&app, &format!("capture-{index}.png"), NOON - index * 60)
        })
        .collect();
    let ids = open(&mut app, &records);

    // Every picture has another width, and so the line below it.
    app.change(|desktop| {
        for (id, width) in ids.iter().zip((300..).step_by(140)) {
            desktop
                .state
                .history
                .heads
                .insert(*id, Head::sample(width, 600));
        }
    });
    app.click_label("Grid");

    let (mut alone, mut together) = (0, 0);

    app.click(at("history-row", ids[0]));

    for id in ids {
        assert!(is_selected(&mut app, id));

        let line = app.find(at("history-status", id)).bounds();
        let time = app.find(at("history-time", id)).bounds();
        let menu = app.find(at("history-more", id)).bounds();

        assert!(line.right() <= menu.left(), "{line:?} {menu:?}");

        if time.top() == line.top() {
            assert!(time.right() < line.left());
            together += 1;
        } else {
            assert!(time.top() >= line.bottom(), "the time is out of sight");
            alone += 1;
        }

        app.press("right");
    }

    assert!(alone > 0 && together > 0, "{alone} {together}");
}

#[gpui_kit::test]
fn a_wide_list_names_only_places_that_differ(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let usual = |app: &TestApp<'_>, name: &str, created_at| HistoryEntry {
        local_path: app.test.capture(name).display().to_string(),
        ..saved(app, name, created_at)
    };

    app.resize((1720., 1050.));

    let records = [
        usual(&app, "map.png", NOON),
        saved(&app, "plan.png", NOON + 60),
    ];
    let ids = open(&mut app, &records);

    assert!(!app.shows(at("history-place", ids[0])));
    assert!(app.shows(at("history-place", ids[1])));

    // Larger words need the whole row for the name.
    app.prefer(Legibility {
        text: 1.5,
        ..Legibility::default()
    });
    assert!(!app.shows(at("history-place", ids[1])));
}

#[gpui_kit::test]
fn both_pages_give_the_same_room_to_their_column(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 1);

    open(&mut app, &records);

    for size in [(1000., 680.), (1300., 800.), (1720., 1050.)] {
        app.resize(size);
        app.change(|desktop| desktop.show_page(Page::Capture));
        let capture = app.find("readout").bounds().size.width;

        app.change(|desktop| desktop.show_page(Page::History));
        let history = app.find("record-readout").bounds().size.width;

        assert_eq!(capture, history, "{size:?}");
        assert!(capture >= px(270.) && capture <= px(360.), "{capture:?}");
    }
}
