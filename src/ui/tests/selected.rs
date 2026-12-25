//! What can be done with the capture on the bench: keys, places that never move, and the strip
//! of other captures below it.

use gpui_kit::{Pixels, TestAppContext};
use sharer::presentation::by_system;

use super::harness::{LINK, TestApp};
use crate::app::{
    history::{HistoryRow, RowToken},
    job::{FailureStage, JobSource},
    state::{Failure, NoticeArea, Page, UploadWork, Work},
};

const UPLOAD: &str = by_system("cmd-u", "ctrl-u");

fn has_job(app: &TestApp<'_>) -> bool {
    app.test.jobs.try_recv().is_ok()
}

/// Records as the history hands them out, the newest first.
fn recent(count: i64) -> Vec<HistoryRow> {
    (1..=count)
        .rev()
        .map(|entry_id| HistoryRow {
            token: RowToken {
                generation: 1,
                entry_id,
            },
            filename: format!("capture-{entry_id}.png").into(),
            local_path: format!("/captures/capture-{entry_id}.png"),
            ..HistoryRow::default()
        })
        .collect()
}

#[gpui_kit::test]
fn a_key_reaches_the_result_wherever_the_focus_is(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.press(UPLOAD);
    assert!(!has_job(&app), "nothing lies on the bench");

    app.show_saved_capture();
    // The first stop is the navigation, which is not a part of the page.
    app.press("tab");
    app.press(UPLOAD);

    let job = app.test.jobs.try_recv().unwrap();

    assert!(matches!(job.source, JobSource::ExistingLocal(_)));
}

#[gpui_kit::test]
fn a_key_rests_where_it_means_something_else(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.click("result-menu");
    app.press(UPLOAD);
    assert!(!has_job(&app), "the menu has the focus");

    app.press("escape");
    app.change(|desktop| desktop.show_page(Page::Settings));
    app.press(UPLOAD);
    assert!(!has_job(&app), "the settings show no capture");
}

#[gpui_kit::test]
fn a_shared_capture_is_not_uploaded_again(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    app.press(UPLOAD);

    assert!(!has_job(&app));
}

#[gpui_kit::test]
fn deleting_asks_first_and_needs_a_record(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.press("delete");

    assert!(app.state(|state| state.confirmation.is_none()));
    assert!(app.state(|state| state.notice.is_none()));
}

#[gpui_kit::test]
fn the_action_of_the_public_place_never_moves(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for extent in [(1000., 680.), (640., 460.)] {
        app.resize(extent);

        let mut places = Vec::new();
        let mut look = |app: &mut TestApp<'_>, id: &'static str| {
            places.push((id, app.find(id).bounds().top()));
        };

        app.show_saved_capture();
        look(&mut app, "upload-result");

        app.change(|desktop| {
            desktop.state.latest.is_source = true;
            desktop.state.work = Work::Uploading(UploadWork {
                progress: 0.4,
                ..UploadWork::default()
            });
        });
        look(&mut app, "cancel-upload");

        app.fail_with(Failure {
            details: Some("The host wrote much about it. ".repeat(6)),
            ..Failure::new(FailureStage::Upload, "no answer")
        });
        look(&mut app, "upload-result");

        app.show_uploaded_capture();
        look(&mut app, "open-link");

        app.change(|desktop| desktop.state.latest.receipt.link_ends_at = Some(1));
        look(&mut app, "upload-result");

        let (_, first) = places[0];

        assert!(
            places.iter().all(|(_, top)| *top == first),
            "{extent:?}: {places:?}"
        );
    }
}

#[gpui_kit::test]
fn other_captures_stand_below_the_result_only_where_there_is_room(cx: &mut TestAppContext) {
    let strip = |entry_id: u64| ("small-recent", entry_id);
    let mut app = TestApp::open(cx);
    let top = |app: &mut TestApp<'_>| -> Pixels { app.find("upload-result").bounds().top() };

    app.show_saved_capture();
    let before = top(&mut app);

    app.change(|desktop| {
        desktop.state.history.recent = recent(6);
        desktop.state.latest.receipt.entry_id = 6;
    });
    assert!(!app.shows(strip(6)), "that one lies on the bench");
    assert!((2..=5).all(|entry_id| app.shows(strip(entry_id))));
    assert!(!app.shows(strip(1)), "four are enough");
    assert_eq!(top(&mut app), before);

    app.resize((1000., 460.));
    assert!(!app.shows(strip(5)), "it goes before anything else moves");
    assert!(app.shows("upload-result"));
}

#[gpui_kit::test]
fn a_recent_capture_that_gets_the_focus_can_be_seen(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.resize((640., 460.));
    app.change(|desktop| desktop.state.history.recent = recent(8));

    // The rows follow after the way to all of them.
    for _ in 0..20 {
        if app.is_focused("show-history") {
            break;
        }

        app.press("tab");
    }

    assert!(app.is_focused("show-history"));

    for entry_id in (1..=8_u64).rev() {
        app.press("tab");

        let row = app.find(("recent", entry_id)).bounds();
        let column = app.find("readout").bounds();

        assert!(row.top() >= column.top(), "{entry_id}: {row:?}");
        assert!(row.bottom() <= column.bottom(), "{entry_id}: {row:?}");
    }

    app.press("tab");
    assert!(app.is_focused("capture-region"));
}

/// Four small pictures look alike to whoever cannot see them.
#[gpui_kit::test]
fn a_recent_capture_says_how_public_it_is(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop.state.history.recent = recent(2);
        desktop.state.history.recent[0].link = LINK.into();
        desktop.state.history.recent[1].size = "2 B".into();
    });

    let names = |app: &mut TestApp<'_>, kind: &'static str| {
        [2_u64, 1].map(|entry_id| app.find((kind, entry_id)).label().unwrap().to_owned())
    };

    assert_eq!(
        names(&mut app, "recent"),
        ["capture-2.png, Public", "capture-1.png, 2 B"]
    );

    app.show_saved_capture();
    app.change(|desktop| {
        desktop.state.history.recent = recent(2);
        desktop.state.history.recent[0].link = LINK.into();
        desktop.state.latest.receipt.entry_id = 9;
    });
    assert_eq!(
        names(&mut app, "small-recent"),
        ["capture-2.png, Public", "capture-1.png"]
    );
}

#[gpui_kit::test]
fn a_capture_from_the_strip_waits_for_the_running_upload(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.change(|desktop| desktop.state.history.recent = recent(2));
    assert!(app.offers(("small-recent", 2_u64)));

    app.change(|desktop| {
        desktop.state.latest.is_source = true;
        desktop.state.work = Work::Uploading(UploadWork::default());
    });
    assert!(app.shows(("small-recent", 2_u64)), "nothing jumps");
    assert!(!app.offers(("small-recent", 2_u64)));
}

/// Whoever is about to open the link or to cancel presses the key a moment too late.
#[gpui_kit::test]
fn no_button_becomes_an_upload_while_it_has_the_focus(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    app.tab_to("open-link");
    app.change(|desktop| desktop.state.latest.receipt.link_ends_at = Some(1));
    app.press("enter");
    assert!(!has_job(&app), "the link has ended");
    assert!(app.focused_name().unwrap().starts_with("Link expired on "));

    app.press("tab");
    assert!(app.is_focused("upload-result"));

    app.change(|desktop| {
        desktop.state.latest.is_source = true;
        desktop.state.work = Work::Uploading(UploadWork::default());
    });
    assert!(app.is_focused("cancel-upload"));
    app.fail_with(Failure::new(FailureStage::Upload, "no answer"));
    app.press("enter");
    assert!(!has_job(&app), "the upload has failed");
    assert_eq!(app.focused_name().as_deref(), Some("Upload failed"));

    app.press("tab");
    app.press("enter");
    assert!(has_job(&app));
}

/// Enter would publish a capture that nobody has looked at yet.
#[gpui_kit::test]
fn another_result_never_takes_over_the_focus_of_an_upload(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.tab_to("upload-result");

    let newer = app.test.file("newer.png");

    app.change(|desktop| desktop.state.latest.receipt.local_path = newer.display().to_string());
    assert!(app.offers("upload-result"));
    assert!(app.is_focused("result-public"));
    app.press("enter");
    assert!(!has_job(&app));

    // The decision is one key away.
    app.press("tab");
    app.press("enter");
    assert!(has_job(&app));
}

#[gpui_kit::test]
fn a_refused_action_is_told_as_a_sentence(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop.notify(NoticeArea::Latest, format!("could not open {LINK}"), true);
    });

    let label = app.find("failed-action").label().map(ToOwned::to_owned);

    assert!(label.is_some_and(|label| label.ends_with(&format!("Could not open {LINK}."))));
}
