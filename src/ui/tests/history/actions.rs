//! What can be done with the selected record.

use std::{path::Path, slice, time::Duration};

use gpui_kit::{ElementId, TestAppContext, test::TestWindowExt as _};
use sharer::{clipboard::stand_in, history::HistoryEntry, presentation::by_system};

use super::{
    super::harness::{TestApp, words},
    DELETION_LINK, NOON, at, is_selected, many, open, saved, shared,
};
use crate::{
    app::{
        artifact::CaptureTarget,
        desktop::Desktop,
        history::{FILE_GONE, FILE_NOT_FOUND, LocalFileAction, RECORD_IS_SENT, RowToken},
        job::{FailureStage, JobSource},
        picture_file::Picture,
        shell::testing::finish_record,
        state::{
            ConfirmedAction, Copied, Failure, Page, Preview, SettingsSection, UploadWork, Work,
        },
        tests::support::take_away,
    },
    ui::{
        widgets::verbs::{Subject, Verb},
        words::on_this_computer,
    },
};

const COPY: &str = by_system("cmd-c", "ctrl-c");
/// Longer than a button says "Copied".
const ANSWER: Duration = Duration::from_millis(1700);

#[gpui_kit::test]
fn an_upload_goes_on_on_the_capture_page(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];

    open(&mut app, &records);
    app.click("upload-result");

    assert!(matches!(
        app.test.jobs.try_recv().unwrap().source,
        JobSource::History(_)
    ));
    assert_eq!(app.state(|state| state.page), Page::Capture);
    assert!(app.offers("cancel-upload"));

    // The record shows the same upload, and nothing else can be sent meanwhile.
    app.change(|desktop| desktop.show_page(Page::History));
    assert!(app.offers("cancel-upload"));
    assert!(!app.shows("upload-result"));

    app.click("cancel-upload");
    assert!(!app.offers("cancel-upload"), "once is enough");
}

#[gpui_kit::test]
fn an_upload_that_ends_never_leaves_its_focus_to_the_next_one(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];

    open(&mut app, &records);

    // The small window has no words above the button, so the record gets the focus back.
    for (extent, rest) in [((1000., 680.), "Not public"), ((640., 460.), "chart.png")] {
        app.resize(extent);
        app.click("upload-result");
        app.change(|desktop| desktop.show_page(Page::History));
        app.tab_to("cancel-upload");
        app.change(|desktop| desktop.state.work = Work::Idle);

        assert!(app.offers("upload-result"), "{extent:?}");

        let name = app.focused_name().unwrap_or_default();

        assert!(name.starts_with(rest), "{extent:?}: {name}");

        while app.test.jobs.try_recv().is_ok() {}

        app.press("enter");
        assert!(app.test.jobs.try_recv().is_err(), "{extent:?}");
        app.change(|desktop| desktop.show_page(Page::History));
    }
}

/// Enter would publish a capture that nobody has chosen.
#[gpui_kit::test]
fn a_record_that_arrives_never_takes_over_the_focus_of_an_upload(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];

    open(&mut app, &records);

    for (name, minutes, extent) in [
        ("first.png", 1, (1000., 680.)),
        ("second.png", 2, (640., 460.)),
    ] {
        app.resize(extent);
        app.tab_to("upload-result");

        let newer = saved(&app, name, NOON + minutes * 60);
        let newer = app.test.archive(&[newer])[0];

        app.change(Desktop::retry_history);
        app.answer_history();
        rests_on(&mut app, newer);
        app.change(|desktop| desktop.show_page(Page::History));
    }
}

/// The neighbor takes the place of the record, but not the decision to upload it.
#[gpui_kit::test]
fn a_record_that_disappears_never_leaves_the_focus_of_its_upload(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = many(&app, 3);
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[1]));
    app.tab_to("upload-result");
    app.test.take_from_archive(ids[1]);
    app.change(Desktop::retry_history);
    app.answer_history();
    rests_on(&mut app, ids[0]);
}

/// The archive gives the number of a removed record to the next one.
#[gpui_kit::test]
fn a_record_with_the_number_of_another_never_takes_over_the_focus_of_its_upload(
    cx: &mut TestAppContext,
) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        saved(&app, "map.png", NOON + 60),
    ];
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[1]));
    app.tab_to("upload-result");
    app.test.take_from_archive(ids[1]);

    let newer = saved(&app, "private.png", NOON + 120);

    assert_eq!(app.test.archive(&[newer]), [ids[1]]);
    app.change(Desktop::retry_history);
    app.answer_history();
    rests_on(&mut app, ids[1]);
}

/// So it is with the result on the Capture page, whose file and link are still there.
///
/// The second, the path, the link, the name, and the size are compared as they were recorded. Only a
/// record that has all of them in common with the removed one would pass for it.
#[gpui_kit::test]
fn a_result_without_its_record_does_nothing_with_the_next_one_of_its_number(
    cx: &mut TestAppContext,
) {
    const NEEDS_RECORD: [Verb; 3] = [
        Verb::CopyPath,
        Verb::RemoveFromHistory,
        Verb::DeleteLocalFile,
    ];

    // Whether both still have a file, whether both have a link, whether ShareR itself has removed
    // the record, and the name and size of the next one.
    for (has_file, has_link, is_asked, name, size) in [
        (true, true, true, "map.png", 5000),
        (true, true, false, "map.png", 5000),
        (false, true, true, "map.png", 5000),
        (false, true, false, "map.png", 5000),
        (true, false, false, "chart.png", 7001),
        (true, false, false, "map.png", 5000),
    ] {
        let mut app = TestApp::open(cx);
        // They were made in the same second. Without links they even have the same path.
        let made = |app: &TestApp<'_>, name, size_bytes| {
            let mut entry = if has_link {
                shared(app, name, NOON)
            } else {
                saved(app, "chart.png", NOON)
            };

            if !has_file {
                entry.local_path.clear();
            }

            name.clone_into(&mut entry.filename);
            entry.size_bytes = size_bytes;
            entry.id = app.test.archive(slice::from_ref(&entry))[0];
            entry
        };
        let offers =
            |app: &mut TestApp<'_>, verb| app.state(|state| Subject::latest(state).offers(verb));
        // No file has this size. Another program can change one, and its record stays the same.
        let entry = made(&app, "chart.png", 5000);
        let id = entry.id;
        // Whether the question about its deletion link has a picture.
        let is_shown = |app: &mut TestApp<'_>, preview, thumbnail: Option<Picture>| {
            app.change(|desktop| {
                desktop.state.latest.preview = preview;
                desktop.state.history.thumbnails =
                    thumbnail.map(|it| (id, it)).into_iter().collect();
                Verb::OpenDeletionPage.act(CaptureTarget::Latest, desktop);
            });

            let is_shown = app.find("confirmation-picture").label().is_some();

            app.press("escape");
            is_shown
        };
        let sample = || Picture::sample(64, 40);

        app.change(|desktop| finish_record(desktop, entry, None));
        app.answer_history();

        for verb in NEEDS_RECORD {
            let needs_file = matches!(verb, Verb::CopyPath | Verb::DeleteLocalFile);

            assert_eq!(offers(&mut app, verb), has_file || !needs_file, "{verb:?}");
        }

        if has_link {
            assert!(is_shown(&mut app, Preview::Empty, Some(sample())));
        }

        if is_asked {
            app.change(|desktop| {
                Verb::RemoveFromHistory.act(CaptureTarget::Latest, desktop);
                desktop.answer_confirmation(true);
            });
        } else {
            app.test.take_from_archive(id);
        }

        assert_eq!(made(&app, name, size).id, id);
        app.change(Desktop::retry_history);
        app.answer_history();

        for verb in NEEDS_RECORD {
            assert!(!offers(&mut app, verb), "{verb:?}");
            app.change(|desktop| verb.act(CaptureTarget::Latest, desktop));
            assert!(app.state(|state| state.confirmation.is_none()), "{verb:?}");
            assert_eq!(stand_in::read(), None, "{verb:?}");
        }

        assert!(!offers(&mut app, Verb::ShowInHistory));
        assert_eq!(offers(&mut app, Verb::CopyFile), has_file);
        assert_eq!(offers(&mut app, Verb::CopyLink), has_link);
        assert_eq!(offers(&mut app, Verb::CopyDeletionLink), has_link);

        // The page that opens deletes the upload of this result, and not the new one.
        if has_link {
            assert!(!is_shown(&mut app, Preview::Empty, Some(sample())));
            assert!(is_shown(&mut app, Preview::Ready(sample()), None));
        }

        // A question about the new record has no picture of this result.
        app.change(|desktop| {
            let token = desktop.state.history.rows[0].token;

            desktop.state.latest.preview = Preview::Ready(sample());
            desktop.ask_remove_history_entry(token);
        });
        assert_eq!(app.find("confirmation-picture").label(), None);
        app.press("escape");
        app.close();
    }
}

/// The question waits for a picture of its own result, whose page deletes an upload.
#[gpui_kit::test]
fn a_question_about_a_result_gets_no_picture_of_the_next_one(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let [asked, next] = ["chart.png", "map.png"].map(|name| shared(&app, name, NOON));

    app.change(|desktop| {
        finish_record(desktop, asked, None);
        desktop.state.latest.preview = Preview::Empty;
        Verb::OpenDeletionPage.act(CaptureTarget::Latest, desktop);
    });
    assert!(app.shows("confirmation-target"));

    app.change(|desktop| {
        finish_record(desktop, next, None);
        desktop.state.latest.preview = Preview::Ready(Picture::sample(64, 40));
    });
    assert!(app.shows("confirmation-target"));
    assert_eq!(app.find("confirmation-picture").label(), None);
}

/// This record is selected now, and Enter does not upload it.
fn rests_on(app: &mut TestApp<'_>, id: i64) {
    assert!(app.offers("upload-result"));
    assert!(is_selected(app, id));
    assert_eq!(app.find(at("history-row", id)).focused(), Some(true));

    app.press("enter");
    assert!(app.test.jobs.try_recv().is_err());
}

/// The list goes on with the arrow keys, whatever lies under the mouse beside it.
#[gpui_kit::test]
fn a_press_on_a_heading_leaves_the_focus_in_the_list(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        saved(&app, "map.png", NOON - 60),
    ];
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[0]));
    app.click("result-public");
    app.press("down");
    assert!(is_selected(&mut app, ids[1]));
}

#[gpui_kit::test]
fn an_upload_waits_for_a_host_and_the_running_job(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];

    open(&mut app, &records);
    assert!(app.offers("upload-result"));

    app.change(|desktop| {
        desktop.state.work = Work::Uploading(UploadWork::default());
    });
    assert!(!app.offers("upload-result"));

    app.change(|desktop| {
        desktop.state.work = Work::Idle;
        desktop.state.settings.dirty = true;
    });
    assert!(app.offers("upload-result"), "the saved settings apply");

    app.change(|desktop| {
        desktop.state.settings.dirty = false;
        desktop.state.settings.uploader_ready = false;
    });
    assert!(!app.shows("upload-result"));
    app.click("choose-host");
    assert_eq!(
        app.state(|state| state.settings.section),
        SettingsSection::Upload
    );
}

#[gpui_kit::test]
fn every_state_offers_what_is_left(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "here.png", NOON),
        shared(&app, "both.png", NOON - 60),
        HistoryEntry {
            local_path: String::new(),
            ..shared(&app, "link.png", NOON - 120)
        },
        HistoryEntry {
            link: "https://o.uguu.se/ended.png".to_owned(),
            expires_at: "3 hours (host policy)".to_owned(),
            ..shared(&app, "ended.png", NOON - 180)
        },
        HistoryEntry {
            local_path: String::new(),
            ..saved(&app, "lost.png", NOON - 240)
        },
    ];
    let ids = open(&mut app, &records);
    let file = ["copy-image", "open-file", "show-in-folder", "delete-file"];

    for (id, has_file, has_link, can_be_uploaded) in [
        (ids[0], true, false, true),
        (ids[1], true, true, false),
        (ids[2], false, true, false),
        (ids[3], true, false, true),
        (ids[4], false, false, false),
    ] {
        app.click(at("history-row", id));

        for button in file {
            assert_eq!(app.offers(button), has_file, "{button} of {id}");
        }

        for button in ["copy-link", "open-link"] {
            assert_eq!(app.offers(button), has_link, "{button} of {id}");
        }

        assert_eq!(app.offers("upload-result"), can_be_uploaded, "{id}");
        assert!(app.offers("remove-record"));
        assert_eq!(
            app.shows(at("history-copy", id)),
            has_file || has_link,
            "{id}"
        );
    }

    assert!(app.says("File unavailable"));
}

#[gpui_kit::test]
fn a_file_that_is_gone_is_no_longer_offered(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];

    take_away(&records[0].local_path);
    open(&mut app, &records);

    assert!(!app.shows("open-file"));
    assert!(app.says("File unavailable"));
}

#[gpui_kit::test]
fn deletion_links_are_offered_but_never_displayed(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [shared(&app, "map.png", NOON)];
    let ids = open(&mut app, &records);

    assert!(app.offers("copy-deletion-link"));
    assert!(app.offers("open-deletion-page"));
    app.click(at("history-more", ids[0]));

    let is_shown = app
        .with(|window, _| words(window))
        .iter()
        .any(|text| text.contains(DELETION_LINK))
        || app
            .painted()
            .iter()
            .any(|text| text.contains(DELETION_LINK));

    assert!(!is_shown);
}

#[gpui_kit::test]
fn deleting_a_file_asks_first_and_keeps_the_link(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [shared(&app, "map.png", NOON)];
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[0]));
    app.press("delete");
    assert!(app.state(|state| {
        state
            .confirmation
            .as_ref()
            .is_some_and(|question| matches!(question.action, ConfirmedAction::DeleteLocalFile(_)))
    }));

    app.click("confirmation-accept");
    app.answer_history();
    assert!(!std::path::Path::new(&records[0].local_path).exists());
    assert!(!app.offers("delete-file"));
    assert!(app.offers("copy-link"));
}

#[gpui_kit::test]
fn a_capture_without_a_link_goes_away_with_its_file(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        saved(&app, "map.png", NOON - 60),
    ];
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[0]));
    app.press("delete");
    app.click("confirmation-accept");
    app.answer_history();
    app.settle();

    assert!(!app.shows(at("history-row", ids[0])));
    assert!(
        is_selected(&mut app, ids[1]),
        "the next one takes its place"
    );
}

#[gpui_kit::test]
fn copying_is_answered_where_it_was_asked_for(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        shared(&app, "map.png", NOON),
        saved(&app, "chart.png", NOON - 60),
    ];
    let ids = open(&mut app, &records);
    let copy = |id| at("history-copy", id);
    let label =
        |app: &mut TestApp<'_>, id: ElementId| app.find(id).label().map(ToOwned::to_owned).unwrap();

    assert_eq!(label(&mut app, copy(ids[0])), "Copy link");
    assert_eq!(label(&mut app, copy(ids[1])), "Copy image");

    // The button of a row selects its record, but only it says that it has copied.
    app.click(copy(ids[1]));
    assert_eq!(stand_in::read().as_deref(), Some(&*records[1].local_path));
    assert_eq!(app.find("record-name").label(), Some("chart.png"));
    assert_eq!(label(&mut app, copy(ids[1])), "Copied");
    assert_eq!(label(&mut app, "copy-image".into()), "Copy image");

    app.wait(ANSWER);
    assert_eq!(label(&mut app, copy(ids[1])), "Copy image");

    app.click(at("history-row", ids[0]));
    app.click("copy-link");
    assert_eq!(stand_in::read().as_deref(), Some(&*records[0].link));
    assert_eq!(label(&mut app, "copy-link".into()), "Copied");
    assert_eq!(label(&mut app, copy(ids[0])), "Copy link");

    app.wait(ANSWER);
    assert_eq!(label(&mut app, "copy-link".into()), "Copy link");

    // The key does what the large button does, so that one answers.
    app.click(at("history-row", ids[1]));
    app.press(COPY);
    assert_eq!(stand_in::read().as_deref(), Some(&*records[1].local_path));
    assert_eq!(label(&mut app, "copy-image".into()), "Copied");
    assert_eq!(label(&mut app, copy(ids[1])), "Copy image");
}

/// The picture is on the clipboard before anybody has pressed a button.
#[gpui_kit::test]
fn a_new_capture_says_here_too_that_it_was_copied(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];
    let old = open(&mut app, &records);
    let label = |app: &mut TestApp<'_>| app.find("copy-image").label().map(ToOwned::to_owned);
    let capture = |app: &mut TestApp<'_>, name: &str, minutes: i64| {
        let mut entry = saved(app, name, NOON + minutes * 60);

        entry.id = app.test.archive(std::slice::from_ref(&entry))[0];
        app.change(|desktop| finish_record(desktop, entry, Some(Copied::Image)));
        app.answer_history();
    };

    for (minutes, name) in [(1, "first.png"), (2, "second.png")] {
        capture(&mut app, name, minutes);
        assert_eq!(app.find("record-name").label(), Some(name));
        assert_eq!(label(&mut app).as_deref(), Some("Copied"));

        app.wait(ANSWER);
        assert_eq!(label(&mut app).as_deref(), Some("Copy image"));
    }

    // The button of another record does not claim it.
    app.click(at("history-row", old[0]));
    capture(&mut app, "third.png", 3);
    assert_eq!(app.find("record-name").label(), Some("chart.png"));
    assert_eq!(label(&mut app).as_deref(), Some("Copy image"));
}

#[gpui_kit::test]
fn the_list_can_be_used_while_the_files_are_checked(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        shared(&app, "map.png", NOON),
        saved(&app, "chart.png", NOON - 60),
    ];
    let ids = open(&mut app, &records);

    // Every capture lets the controller read the page again. The answer is still on its way.
    app.change(Desktop::retry_history);
    assert!(app.state(|state| !state.history.is_loaded()));

    app.click(at("history-copy", ids[0]));
    assert_eq!(app.find(at("history-copy", ids[0])).label(), Some("Copied"));
    assert_eq!(stand_in::read().as_deref(), Some(&*records[0].link));

    app.click(at("history-row", ids[1]));
    app.press("delete");
    assert!(app.state(|state| state.confirmation.is_some()));

    // The answer to the question comes after the answer of the archive.
    app.answer_history();
    app.click("confirmation-accept");
    app.answer_history();
    assert!(!Path::new(&records[1].local_path).exists());
    assert!(Path::new(&records[0].local_path).exists());
}

#[gpui_kit::test]
fn a_file_that_vanishes_is_found_out_by_the_first_action(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        shared(&app, "map.png", NOON - 60),
    ];
    let ids = open(&mut app, &records);

    take_away(&records[0].local_path);
    assert!(app.offers("open-file"), "nobody has looked since");

    // It cannot be shown large, so nothing leads to an empty page.
    app.click(at("history-row", ids[0]));
    app.press("enter");
    assert_eq!(app.state(|state| state.page), Page::History);
    assert_eq!(notice(&mut app), Some((FILE_NOT_FOUND.to_owned(), true)));
    app.answer_history();
    assert!(!app.shows("open-file"));
    assert!(
        !app.says(&on_this_computer()),
        "the record no longer claims it"
    );
    assert!(app.says("File unavailable"));

    // With a link there is something to show.
    take_away(&records[1].local_path);
    app.click(at("history-row", ids[1]));
    app.click("copy-image");
    app.answer_history();
    assert!(!app.shows("copy-image"));
    assert!(app.offers("copy-link"));
    app.press("enter");
    assert_eq!(app.state(|state| state.page), Page::Capture);
}

#[gpui_kit::test]
fn a_record_with_nothing_left_says_so_wherever_it_is_pressed(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [HistoryEntry {
        local_path: String::new(),
        ..saved(&app, "lost.png", NOON)
    }];
    let ids = open(&mut app, &records);

    app.with(|window, cx| window.double_click(at("history-row", ids[0]), cx));
    app.settle();
    assert_eq!(app.state(|state| state.page), Page::History);
    assert_eq!(notice(&mut app), Some((FILE_NOT_FOUND.to_owned(), true)));

    assert_eq!(app.find("record-bench").description(), Some(FILE_GONE));

    app.click("record-bench");
    assert_eq!(app.state(|state| state.page), Page::History);

    app.click(at("history-more", ids[0]));
    assert!(
        app.says(FILE_GONE),
        "the menu has the reason below the name"
    );
    app.click_label("Show on Capture page");
    assert_eq!(app.state(|state| state.page), Page::History);
}

#[gpui_kit::test]
fn a_running_job_is_the_reason_why_nothing_is_shown_large(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];
    let ids = open(&mut app, &records);
    let work = Work::CapturingScreen;
    let reason = work.refusal().unwrap();

    app.change(|desktop| desktop.state.work = work);
    app.click(at("history-row", ids[0]));
    app.press("enter");
    assert_eq!(app.state(|state| state.page), Page::History);
    assert_eq!(notice(&mut app), Some((reason.to_owned(), true)));

    assert_eq!(app.find("record-bench").description(), Some(reason));

    app.change(|desktop| desktop.state.work = Work::Idle);
    assert_eq!(app.find("record-bench").description(), None);
    assert_eq!(notice(&mut app), None, "there is nothing left to wait for");
}

#[gpui_kit::test]
fn a_menu_and_a_question_open_while_there_is_a_message(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];
    let ids = open(&mut app, &records);

    app.resize((640., 460.));

    for menu in ["pointer", "row", "bar", "order", "destination", "question"] {
        app.change(|desktop| {
            desktop.run_file_action(
                CaptureTarget::Row(RowToken::default()),
                LocalFileAction::Open,
            );
        });
        assert_eq!(app.messages(), 1, "{menu}");

        match menu {
            "pointer" => {
                app.with(|window, cx| window.right_click(at("history-row", ids[0]), cx));
                app.settle();
            }

            "row" => app.click(at("history-more", ids[0])),

            "bar" => app.click("record-menu"),

            "order" => app.click("history-sort"),

            "destination" => app.click("destination"),

            _ => app.press("delete"),
        }

        let is_open = match menu {
            "order" => app.says("Link expiration"),
            "destination" => app.says("Upload settings"),
            "question" => app.state(|state| state.confirmation.is_some()),
            _ => app.says("Copy path"),
        };

        assert!(is_open, "{menu}");

        // The menu closes first.
        app.press("escape");
        assert_eq!(app.messages(), 1, "{menu}");
        app.press("escape");
        assert_eq!(app.messages(), 0, "{menu}");
        assert_eq!(notice(&mut app), None, "{menu}");
    }
}

#[gpui_kit::test]
fn a_record_stays_complete_while_it_is_sent(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [
        saved(&app, "chart.png", NOON),
        saved(&app, "map.png", NOON - 60),
    ];
    let ids = open(&mut app, &records);

    app.click(at("history-row", ids[0]));
    app.click("upload-result");
    app.change(|desktop| desktop.show_page(Page::History));
    assert!(app.shows("remove-record"));
    assert!(!app.offers("remove-record"));
    assert!(!app.offers("delete-file"));

    app.press("delete");
    assert!(app.state(|state| state.confirmation.is_none()));
    assert_eq!(notice(&mut app), Some((RECORD_IS_SENT.to_owned(), true)));

    // It is only about this record.
    app.click(at("history-row", ids[1]));
    assert!(app.offers("remove-record"));
    assert!(app.offers("delete-file"));

    // It can still be looked at: the Capture page shows the same upload.
    app.click(at("history-row", ids[0]));
    app.press("enter");
    assert_eq!(app.state(|state| state.page), Page::Capture);
    assert!(app.offers("cancel-upload"));
}

#[gpui_kit::test]
fn a_failed_upload_is_seen_in_the_row_until_it_is_tried_again(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [saved(&app, "chart.png", NOON)];
    let ids = open(&mut app, &records);
    let row = at("history-row", ids[0]);

    assert_eq!(
        app.find("upload-result").label(),
        Some("Upload to img.fish")
    );

    app.change(|desktop| {
        let failure = Failure::new(FailureStage::Upload, "the host is asleep");

        desktop.state.failed_uploads.insert(ids[0], failure);
    });
    assert!(
        app.find(row.clone())
            .label()
            .is_some_and(|label| label.ends_with(", Upload failed"))
    );
    assert!(app.shows("upload-failure"));
    assert!(app.offers("remedy"));
    assert_eq!(app.find("upload-result").label(), Some("Try again"));

    // The bar of a small window has only room for the fact.
    app.resize((640., 460.));
    assert_eq!(
        app.find("record-status").description(),
        Some("The host is asleep.")
    );
    app.resize((1000., 680.));

    app.click("upload-result");
    assert!(app.test.jobs.try_recv().is_ok());
    app.change(|desktop| {
        desktop.state.failed_uploads.clear();
        desktop.show_page(Page::History);
    });
    assert!(
        !app.find(row)
            .label()
            .is_some_and(|label| label.contains("failed"))
    );
}

/// The refusal says nothing about the attempt before it.
#[gpui_kit::test]
fn a_refused_retry_does_not_hide_that_the_capture_may_be_public(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let mut record = saved(&app, "chart.png", NOON);

    record.mark_unanswered();
    let ids = open(&mut app, &[record]);
    let row = at("history-row", ids[0]);

    app.change(|desktop| {
        let failure = Failure::new(FailureStage::Upload, "the host is asleep");

        desktop.state.failed_uploads.insert(ids[0], failure);
    });
    assert_eq!(app.find("result-public").label(), Some("Upload failed"));
    assert_eq!(
        app.find("upload-failure").value(),
        Some("The host is asleep. An earlier attempt may have reached the host.")
    );
    assert!(
        app.find(row)
            .label()
            .is_some_and(|label| label.ends_with(", May be public"))
    );
}

#[gpui_kit::test]
fn a_picture_whose_file_was_deleted_becomes_a_tile_with_its_name(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = [shared(&app, "map.png", NOON)];
    let ids = open(&mut app, &records);
    let tile = at("history-tile", ids[0]);

    app.click_label("Grid");
    app.change(|desktop| {
        let history = &mut desktop.state.history;

        history.thumbnails.insert(ids[0], Picture::sample(640, 400));
    });
    assert!(!app.shows(tile.clone()), "the picture says enough");

    app.click(at("history-row", ids[0]));
    app.press("delete");
    app.click("confirmation-accept");
    app.answer_history();
    assert!(app.shows(tile));
}

/// What the controller said last, and whether something went wrong.
fn notice(app: &mut TestApp<'_>) -> Option<(String, bool)> {
    app.state(|state| {
        let notice = state.notice.as_ref()?;

        Some((notice.text.clone(), notice.failed))
    })
}
