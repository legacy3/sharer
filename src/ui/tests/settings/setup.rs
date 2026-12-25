//! From the settings into the setup, and back to where it was opened.

use gpui_kit::TestAppContext;
use sharer::config::{AppConfig, HistoryView, SettingsMode};

use super::{A_WHILE, click, draft, is_dirty, is_on, on};
use crate::{
    app::state::{SettingsSection, WizardStep},
    ui::tests::harness::TestApp,
};

/// Every way into the setup, with the answers to the question about the draft.
const WAYS: [(&str, &str, &str); 2] = [
    ("restart-setup", "save-and-restart", "discard-and-restart"),
    ("reset-settings", "save-and-reset", "discard-and-reset"),
];

fn whole_config(app: &mut TestApp<'_>) -> AppConfig {
    app.config(Clone::clone)
}

/// Leave the setup on the second step, where everything that would be saved is named.
fn cancel_the_review(app: &mut TestApp<'_>) {
    app.click("setup-continue");
    assert_eq!(
        app.state(|state| state.wizard.step),
        WizardStep::Review,
        "the saved answers are complete"
    );
    app.click("setup-cancel");
    assert!(!app.shows("setup"));
}

#[gpui_kit::test]
fn a_cancelled_setup_leads_back_to_its_button_and_changes_nothing(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let before = whole_config(&mut app);

    for (errand, ..) in WAYS {
        for by_key in [true, false] {
            click(&mut app, errand);
            assert!(!app.shows("unsaved-question"), "there is no draft");
            assert!(app.shows("setup"));
            assert!(!app.offers("settings-content"));

            if by_key {
                app.press("escape");
            } else {
                cancel_the_review(&mut app);
            }

            assert!(!app.shows("setup"));
            assert!(app.shows("settings-content"));
            assert!(!is_dirty(&mut app));
            assert!(!app.shows("save-bar"));
            assert!(!app.shows("news"), "Cancel is no news");
            assert_eq!(whole_config(&mut app), before);
            assert_eq!(app.find(errand).focused(), Some(true));
        }
    }
}

#[gpui_kit::test]
fn a_draft_that_was_saved_is_what_the_setup_starts_from(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let mut plays = app.config(|config| config.behavior.completion_sound);

    for (errand, save, _) in WAYS {
        plays = !plays;
        click(&mut app, "sound");
        click(&mut app, errand);
        click(&mut app, save);
        assert!(app.shows("setup"));
        assert_eq!(app.config(|config| config.behavior.completion_sound), plays);

        // Cancel takes back what the setup would do, and not what was saved before it.
        cancel_the_review(&mut app);
        assert_eq!(is_on(&mut app, "sound"), plays);
        assert!(!is_dirty(&mut app));
        assert!(!app.shows("unsaved-question"));
        assert_eq!(app.find(errand).focused(), Some(true));
    }
}

#[gpui_kit::test]
fn a_draft_that_was_dropped_is_gone_after_the_setup(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let before = whole_config(&mut app);

    for (errand, _, discard) in WAYS {
        click(&mut app, "sound");
        click(&mut app, errand);
        click(&mut app, discard);
        assert!(app.shows("setup"));

        cancel_the_review(&mut app);
        assert!(!is_dirty(&mut app));
        assert_eq!(whole_config(&mut app), before);
        assert_eq!(draft(&mut app, Clone::clone), before);

        // The bar still says what became of the draft, and then it leaves.
        app.cx.executor().advance_clock(A_WHILE);
        app.settle();
        assert!(!app.shows("save-bar"));
    }
}

#[gpui_kit::test]
fn a_finished_setup_is_seen_in_the_page_that_it_returns_to(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let is_silent = !app.config(|config| config.behavior.completion_sound);

    click(&mut app, "restart-setup");
    app.click("setup-continue");
    app.click("setup-sound");
    app.click("setup-finish");
    assert!(!app.shows("setup"));
    assert_eq!(is_on(&mut app, "sound"), is_silent);
    assert!(!is_dirty(&mut app));
    assert!(app.shows("news"));
    assert_eq!(app.find("restart-setup").focused(), Some(true));
}

/// A reset saves the defaults and empties the page of everything that belonged to the old ones.
#[gpui_kit::test]
fn a_finished_reset_shows_the_defaults(cx: &mut TestAppContext) {
    let mut app = super::configured(cx, SettingsSection::General, |config| {
        config.settings_mode = SettingsMode::Advanced;
        config.history_view = HistoryView::Pictures;
        config.behavior.copy_link_after_upload = false;
        config.uploader_credentials.sul = "fake-key".to_owned();
    });
    let defaults = AppConfig::default();

    assert!(!is_on(&mut app, "copy-link"));

    click(&mut app, "reset-settings");
    app.click("setup-continue");
    assert!(app.shows("setup-changes"));
    app.click("setup-finish");
    assert!(!app.shows("setup"));

    let after = whole_config(&mut app);

    assert_eq!(after.settings_mode, defaults.settings_mode);
    assert!(is_on(&mut app, "copy-link"));
    assert_eq!(after.uploader_credentials.sul, "fake-key");
    assert_eq!(after.history_view, HistoryView::Pictures);
    assert!(!is_dirty(&mut app));
    assert!(app.shows("news"));
    assert_eq!(app.find("reset-settings").focused(), Some(true));
}

/// The band that tells how the setup ended rises from the lower edge.
#[gpui_kit::test]
fn the_button_is_not_covered_by_what_became_of_the_setup(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    for size in [(1000., 680.), (640., 460.)] {
        click(&mut app, "reset-settings");
        app.resize(size);
        app.press("enter");
        app.press("enter");
        assert!(!app.shows("setup"));

        for _ in 0..60 {
            app.frame();
        }

        let button = app.find("reset-settings").bounds();
        let band = app.find("news").bounds();

        assert!(button.bottom() < band.top(), "{size:?}");

        app.click("close-news");
        app.resize((1000., 680.));
    }
}
