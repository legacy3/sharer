//! The shell: navigation, focus, layers, messages, and what is left after closing.

use std::time::Duration;

use gpui_kit::{
    Bounds, ExternalPaths, FileDropEvent, InputEvent as _, MouseExitEvent, TestAppContext,
    WindowBounds,
    component::{ActiveTheme as _, ThemeMode},
    point, px, size,
    test::TestWindowExt as _,
    white,
};
use sharer::{history::HistoryEntry, presentation::by_system, upload::UploaderKind};

use super::harness::{SEARCH, TestApp, uploaded, uploading};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{
            Latest, NoticeArea, Page, SettingsSection, ShortcutSlot, Status, Tone, Warning, Work,
        },
    },
    ui::{Legibility, motion, theme::Palette as _, window_options, words},
};

const HISTORY: &str = by_system("cmd-2", "ctrl-2");
const SETTINGS: &str = by_system("cmd-3", "ctrl-3");
const CAPTURE: &str = by_system("cmd-1", "ctrl-1");

/// The kit counts the tabs. The arrow keys go from one to the next.
const CURRENT_TAB: &str = "0";

fn page(app: &mut TestApp<'_>) -> Page {
    app.state(|state| state.page)
}

#[gpui_kit::test]
fn the_window_opens_where_it_was(cx: &mut TestAppContext) {
    let _bench = TestApp::open(cx);

    let main = cx.update(|cx| cx.primary_display()).unwrap();
    let place = Bounds::new(point(px(700.), px(300.)), size(px(900.), px(600.)));
    let opening = |display: &str, is_maximized: bool| {
        let placement = serde_json::from_value(serde_json::json!({
            "display": display,
            "is_maximized": is_maximized,
            "place": { "left": 700, "top": 300, "width": 900, "height": 600 },
        }))
        .unwrap();
        let options = cx.update(|cx| window_options(true, Some(&placement), cx));

        (options.display_id, options.window_bounds.unwrap())
    };
    let name = main.uuid().unwrap().to_string();

    assert_eq!(
        opening(&name, false),
        (Some(main.id()), WindowBounds::Windowed(place))
    );
    assert_eq!(
        opening(&name, true),
        (Some(main.id()), WindowBounds::Maximized(place))
    );

    // Its display is not connected any more.
    let (display, bounds) = opening("another", false);

    assert_eq!(display, None);
    assert_eq!(bounds.get_bounds().center(), main.bounds().center());
}

#[gpui_kit::test]
fn shortcuts_and_tabs_change_the_page(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.press(HISTORY);
    assert_eq!(page(&mut app), Page::History);
    assert!(app.shows("history-title"));

    app.press(SETTINGS);
    assert!(app.shows("settings-title"));
    assert!(!app.shows("history-title"));

    app.press(CAPTURE);
    assert!(app.shows("deck"));

    app.click_label("History");
    assert_eq!(page(&mut app), Page::History);
}

#[gpui_kit::test]
fn the_search_shortcut_leads_to_the_history(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.press(SEARCH);

    assert_eq!(page(&mut app), Page::History);
}

#[gpui_kit::test]
fn the_focus_goes_through_the_window_in_reading_order(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let mut order = Vec::new();

    for _ in 0..7 {
        app.press("tab");
        order.push(app.focused().pop().unwrap_or_default());
    }

    assert_eq!(
        order,
        [
            CURRENT_TAB,
            "destination",
            "capture-region",
            "capture-screen",
            "record-region",
            "upload-clipboard",
            "upload-file"
        ]
    );
}

#[gpui_kit::test]
fn the_focus_stays_in_the_page_when_its_element_goes(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    app.change(|desktop| desktop.state.page = Page::Capture);

    for _ in 0..4 {
        app.press("tab");
    }

    let first = app.focused().pop();

    assert_ne!(first.as_deref(), Some(CURRENT_TAB));

    // The button with the focus belongs to the result, and the result is gone.
    app.change(|desktop| desktop.state.latest = Latest::default());
    app.press("tab");

    assert_eq!(app.focused().pop().as_deref(), Some("capture-region"));
}

#[gpui_kit::test]
fn a_shortcut_leads_out_of_the_navigation(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.press("tab");
    assert_eq!(app.focused().pop().as_deref(), Some(CURRENT_TAB));

    app.press(HISTORY);
    app.press(CAPTURE);
    app.press("tab");

    assert_eq!(app.focused().pop().as_deref(), Some("capture-region"));
}

#[gpui_kit::test]
fn a_question_starts_on_cancel_and_escape_means_no(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for key in ["enter", "escape"] {
        app.show_uploaded_capture();
        app.change(|desktop| {
            "https://files.example/delete".clone_into(&mut desktop.state.latest.receipt.delete_url);
        });
        app.click("open-deletion-page");

        assert!(app.shows("confirmation-accept"));
        assert_eq!(app.find("confirmation-cancel").focused(), Some(true));

        app.press(key);

        assert!(app.state(|state| state.confirmation.is_none()));
        assert!(app.state(|state| state.notice.is_none()));
    }
}

#[gpui_kit::test]
fn the_setup_takes_over_until_it_is_left(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| config.behavior.onboarding_complete = false);

    assert!(app.shows("setup-title"));
    assert!(!app.shows("navigation"));

    app.press(HISTORY);
    assert_eq!(page(&mut app), Page::Capture);

    app.press("enter");
    app.press("enter");
    assert!(!app.shows("setup-title"));
    assert!(app.shows("deck"));
}

#[gpui_kit::test]
fn a_result_is_told_once_where_it_is_not_visible(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.press(HISTORY);
    app.show_uploaded_capture();
    assert!(!app.shows("show-capture"), "its row may be on the way");
    app.answer_history();
    assert!(app.shows("show-capture"));

    app.click("show-capture");
    assert_eq!(page(&mut app), Page::Capture);

    app.press(HISTORY);
    app.wait(Duration::from_secs(1));
    assert!(!app.shows("show-capture"));

    app.reopen();
    app.press(HISTORY);
    assert!(!app.shows("show-capture"));
}

#[gpui_kit::test]
fn the_same_failure_twice_is_told_twice(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Custom;
        config.uploader_url.clear();
    });

    for _ in 0..2 {
        app.press(HISTORY);
        app.change(Desktop::upload_clipboard);
        assert!(app.shows("show-capture"));

        // What is added to an event is no event of its own.
        app.click("show-capture");
        app.press(HISTORY);
        app.wait(Duration::from_secs(1));
        app.change(|desktop| {
            desktop.warn(Warning::note("No secure place for passwords was found."));
        });
        assert!(!app.shows("show-capture"));
    }
}

#[gpui_kit::test]
fn a_failed_capture_can_be_read_after_the_settings_have_changed(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Custom;
        config.uploader_url.clear();
    });

    app.press(HISTORY);
    app.change(Desktop::upload_clipboard);
    assert!(app.shows("show-capture"));
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.recording_fps = 24);
        desktop.save_settings();
    });
    app.wait(Duration::from_secs(1));
    assert!(app.shows("show-capture"));
}

#[gpui_kit::test]
fn the_capture_page_tells_failures_itself(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop.tell(uploaded());
        desktop.notify(NoticeArea::Latest, "The file is gone", true);
    });
    assert!(app.shows("failed-action"));
    assert!(!app.shows("show-capture"));

    app.click("strip-dismiss");
    assert!(!app.shows("failed-action"));
    assert!(app.state(|state| state.notice.is_none()));
}

#[gpui_kit::test]
fn running_work_is_visible_on_the_other_pages(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| desktop.state.work = uploading());
    assert!(!app.shows("running-work"));

    app.press(HISTORY);
    assert_eq!(app.find("running-work").label(), Some("Uploading 40%"));

    app.click("running-work");
    assert_eq!(page(&mut app), Page::Capture);
}

/// Writing a capture takes a few frames, and words that come and go within them look like a fault.
#[gpui_kit::test]
fn a_moment_of_work_is_not_worth_a_word(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for work in [Work::Saving, Work::Encoding] {
        app.show_saved_capture();
        app.change(|desktop| {
            desktop.tell(Status::new(Tone::Working, "Saving capture\u{2026}", ""));
            desktop.state.work = work.clone();
        });
        assert!(!app.shows("work-title") && !app.shows("result-name"));
        assert!(app.offers("capture-region"));

        // The key is up, and there is nothing that it could do.
        app.click("capture-region");
        assert_eq!(app.state(|state| state.work.clone()), work);
        app.press(HISTORY);
        assert!(!app.shows("running-work"));

        app.wait(motion::MOMENT);
        assert_eq!(app.find("running-work").label(), Some("Saving capture"));
        app.click("running-work");
        assert_eq!(app.find("work-title").label(), Some("Saving capture"));
        assert!(!app.offers("capture-region"));

        app.change(|desktop| desktop.state.work = Work::Idle);
        assert!(app.shows("result-name") && app.offers("capture-region"));
    }
}

#[gpui_kit::test]
fn the_destination_can_be_changed_while_a_job_runs(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| desktop.state.work = uploading());
    app.click("destination");
    app.click_label("Upload right away: public on Litterbox, 3 days");

    let label = app.find("destination").label().map(ToOwned::to_owned);

    assert_eq!(label.as_deref(), Some("New captures: public on Litterbox"));
}

#[gpui_kit::test]
fn a_menu_that_a_key_has_opened_begins_with_the_current_choice(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for _ in 0..20 {
        if app.is_focused("destination") {
            break;
        }

        app.press("tab");
    }

    assert_eq!(app.find("destination").expanded(), Some(false));

    app.press("enter");
    assert_eq!(app.find("destination").expanded(), Some(true));
    app.press("down");
    app.press("enter");
    assert_eq!(app.find("destination").expanded(), Some(false));
    assert!(app.is_focused("destination"));
    assert!(app.config(|config| config.behavior.auto_upload_captures));

    // Pressed twice, the key changes nothing.
    app.press("space");
    app.press("enter");
    assert!(app.config(|config| config.behavior.auto_upload_captures));

    app.press("space");
    app.press("home");
    app.press("enter");
    assert!(app.config(|config| !config.behavior.auto_upload_captures));

    // With the mouse nothing is chosen before the pointer is there.
    app.click("destination");
    app.press("enter");
    assert!(app.config(|config| !config.behavior.auto_upload_captures));
}

#[gpui_kit::test]
fn a_host_that_is_not_set_up_is_not_called_public(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let test = &app.test;

    app.cx.update(|cx| test.retire_host(UploaderKind::Uguu, cx));

    // A small window shows less of the name, and a screen reader says all of it.
    for width in [1000., 640.] {
        app.resize((width, 460.));

        let spoken = app.find("destination").label().map(ToOwned::to_owned);

        assert_eq!(spoken.as_deref(), Some("New captures: host not set up"));
    }

    // Uploads are on already, and the entry still leads to what is missing.
    app.click("destination");
    app.click_label("Upload right away: set up a host first\u{2026}");
    assert_eq!(page(&mut app), Page::Settings);
    assert_eq!(
        app.state(|state| state.settings.section),
        SettingsSection::Upload
    );
}

#[gpui_kit::test]
fn a_dropped_file_is_uploaded_unless_something_runs(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let file = app.test.file("notes.txt");
    let drop = |app: &mut TestApp<'_>| {
        let position = point(px(400.), px(300.));
        let paths = ExternalPaths([file.clone()].into_iter().collect());

        app.with(|window, cx| {
            for event in [
                FileDropEvent::Entered { position, paths },
                FileDropEvent::Submit { position },
            ] {
                window.dispatch_event(event.to_platform_input(), cx);
                window.render_frame(cx);
            }
        });
        app.settle();
        app.test.jobs.try_recv().is_ok()
    };

    assert!(drop(&mut app));
    assert!(!drop(&mut app), "the first upload still runs");

    app.change(|desktop| {
        desktop.state.work = Work::Idle;
        desktop.show_page(Page::History);
    });
    assert!(drop(&mut app), "every page takes files");
}

#[gpui_kit::test]
fn files_above_the_page_learn_what_dropping_them_does(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let file = app.test.file("notes.txt");
    let enter = |app: &mut TestApp<'_>, (x, y), count| {
        let paths = ExternalPaths(vec![file.clone(); count].into_iter().collect());
        let position = point(px(x), px(y));

        app.with(|window, cx| {
            let event = FileDropEvent::Entered { position, paths };

            window.dispatch_event(event.to_platform_input(), cx);
        });
        app.settle();
    };
    let leave = |app: &mut TestApp<'_>| {
        app.with(|window, cx| {
            window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
        });
        app.settle();
    };
    let on_page = (400., 300.);

    assert!(!app.shows(CURTAIN));
    enter(&mut app, on_page, 1);
    assert!(curtain(&mut app).starts_with("Drop to upload to Litterbox."));

    // Several at once are refused, and that is said before somebody lets go of them.
    leave(&mut app);
    enter(&mut app, on_page, 2);
    assert!(curtain(&mut app).starts_with("Drop a single file."));

    // They leave without having been dropped.
    leave(&mut app);
    assert!(!app.shows(CURTAIN));
    assert!(app.with(|window, _| window.mouse_position().x < px(0.)));

    // The title bar takes no files.
    enter(&mut app, (400., 10.), 1);
    assert!(!app.shows(CURTAIN));

    app.change(|desktop| {
        desktop.state.settings.uploader_ready = false;
        desktop.show_page(Page::History);
    });
    enter(&mut app, on_page, 1);
    assert_eq!(
        curtain(&mut app),
        "Choose a host first. Nothing is uploaded."
    );
}

const CURTAIN: &str = "drop-curtain";

fn curtain(app: &mut TestApp<'_>) -> String {
    app.find(CURTAIN).label().unwrap().to_owned()
}

#[gpui_kit::test]
fn nothing_keeps_a_closed_window_alive(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    app.press(HISTORY);
    app.press(SETTINGS);
    app.press(CAPTURE);
    app.change(|desktop| desktop.state.work = uploading());
    let view = app.view();

    app.close();
    assert!(view.upgrade().is_none());

    app.cx.update(|cx| shell::act(cx, Desktop::window_shown));
}

#[gpui_kit::test]
fn larger_text_gets_the_room_it_needs(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.resize((1720., 1050.));

    let height = app.find("deck").bounds().size.height;

    app.prefer(Legibility {
        text: 1.5,
        ..Legibility::default()
    });
    assert_eq!(app.find("deck").bounds().size.height, height * 1.5);

    // This is the smallest window with such a text.
    app.resize((960., 690.));

    let deck = app.find("deck").bounds();

    for key in ["capture-region", "capture-screen", "upload-file"] {
        let key = app.find(key).bounds();

        assert!(key.top() >= deck.top() && key.bottom() <= deck.bottom());
        assert!(key.right() <= deck.right());
    }
}

#[gpui_kit::test]
fn a_contrast_theme_decides_about_light_and_dark(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let page = |app: &mut TestApp<'_>| {
        app.with(|_, cx| (cx.theme().mode, cx.tk().chassis == white(), cx.tk().ink))
    };

    app.prefer(Legibility {
        is_high_contrast: true,
        ..Legibility::default()
    });
    assert_eq!(page(&mut app).0, ThemeMode::Light);
    assert!(page(&mut app).1);

    app.prefer(Legibility {
        is_high_contrast: true,
        contrast_mode: Some(ThemeMode::Dark),
        ..Legibility::default()
    });
    assert_eq!(page(&mut app).0, ThemeMode::Dark);
    assert_eq!(page(&mut app).2, white());

    app.prefer(Legibility::default());
    assert_eq!(page(&mut app).0, ThemeMode::Light);
    assert!(!page(&mut app).1);
}

#[gpui_kit::test]
fn nothing_answers_a_pointer_that_has_left_the_window(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.with(|window, cx| window.hover("capture-screen", cx));
    app.settle();

    let key = app.find("capture-screen").bounds();

    assert!(app.with(|window, _| key.contains(&window.mouse_position())));

    let left = MouseExitEvent {
        position: key.center(),
        ..MouseExitEvent::default()
    };

    app.with(|window, cx| window.dispatch_event(left.to_platform_input(), cx));
    app.settle();

    let place = app.with(|window, _| window.mouse_position());

    assert!(place.x < px(0.) && place.y < px(0.), "{place:?}");
}

/// The pointer rests on a key while a capture that somebody has started elsewhere ends.
#[gpui_kit::test]
fn a_tooltip_does_not_outlive_what_it_says(cx: &mut TestAppContext) {
    /// The kit gives it this id, and only the tree has it.
    const TOOLTIP: &str = "tooltip-popup";

    let mut app = TestApp::open(cx);
    let rest_on = |app: &mut TestApp<'_>, key: &str| {
        app.with(|window, cx| window.hover(key.to_owned(), cx));
        app.wait(Duration::from_secs(2));
    };

    app.resize((640., 460.));
    app.change(|desktop| desktop.state.work = Work::Saving);
    app.wait(motion::MOMENT);
    rest_on(&mut app, "capture-screen");
    assert!(app.tells_screen_reader(TOOLTIP));
    assert_eq!(
        app.find("capture-screen").description(),
        Some("Wait until this capture is finished")
    );

    app.change(|desktop| desktop.state.work = Work::Idle);
    app.frame();
    assert!(!app.tells_screen_reader(TOOLTIP));

    // The next look finds the shortcut, which has no room on a key of a small window.
    rest_on(&mut app, "capture-region");
    rest_on(&mut app, "capture-screen");

    let keys = app.config(|config| words::saved_shortcut(config, ShortcutSlot::Screen));
    let key = app.find("capture-screen");

    assert!(app.tells_screen_reader(TOOLTIP));
    assert_eq!(key.label(), Some("Full screen"));
    assert_eq!(key.description(), keys.as_deref());
}

#[gpui_kit::test]
fn a_screen_reader_keeps_the_page_while_only_the_title_bar_changes(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let records = ["red.png", "green.png"]
        .map(|name| HistoryEntry::local(name.to_owned(), 2048, name.as_ref()));

    app.test.archive(&records);
    app.change(Desktop::retry_history);
    app.answer_history();
    app.simulate_screen_reader();

    for (page, words) in [
        (Page::History, "green.png"),
        (Page::Settings, "Settings sections"),
    ] {
        app.change(|desktop| desktop.show_page(page));
        assert!(app.tells_screen_reader(words), "{page:?}");

        // Only what is around the page changes.
        // The test itself draws no frame, because that would draw the page as well.
        for _ in 0..2 {
            let view = app.view();

            view.update(app.cx, |_, cx| cx.notify()).unwrap();
            assert!(app.tells_screen_reader(words), "{page:?}");
        }
    }
}
