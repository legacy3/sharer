//! What `ShareR` does without its window, on desktops with and without a tray.

use std::time::Instant;

use gpui_kit::TestAppContext;
use sharer::presentation::TRAY;

use super::{bar, click, explanation, on};
use crate::app::{
    desktop::{DesktopEvent, TrayIcon},
    state::SettingsSection,
};

#[gpui_kit::test]
fn a_desktop_without_a_tray_is_offered_nothing_that_needs_one(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    assert!(app.offers("keep-running"));
    assert_eq!(
        explanation(&mut app, "Start at login"),
        "Starts hidden, shortcuts work."
    );

    app.change(|desktop| {
        desktop.handle(DesktopEvent::Tray(TrayIcon::Unseen), Instant::now());
    });
    assert!(!app.offers("keep-running"));
    assert_eq!(
        explanation(&mut app, "Keep running when the window is closed"),
        format!("This desktop has no {TRAY}, so closing the window quits ShareR.")
    );
    assert_eq!(
        explanation(&mut app, "Start at login"),
        format!("Opens the window, because this desktop has no {TRAY}.")
    );
    assert_eq!(
        explanation(&mut app, "Show a notification after a capture"),
        "In a corner of the screen, while you work in another program."
    );
    // What was saved is none of its business: another desktop may have a tray.
    assert_eq!(bar(&mut app), None);
}

#[gpui_kit::test]
fn the_window_itself_can_end_the_application(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "quit-sharer");
    assert_eq!(app.effects(), ["Quit"]);
}

/// Its entry is the only one there can be, so the switch of this copy is off.
#[gpui_kit::test]
fn another_copy_that_starts_at_login_is_named(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    app.change(|desktop| {
        desktop.state.other_copy_at_login = Some("/opt/old tools/ShareR".into());
    });
    assert_eq!(
        explanation(&mut app, "Start at login"),
        "Another copy of ShareR in /opt/old tools starts at login. Turn this on to start this \
         one instead."
    );

    app.change(|desktop| desktop.state.other_copy_at_login = None);
    assert_eq!(
        explanation(&mut app, "Start at login"),
        "Starts hidden, shortcuts work."
    );
}
