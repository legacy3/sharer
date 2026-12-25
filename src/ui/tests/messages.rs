//! Messages, and everything that decides where they stand and when they leave.

use std::time::Duration;

use gpui_kit::{TestAppContext, px, test::TestWindowExt as _};

use sharer::{presentation::by_system, upload::UploaderKind};

use super::harness::{SEARCH, TestApp};
use crate::{
    app::{
        desktop::Desktop,
        state::{NoticeArea, Page, Status, Tone, UploadWork, Work},
    },
    ui::theme::layout,
};

const SHOW_CAPTURE: &str = by_system("cmd-1", "ctrl-1");
const SHOW_HISTORY: &str = by_system("cmd-2", "ctrl-2");
const SHOW_SETTINGS: &str = by_system("cmd-3", "ctrl-3");
/// Longer than every movement, and shorter than the time that a message stays.
const A_WHILE: Duration = Duration::from_secs(1);
/// Longer than a message stays that leaves by itself.
const READ: Duration = Duration::from_secs(7);

fn show(app: &mut TestApp<'_>, page: Page) {
    app.change(|desktop| desktop.show_page(page));
}

fn tell(app: &mut TestApp<'_>, status: Status) {
    app.change(|desktop| desktop.tell(status));
}

fn not_reachable() -> Status {
    Status::new(Tone::Failure, "Folder not opened", "The disk is gone.")
}

fn refuse(app: &mut TestApp<'_>, text: &str) {
    app.change(|desktop| desktop.notify(NoticeArea::History, text, true));
}

/// The history lifts messages above its bar, and the settings show them in a band.
#[gpui_kit::test]
fn an_unread_message_changes_its_place_with_the_page(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.resize((640., 460.));
    show(&mut app, Page::History);
    tell(&mut app, not_reachable());
    assert_eq!(app.messages(), 1);

    show(&mut app, Page::Settings);
    assert!(app.shows("news"));
    assert_eq!(app.messages(), 0);

    show(&mut app, Page::History);
    assert_eq!(app.messages(), 1);

    // The Capture page has no bar at its edge, and tells about captures itself.
    show(&mut app, Page::Capture);
    assert_eq!(app.messages(), 0);

    show(&mut app, Page::History);
    assert_eq!(app.messages(), 0, "it was read");
}

/// A menu lies below the messages that float, but never below the band.
#[gpui_kit::test]
fn a_menu_leaves_the_band_of_the_settings_alone(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    show(&mut app, Page::Settings);
    tell(&mut app, not_reachable());
    assert!(app.shows("news"));

    app.click("destination");
    app.wait(A_WHILE);

    assert!(app.says("Upload settings"));
    assert!(app.shows("news"));
}

#[gpui_kit::test]
fn a_reason_to_wait_leaves_the_band_by_itself(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    show(&mut app, Page::Settings);
    app.change(|desktop| desktop.state.work = Work::Uploading(UploadWork::default()));
    app.change(|desktop| {
        desktop.ask_to_wait(NoticeArea::History, "or cancel it first");
    });
    assert!(app.shows("news"));

    app.wait(READ);
    app.wait(A_WHILE);
    assert!(!app.shows("news"));
    assert_eq!(app.state(|state| state.notice.clone()), None);

    // What went wrong stays until somebody has closed it.
    refuse(&mut app, "Could not open the folder: the disk is gone");
    app.wait(READ);
    app.wait(A_WHILE);
    assert!(app.shows("news"));
}

/// The setup covers the page, and with it everything that was told about it.
#[gpui_kit::test]
fn the_setup_takes_the_answers_to_the_page_away(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for page in [Page::History, Page::Settings] {
        show(&mut app, page);
        tell(&mut app, not_reachable());
        refuse(&mut app, "Could not open the folder: the disk is gone");
        assert!(app.messages() == 2 || app.shows("news"));

        app.change(Desktop::restart_setup);
        assert_eq!(app.messages(), 0);
        assert_eq!(app.state(|state| state.notice.clone()), None);

        app.press("escape");
        assert_eq!(app.messages(), 0);
        assert!(!app.shows("news"), "nobody waits for the answer any more");
    }
}

/// The setup cannot tell what became of a capture, and its buttons stay free.
#[gpui_kit::test]
fn news_about_a_capture_stand_above_the_buttons_of_the_setup(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Custom;
        config.uploader_url.clear();
    });

    app.resize((640., 460.));
    show(&mut app, Page::Settings);
    app.change(Desktop::upload_clipboard);
    assert!(app.shows("news"));
    assert_eq!(app.messages(), 0);

    // The band is covered together with the page.
    app.change(Desktop::restart_setup);
    assert_eq!(app.messages(), 1);

    let message = app.find("show-capture").bounds();
    let buttons = app.find("setup-bar").bounds();

    assert!(message.bottom() < buttons.top());

    app.press("escape");
    assert_eq!(app.messages(), 0);
    assert!(app.shows("news"));

    // The bar of the history decides again.
    show(&mut app, Page::History);
    assert_eq!(app.messages(), 1);

    let lower_edge = app.find("status-message").bounds().bottom();

    assert_eq!(px(460.) - lower_edge, layout::MESSAGE);
}

/// Whoever reads a message with the keyboard gets on from there, and back.
#[gpui_kit::test]
fn the_keys_of_the_window_work_while_a_message_has_the_focus(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let refused = "Could not open the folder: the disk is gone";
    let press = |app: &mut TestApp<'_>, key: &str| {
        app.press(SHOW_HISTORY);
        refuse(app, refused);
        app.tab_to("close-message");
        app.press(key);
        app.state(|state| state.page)
    };

    assert_eq!(press(&mut app, SHOW_SETTINGS), Page::Settings);
    assert_eq!(press(&mut app, SHOW_CAPTURE), Page::Capture);
    assert_eq!(press(&mut app, SEARCH), Page::History);
    assert!(!app.is_focused("close-message"));
    assert_eq!(app.messages(), 1);
}

#[gpui_kit::test]
fn escape_closes_the_newest_message_and_the_focus_goes_back(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    show(&mut app, Page::History);
    tell(&mut app, not_reachable());
    refuse(&mut app, "Could not open the folder: the disk is gone");
    assert_eq!(app.messages(), 2);

    // Neither covers the other, and each of them can be read as one thing.
    let older = app.find("status-message").bounds();
    let newer = app.find("notice-message").bounds();

    assert!(older.bottom() < newer.top());
    assert!(app.says("Folder not opened. The disk is gone."));

    app.tab_to("destination");
    app.press("escape");
    assert!(!app.shows("notice-message"));
    assert!(app.shows("status-message"));
    assert_eq!(app.state(|state| state.notice.clone()), None);
    assert!(app.is_focused("destination"));

    let close = app.find("close-message").bounds();

    assert!(close.size.width >= px(24.) && close.size.height >= px(24.));

    // The focus was in the page before.
    app.tab_to("close-message");
    app.press("shift-tab");
    let before = app.focused();

    app.press("tab");
    assert!(app.is_focused("close-message"));
    app.press("escape");
    assert_eq!(app.messages(), 0);
    assert_eq!(app.focused(), before);
}

/// Nothing is taken away from somebody who is about to use it.
#[gpui_kit::test]
fn good_news_waits_for_whoever_points_at_it_or_goes_there(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let good = || Status::new(Tone::Success, "Settings saved", "They work at once.");

    show(&mut app, Page::History);
    tell(&mut app, good());
    app.wait(READ);
    assert_eq!(app.messages(), 0);

    tell(&mut app, good());
    app.with(|window, cx| window.hover("status-message", cx));
    app.wait(READ);
    assert_eq!(app.messages(), 1);
    app.with(|window, cx| window.hover("destination", cx));
    app.wait(READ);
    assert_eq!(app.messages(), 0);

    tell(&mut app, good());
    app.tab_to("close-message");
    app.wait(READ);
    assert_eq!(app.messages(), 1);
    app.press("tab");
    app.wait(READ);
    assert_eq!(app.messages(), 0);
}

/// A capture takes the window away, and another one takes its place.
#[gpui_kit::test]
fn what_went_wrong_is_still_there_in_the_next_window(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    show(&mut app, Page::History);
    tell(&mut app, not_reachable());
    app.hide_during(|_| ());
    assert_eq!(app.messages(), 1);
}
