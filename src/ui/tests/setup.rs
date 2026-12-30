//! The first run, and the setup that was opened again.

use gpui_kit::{
    App, ElementId, InputEvent as _, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, Window,
    point, px,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use sharer::{
    config::AppConfig,
    upload::{LitterboxRetention, UploaderKind},
};

use super::harness::{TestApp, words};
use crate::{
    app::{
        desktop::Desktop,
        state::{Page, Wizard, WizardStep, Work},
    },
    tray::TrayAction,
};

const ADDRESS: &str = "https://uploads.example/upload";

fn first_run(cx: &mut TestAppContext) -> TestApp<'_> {
    TestApp::open_with(cx, |config| config.behavior.onboarding_complete = false)
}

fn wizard<R>(app: &mut TestApp<'_>, read: impl FnOnce(&Wizard) -> R) -> R {
    app.state(|state| read(&state.wizard))
}

fn step(app: &mut TestApp<'_>) -> WizardStep {
    wizard(app, |wizard| wizard.step)
}

/// What the setup says about new captures below the example.
fn summary(app: &mut TestApp<'_>) -> String {
    app.find("setup-summary")
        .label()
        .unwrap_or_default()
        .to_owned()
}

/// Click something in the list of the first step, and turn the wheel before if necessary.
fn choose(app: &mut TestApp<'_>, id: &'static str) {
    let target = app.find(id).bounds();
    let list = app.find("setup-destination-page").bounds();

    if target.top() < list.top() || target.bottom() > list.bottom() {
        turn_wheel(app, list.center().y - target.center().y);
    }

    // A part that has just opened takes its place in the next frame.
    app.settle();
    app.click(id);
}

/// List every host and choose one that has to be told something.
fn choose_with_account(app: &mut TestApp<'_>, id: &'static str) {
    choose(app, "setup-upload");
    choose(app, "setup-more-hosts");
    choose(app, id);
}

/// Let the time of the test pass, with some frames of whatever moves.
fn wait(app: &mut TestApp<'_>) {
    for _ in 0..60 {
        app.frame();
    }
}

/// One click of a series, which a plain click is not.
pub(super) fn click(
    window: &mut Window,
    position: Point<Pixels>,
    click_count: usize,
    cx: &mut App,
) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    let down = MouseDownEvent {
        button,
        position,
        modifiers,
        click_count,
        first_mouse: false,
    };
    let up = MouseUpEvent {
        button,
        position,
        modifiers,
        click_count,
    };

    window.dispatch_event(down.to_platform_input(), cx);
    window.dispatch_event(up.to_platform_input(), cx);
}

/// Turn the wheel over the list of the first step.
fn turn_wheel(app: &mut TestApp<'_>, way: Pixels) {
    app.with(|window, cx| {
        let turn = ScrollEvent {
            position: window.find("setup-destination-page").bounds().center(),
            delta: ScrollDelta::Pixels(point(px(0.), way)),
            ..ScrollEvent::default()
        };

        window.dispatch_event(turn.to_platform_input(), cx);
    });
    app.settle();
}

/// Everything that could be read or heard in the last frame.
fn says(app: &mut TestApp<'_>, text: &str) -> bool {
    app.with(|window, _| words(window))
        .iter()
        .any(|words| words.contains(text))
}

#[gpui_kit::test]
fn enter_alone_leads_to_the_first_capture(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    assert!(app.is_focused("setup-local"));
    assert!(
        !app.shows("setup-hosts-title"),
        "nothing asks for a host yet"
    );

    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);
    assert!(app.is_focused("setup-title"));

    app.press("enter");
    assert!(!app.shows("setup"));
    assert!(app.shows("deck"));
    assert_eq!(app.state(|state| state.page), Page::Capture);
    assert_ne!(app.focused(), [""; 0], "the keyboard has a place");

    let (is_complete, uploads, saves) = app.config(|config| {
        let behavior = &config.behavior;

        (
            behavior.onboarding_complete,
            behavior.auto_upload_captures,
            behavior.save_captures,
        )
    });

    assert!(is_complete);
    assert!(!uploads, "nobody agreed to uploads");
    assert!(saves);
}

/// A page behind the setup must not even flash up, whatever the first frame costs.
#[gpui_kit::test]
fn the_first_frame_is_the_setup(cx: &mut TestAppContext) {
    let mut app = TestApp::first_frame(cx, |config| {
        config.behavior.onboarding_complete = false;
    });

    assert!(app.shows("setup"));
    assert!(!app.shows("deck"));
    assert!(!app.shows("navigation"), "nobody can leave the setup");

    let start = app.find("setup-title").bounds();

    app.frame();
    assert_eq!(app.find("setup-title").bounds(), start, "nothing moves in");
    assert!(app.is_focused("setup-local"));
}

#[gpui_kit::test]
fn a_double_click_answers_only_one_step(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.behavior.onboarding_complete = false;
        config.behavior.completion_sound = true;
    });
    let double_click = |app: &mut TestApp<'_>, id: &'static str| {
        let place = app.find(id).bounds().center();

        // The second half finds what the first half has left there.
        for click_count in 1..=2 {
            app.with(|window, cx| click(window, place, click_count, cx));
            app.settle();
        }
    };

    double_click(&mut app, "setup-continue");
    assert!(app.shows("setup"));
    assert_eq!(step(&mut app), WizardStep::Review);

    app.click("setup-finish");
    assert!(!app.shows("setup"));

    // A reset would cost more than the look at the last step.
    app.change(Desktop::reset_settings);
    double_click(&mut app, "setup-continue");
    assert!(app.shows("setup"));
    assert!(app.config(|config| config.behavior.completion_sound));
}

#[gpui_kit::test]
fn the_steps_answer_when_they_have_arrived(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);

    app.press("enter");
    app.click("setup-finish");
    app.click("setup-back");

    let edge = app.find("setup-finish").bounds().right();

    // The new answers slide in, and their buttons with them.
    while app.find("setup-host-change").bounds().center().x > edge {
        app.frame();
    }

    app.click("setup-host-change");
    assert!(app.shows("setup"));
    assert_eq!(step(&mut app), WizardStep::Review);

    wait(&mut app);
    app.click("setup-back");
    assert_eq!(step(&mut app), WizardStep::Destination);

    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Destination);

    wait(&mut app);
    app.press("enter");
    wait(&mut app);
    app.press("enter");
    wait(&mut app);
    assert!(!app.shows("setup"));
}

#[gpui_kit::test]
fn a_held_enter_answers_only_once(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.press("enter");
    app.with(|window, cx| {
        let repeated = KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held: true,
            prefer_character_input: false,
        };

        window.dispatch_event(repeated.to_platform_input(), cx);
    });
    app.settle();

    assert!(app.shows("setup"));
    assert_eq!(step(&mut app), WizardStep::Review);
}

#[gpui_kit::test]
fn uploads_have_to_be_chosen(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    assert!(summary(&mut app).contains("Not public"));

    app.click("setup-upload");
    assert_eq!(
        wizard(&mut app, |wizard| (
            wizard.provider,
            wizard.draft.behavior.auto_upload_captures
        )),
        (Some(UploaderKind::ImgFish), true)
    );
    assert!(!summary(&mut app).contains("Public for"));
    assert!(summary(&mut app).contains("Public"));

    choose(&mut app, "Litterbox");
    assert_eq!(
        wizard(&mut app, |wizard| (
            wizard.provider,
            wizard.draft.behavior.auto_upload_captures
        )),
        (Some(UploaderKind::Litterbox), true)
    );
    assert!(summary(&mut app).contains("Public for 3 days"));

    // The list follows the times of the host until nothing opens any more.
    wait(&mut app);
    choose(&mut app, "setup-local");
    assert_eq!(
        wizard(&mut app, |wizard| (
            wizard.provider,
            wizard.draft.behavior.auto_upload_captures
        )),
        (None, false)
    );
    assert!(!app.shows("setup-hosts-title"));
    assert!(summary(&mut app).contains("Not public"));
}

#[gpui_kit::test]
fn everything_can_be_chosen_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.press("down");
    assert!(app.is_focused("setup-upload"));
    assert!(wizard(&mut app, |wizard| wizard
        .draft
        .behavior
        .auto_upload_captures));

    app.press("tab");
    assert!(app.is_focused("setup-folder-change"));
    app.press("tab");
    assert!(app.is_focused("img.fish"));
    app.press("down");
    assert!(app.is_focused("Catbox"));

    app.press("tab");
    assert!(app.is_focused("setup-more-hosts"));
    app.press("enter");
    assert!(!app.shows("setup-more-hosts"));
    assert!(app.is_focused("Imgur"), "the first new host");
    assert_eq!(
        wizard(&mut app, |wizard| wizard.provider),
        Some(UploaderKind::Catbox),
        "looking at the others chooses none of them"
    );

    app.press("up");
    assert_eq!(step(&mut app), WizardStep::Destination);
    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);

    // Back with the button: Enter on it must not go on at the same time.
    for _ in 0..3 {
        app.press("tab");
    }

    assert!(app.is_focused("setup-back"));
    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Destination);
    assert!(app.is_focused("setup-upload"), "the chosen answer");
}

#[gpui_kit::test]
fn a_click_beside_the_controls_leaves_enter_working(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.click("setup-title");
    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);

    app.click("setup-back");
    app.click("setup-upload");
    choose(&mut app, "setup-more-hosts");
    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);
}

#[gpui_kit::test]
fn a_missing_address_is_shown_at_its_field(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.resize((640., 460.));
    choose_with_account(&mut app, "Your own server");
    app.click("setup-continue");
    assert_eq!(step(&mut app), WizardStep::Destination);
    assert!(app.is_focused("server-address"));
    assert!(!app.shows("setup-error"), "it is said once");

    let field = app.find("server-address").bounds();
    let list = app.find("setup-destination-page").bounds();

    assert!(list.top() <= field.top() && field.bottom() <= list.bottom());

    app.retype(ADDRESS);
    assert!(summary(&mut app).contains("Public"));

    // The field and the setup both see this key. It still means one step.
    app.press("enter");
    assert!(app.shows("setup"));
    assert_eq!(step(&mut app), WizardStep::Review);
}

#[gpui_kit::test]
fn another_address_empties_the_header(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    choose_with_account(&mut app, "Your own server");
    choose(&mut app, "server-address");
    app.retype(ADDRESS);
    choose(&mut app, "setup-header");
    assert!(app.is_focused("header-value"));
    assert!(app.says("Key or token (header)"));

    app.retype("Bearer abc");
    assert_eq!(
        wizard(&mut app, |wizard| wizard.draft.upload_header_name.clone()),
        "Authorization"
    );
    assert_eq!(app.value("header-name"), "Authorization");
    assert_eq!(
        wizard(&mut app, |wizard| wizard.draft.upload_header_value.clone()),
        "Bearer abc"
    );

    choose(&mut app, "server-address");
    app.retype("https://other.example/upload");
    assert_eq!(
        wizard(&mut app, |wizard| {
            wizard.draft.upload_header_name.clone() + &wizard.draft.upload_header_value
        }),
        ""
    );
}

#[gpui_kit::test]
fn the_fields_of_a_header_open_in_view(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    for size in [(640., 460.), (1000., 680.), (1720., 1050.)] {
        app.change(Desktop::restart_setup);
        app.resize(size);
        choose_with_account(&mut app, "Your own server");
        wait(&mut app);
        choose(&mut app, "setup-header");
        wait(&mut app);
        assert!(app.is_focused("header-value"));

        let column = app.find("setup-destination-page").bounds();
        let field = app.find("header-value").bounds();

        // Its line of help belongs to it.
        assert!(
            field.top() > column.top() && field.bottom() + px(18.) <= column.bottom(),
            "{size:?}: {field:?} in {column:?}"
        );

        app.write("k");
        wait(&mut app);
        assert_eq!(app.find("header-value").bounds(), field, "nothing moves");
    }
}

#[gpui_kit::test]
fn half_a_header_keeps_the_setup_from_going_on(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    choose_with_account(&mut app, "Your own server");
    choose(&mut app, "server-address");
    app.retype(ADDRESS);
    choose(&mut app, "setup-header");
    choose(&mut app, "header-name");
    app.retype("abc123");
    app.click("setup-continue");
    assert_eq!(step(&mut app), WizardStep::Destination);
    assert!(app.is_focused("header-value"));

    app.retype("Bearer abc");
    app.click("setup-continue");
    assert_eq!(step(&mut app), WizardStep::Review);
}

#[gpui_kit::test]
fn a_key_is_never_readable(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    choose_with_account(&mut app, "Pixeldrain");
    choose(&mut app, "pixeldrain-key");
    app.retype("a-secret-key");
    assert_eq!(
        wizard(&mut app, |wizard| wizard
            .draft
            .uploader_credentials
            .pixeldrain
            .clone()),
        "a-secret-key"
    );

    let is_readable = |app: &mut TestApp<'_>| {
        app.with(|window, _| words(window))
            .iter()
            .any(|text| text.contains("a-secret"))
    };

    assert!(!is_readable(&mut app));
    app.click("setup-continue");
    assert_eq!(step(&mut app), WizardStep::Review);
    assert!(!is_readable(&mut app));
}

/// The address can hold a key as well, and has the cursor while it is typed.
#[gpui_kit::test]
fn a_key_in_an_address_is_never_readable(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    choose_with_account(&mut app, "Your own server");
    choose(&mut app, "server-address");
    app.simulate_screen_reader();
    app.write("https://files.example/upload?key=fake-key");
    assert!(app.is_focused("server-address"));
    assert!(app.with(|window, _| { words(window).iter().all(|text| !text.contains("fake-key")) }));
    assert!(!app.tells_screen_reader("fake-key"));
    assert!(app.tells_screen_reader("Show Server address"));
    assert_eq!(
        wizard(&mut app, |wizard| wizard.draft.uploader_url.clone()),
        "https://files.example/upload?key=fake-key"
    );
}

#[gpui_kit::test]
fn the_first_run_cannot_be_left(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    for _ in 0..2 {
        assert!(!app.shows("setup-cancel"));
        app.press("escape");
        assert!(app.shows("setup"));
        app.press("enter");
    }

    assert!(!app.shows("setup"));
}

#[gpui_kit::test]
fn a_setup_that_was_opened_again_can_be_left(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        ADDRESS.clone_into(&mut config.uploader_url);
    });

    for leave in [
        |app: &mut TestApp<'_>| app.press("escape"),
        |app: &mut TestApp<'_>| app.click("setup-cancel"),
    ] {
        app.change(Desktop::restart_setup);
        choose_with_account(&mut app, "Your own server");
        assert_eq!(app.value("server-address"), ADDRESS);
        choose(&mut app, "server-address");
        app.retype("https://forgotten.example/upload");

        leave(&mut app);
        assert!(!app.shows("setup"));
        assert_ne!(app.focused(), [""; 0], "the keyboard has a place");
        assert_eq!(app.config(|config| config.uploader_url.clone()), ADDRESS);
    }
}

#[gpui_kit::test]
fn the_inputs_follow_a_setup_that_starts_again(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    choose_with_account(&mut app, "Your own server");
    choose(&mut app, "server-address");
    app.retype(ADDRESS);

    // The same view stays while the controller fills the draft anew.
    app.change(Desktop::reset_settings);
    choose_with_account(&mut app, "Your own server");
    assert_eq!(app.value("server-address"), "");
}

#[gpui_kit::test]
fn the_occasion_names_the_last_button(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for (open, name) in [
        (Desktop::restart_setup as fn(&mut Desktop), "Save setup"),
        (Desktop::reset_settings, "Reset settings"),
    ] {
        app.change(open);
        app.press("enter");
        assert_eq!(app.find("setup-finish").label(), Some(name));
        app.press("escape");
        assert!(!app.shows("setup"));
    }
}

#[gpui_kit::test]
fn a_replay_begins_with_the_saved_choices(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Catbox;
        config.behavior.auto_upload_captures = true;
    });

    app.change(Desktop::restart_setup);
    assert!(app.is_focused("setup-upload"), "the chosen answer");
    assert!(app.shows("Catbox"));

    app.press("enter");
    app.press("enter");
    assert!(!app.shows("setup"));
    assert_eq!(
        app.config(|config| (config.uploader_kind, config.behavior.auto_upload_captures)),
        (UploaderKind::Catbox, true)
    );
}

/// Both leave another page as it was, so only a message says that something has happened.
///
/// The settings show it in a band, because nothing floats over their fields.
#[gpui_kit::test]
fn every_end_of_a_setup_that_was_opened_again_is_told(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for (page, floating) in [(Page::Settings, 0), (Page::History, 1)] {
        app.change(|desktop| desktop.show_page(page));

        for open in [
            Desktop::reset_settings as fn(&mut Desktop),
            Desktop::reset_settings,
            Desktop::restart_setup,
            Desktop::restart_setup,
        ] {
            app.change(open);
            // What is told about the last one does not cover the buttons of this one.
            wait(&mut app);
            assert_eq!(app.messages(), 0);
            assert!(!app.shows("news"));

            app.press("enter");
            app.press("enter");
            assert!(!app.shows("setup"));
            assert_eq!(app.messages(), floating);
            assert_eq!(app.shows("news"), page == Page::Settings);
        }
    }
}

/// Whether the setup says that the host has closed, and has no other one chosen.
fn waits_for_another_host(app: &mut TestApp<'_>, closed: UploaderKind) -> bool {
    let reason = format!("{}: Its ", closed.name());

    wizard(app, |wizard| wizard.provider) == Some(closed)
        && says(app, &reason)
        && ["img.fish", "Catbox", "Litterbox"]
            .iter()
            .all(|host| app.find(*host).checked() == Some(false))
}

/// No press on what is chosen already picks a host for somebody.
#[gpui_kit::test]
fn a_host_that_closed_has_to_be_replaced(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for closed in [UploaderKind::Vgy, UploaderKind::Uguu] {
        let test = &app.test;

        app.cx.update(|cx| test.retire_host(closed, cx));

        for open in [Desktop::restart_setup, Desktop::reset_settings] {
            app.change(open);
            assert!(app.is_focused("setup-upload"));
            assert!(summary(&mut app).contains("Not public"));
            assert!(waits_for_another_host(&mut app, closed));

            for answer in ["enter", "space", "click", "up down", "setup-continue"] {
                match answer {
                    "click" => app.click("setup-upload"),
                    "setup-continue" => app.click(answer),
                    keys => keys.split(' ').for_each(|key| app.press(key)),
                }

                assert_eq!(step(&mut app), WizardStep::Destination, "{answer}");
                assert!(waits_for_another_host(&mut app, closed), "{answer}");
                // Going on is refused, and a press on the same answer takes no reason away.
                assert_eq!(app.shows("setup-error"), answer != "up down", "{answer}");
            }

            choose(&mut app, "Catbox");
            assert!(!app.shows("setup-error"));
            app.click("setup-continue");
            assert_eq!(step(&mut app), WizardStep::Review);
            app.press("escape");
        }

        assert_eq!(app.config(|config| config.uploader_kind), closed);
    }
}

/// Uploads that are only chosen now ask for a host as well, and the way back stays open.
#[gpui_kit::test]
fn uploads_suggest_no_other_host_for_one_that_closed(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.behavior.auto_upload_captures = false;
        config.uploader_kind = UploaderKind::Uguu;
    });

    app.change(Desktop::restart_setup);
    assert_eq!(wizard(&mut app, |wizard| wizard.provider), None);

    app.click("setup-upload");
    assert!(waits_for_another_host(&mut app, UploaderKind::Uguu));
    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Destination);

    choose(&mut app, "setup-local");
    app.press("enter");
    app.press("enter");
    assert!(!app.shows("setup"));
    assert_eq!(
        app.config(|config| (config.uploader_kind, config.behavior.auto_upload_captures)),
        (UploaderKind::Uguu, false)
    );
}

#[gpui_kit::test]
fn the_button_gets_no_other_host_for_one_that_closed(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.behavior.auto_upload_captures = false;
        config.uploader_kind = UploaderKind::Uguu;
    });

    app.change(Desktop::restart_setup);
    app.press("enter");
    app.click("setup-host-change");
    assert!(waits_for_another_host(&mut app, UploaderKind::Uguu));
    assert!(app.is_focused("img.fish"), "the choice begins here");

    app.click("setup-continue");
    assert_eq!(step(&mut app), WizardStep::Destination);
    assert!(waits_for_another_host(&mut app, UploaderKind::Uguu));

    // The arrow keys choose, and only then Enter goes on.
    app.tab_to("img.fish");
    app.press("down");
    app.press("enter");
    app.press("enter");
    assert!(!app.shows("setup"));
    assert_eq!(
        app.config(|config| (config.uploader_kind, config.behavior.auto_upload_captures)),
        (UploaderKind::Catbox, false)
    );
}

#[gpui_kit::test]
fn the_switches_are_saved(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.press("enter");
    app.click("setup-sound");

    // Finishing with this one switched on would change the computer that runs the test.
    for is_on in [true, false] {
        app.click("setup-login");
        assert_eq!(
            wizard(&mut app, |wizard| wizard.draft.behavior.start_at_login),
            is_on
        );
    }

    app.click("setup-finish");
    assert_eq!(
        app.config(|config| (
            config.behavior.auto_upload_captures,
            config.behavior.completion_sound,
            config.uploader_kind,
        )),
        (false, true, UploaderKind::ImgFish)
    );
}

#[gpui_kit::test]
fn the_upload_button_gets_its_host_without_uploads(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.press("enter");
    app.click("setup-host-change");
    assert_eq!(step(&mut app), WizardStep::Destination);
    assert!(app.shows("setup-hosts-title"));

    choose(&mut app, "Catbox");
    assert!(
        summary(&mut app).contains("Not public"),
        "a host alone uploads nothing"
    );
    app.click("setup-continue");
    app.click("setup-finish");
    assert_eq!(
        app.config(|config| (config.uploader_kind, config.behavior.auto_upload_captures)),
        (UploaderKind::Catbox, false)
    );
}

/// Pressing the answer that is chosen already is not another answer.
#[gpui_kit::test]
fn the_chosen_answer_leaves_the_host_alone(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.press("enter");
    app.click("setup-host-change");
    choose(&mut app, "Catbox");
    app.click("setup-continue");
    app.click("setup-back");
    assert!(app.is_focused("setup-local"), "the chosen answer");

    for press in [
        |app: &mut TestApp<'_>| app.click("setup-local"),
        |app: &mut TestApp<'_>| app.press("space"),
    ] {
        press(&mut app);
        assert_eq!(
            wizard(&mut app, |wizard| wizard.provider),
            Some(UploaderKind::Catbox)
        );
    }

    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);
    assert!(says(&mut app, "Creates a link on Catbox"));

    app.press("enter");
    assert!(!app.shows("setup"));
    assert_eq!(
        app.config(|config| (config.uploader_kind, config.behavior.auto_upload_captures)),
        (UploaderKind::Catbox, false)
    );
}

/// Whoever has no address at hand gets on without another host.
#[gpui_kit::test]
fn the_chosen_answer_gives_up_a_host_that_lacks_something(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.press("enter");
    app.click("setup-host-change");
    choose(&mut app, "setup-more-hosts");
    choose(&mut app, "Your own server");
    app.click("setup-continue");
    assert_eq!(step(&mut app), WizardStep::Destination);

    // The list follows the field that is missing until nothing opens any more.
    wait(&mut app);
    choose(&mut app, "setup-local");
    assert_eq!(wizard(&mut app, |wizard| wizard.provider), None);

    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);
    assert!(says(&mut app, "Creates a link on img.fish"));
}

/// Somebody looks at the hosts for all captures, and then keeps the captures here.
#[gpui_kit::test]
fn the_last_step_names_the_host_that_is_saved(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.click("setup-upload");
    choose(&mut app, "Catbox");
    app.click("setup-local");
    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);
    assert!(says(&mut app, "Creates a link on img.fish"));
    assert!(!says(&mut app, "Catbox"));

    // Another host is chosen from there on, and that one counts.
    app.click("setup-host-change");
    assert_eq!(
        wizard(&mut app, |wizard| wizard.provider),
        Some(UploaderKind::ImgFish)
    );
    app.press("enter");
    app.press("enter");
    assert!(!app.shows("setup"));
    assert_eq!(
        app.config(|config| (config.uploader_kind, config.behavior.auto_upload_captures)),
        (UploaderKind::ImgFish, false)
    );
}

/// What was changed about a host goes with the uploads as well.
#[gpui_kit::test]
fn the_last_step_of_a_replay_names_what_stays(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.behavior.auto_upload_captures = true;
        config.litterbox_retention = LitterboxRetention::TwelveHours;
    });

    for (saved, words) in [
        (
            UploaderKind::Litterbox,
            "Creates a link on Litterbox, 12\u{a0}hours",
        ),
        (UploaderKind::Vgy, "vgy.me no longer works"),
        (UploaderKind::Uguu, "Uguu no longer works"),
    ] {
        app.change(|desktop| {
            desktop.edit_settings(|draft| draft.uploader_kind = saved);
            desktop.save_settings();
        });
        app.change(Desktop::restart_setup);
        app.change(|desktop| {
            desktop.edit_wizard(|wizard| {
                wizard.draft.litterbox_retention = LitterboxRetention::OneHour;
            });
        });
        app.click("setup-local");
        app.press("enter");
        assert!(says(&mut app, words), "{saved:?}");

        app.press("enter");
        assert!(!app.shows("setup"));
        assert_eq!(
            app.config(|config| (config.uploader_kind, config.litterbox_retention)),
            (saved, LitterboxRetention::TwelveHours)
        );
    }
}

#[gpui_kit::test]
fn a_draft_survives_a_hidden_window_but_not_a_closed_one(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    choose_with_account(&mut app, "Your own server");
    choose(&mut app, "server-address");
    app.retype(ADDRESS);

    app.change(Desktop::window_hidden);
    app.change(Desktop::window_shown);
    assert_eq!(app.value("server-address"), ADDRESS);
    assert_eq!(
        wizard(&mut app, |wizard| wizard.provider),
        Some(UploaderKind::Custom)
    );

    app.press("enter");
    app.reopen();
    assert_eq!(step(&mut app), WizardStep::Destination);
    assert!(app.is_focused("setup-local"));
    choose_with_account(&mut app, "Your own server");
    assert_eq!(app.value("server-address"), "");
}

#[gpui_kit::test]
fn a_long_error_leaves_the_buttons_in_the_smallest_window(cx: &mut TestAppContext) {
    let mut app = first_run(cx);
    let (width, height) = (640., 460.);

    app.resize((width, height));

    for next in ["setup-continue", "setup-finish"] {
        app.change(|desktop| {
            desktop.state.wizard.error = "The folder could not be created. ".repeat(60);
        });

        let error = app.find("setup-error").bounds();
        let button = app.find(next).bounds();

        assert!(error.size.height <= px(96.));
        assert!(error.bottom() <= button.top());
        assert!(button.bottom() <= px(height));
        assert!(button.right() <= px(width));

        // Typing or choosing something is the answer to an error.
        app.change(|desktop| {
            desktop.edit_wizard(|wizard| wizard.draft.behavior.completion_sound = false);
        });
        assert!(!app.shows("setup-error"));
        app.click(next);
    }

    assert!(!app.shows("setup"));
}

#[gpui_kit::test]
fn the_page_is_there_while_the_setup_leaves(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.press("enter");
    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.press("enter");

    assert!(app.shows("deck"), "the page moves below it");
    assert_ne!(app.focused(), [""; 0]);

    let is_visible = app.state(|state| state.wizard.visible);

    assert!(!is_visible);

    // A second answer comes too late to mean anything.
    app.press("enter");
    assert_eq!(app.state(|state| state.page), Page::Capture);

    wait(&mut app);
    assert!(!app.shows("setup"));
}

/// The shortcut can be pressed before the button, and the capture is there at once.
#[gpui_kit::test]
fn a_first_capture_is_not_covered_by_the_setup_that_leaves(cx: &mut TestAppContext) {
    let benches = |app: &mut TestApp<'_>| {
        app.with(|window, _| {
            let is_bench = |name: &ElementId| *name == "bench".into();
            let elements = window.elements();

            elements
                .iter()
                .filter(|element| element.path().last().is_some_and(is_bench))
                .count()
        })
    };
    let mut app = first_run(cx);

    app.press("enter");
    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.press("enter");
    assert_eq!(benches(&mut app), 2, "one lies over the other");

    app.change(|desktop| desktop.state.work = Work::Saving);
    assert!(app.shows("setup"), "it is still on its way");
    assert_eq!(benches(&mut app), 1);

    // It does not come back either when nothing becomes of the capture.
    app.change(|desktop| desktop.state.work = Work::Idle);
    assert!(app.shows("setup"));
    assert_eq!(benches(&mut app), 1);
}

/// The page is narrower on its way. Words that are cut for some frames look broken.
#[gpui_kit::test]
fn the_keys_come_in_with_all_their_words(cx: &mut TestAppContext) {
    let mut app = first_run(cx);
    let widths = |app: &mut TestApp<'_>| {
        ["capture-region", "capture-screen", "record-region"]
            .map(|key| app.find(key).bounds().size.width)
    };

    app.resize((640., 460.));
    app.press("enter");
    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.press("enter");

    let on_the_way = widths(&mut app);

    wait(&mut app);
    assert_eq!(on_the_way, widths(&mut app));
}

#[gpui_kit::test]
fn a_setup_that_opens_over_a_page_has_the_keyboard_at_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.change(Desktop::restart_setup);
    assert!(app.shows("deck"), "the page is pushed aside");
    assert!(app.is_focused("setup-local"));

    app.press("enter");
    assert_eq!(step(&mut app), WizardStep::Review);

    wait(&mut app);
    assert!(!app.shows("deck"));

    app.press("escape");
    assert!(app.shows("setup"), "it goes the same way back");
    assert_ne!(app.focused(), [""; 0], "the keyboard is on the page");

    wait(&mut app);
    assert!(!app.shows("setup"));
    assert!(app.shows("deck"));
}

#[gpui_kit::test]
fn what_the_keyboard_reaches_is_clear_of_the_edge(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.resize((640., 460.));
    app.press("down");
    app.press("tab");

    for id in ["img.fish", "setup-more-hosts"] {
        app.tab_to(id);

        let list = app.find("setup-destination-page").bounds();
        let target = app.find(id).bounds();

        // The list fades out there, unless this is its end.
        let room = if id == "img.fish" { px(20.) } else { px(12.) };

        assert!(target.bottom() + room <= list.bottom(), "{id}");
    }

    // With every host the list goes far beyond both edges.
    app.press("enter");

    for (key, id) in [
        ("tab", "setup-continue"),
        ("tab", "setup-upload"),
        ("tab", "setup-folder-change"),
        ("tab", "img.fish"),
        ("down", "Catbox"),
        ("down", "Litterbox"),
        ("down", "Imgur"),
        ("down", "Pixeldrain"),
        ("down", "s-ul"),
        ("up", "Pixeldrain"),
        ("up", "Imgur"),
        ("up", "Litterbox"),
        ("up", "Catbox"),
        ("up", "img.fish"),
    ] {
        app.press(key);
        assert!(app.is_focused(id), "{id}");

        if id != "setup-continue" {
            let list = app.find("setup-destination-page").bounds();
            let target = app.find(id).bounds();

            assert!(target.top() >= list.top() + px(20.), "{key} to {id}");
            assert!(target.bottom() + px(20.) <= list.bottom(), "{key} to {id}");
        }
    }
}

#[gpui_kit::test]
fn a_reset_names_what_it_takes_away(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.privacy.require_tor = true;
        config.privacy.remove_exif = !AppConfig::default().privacy.remove_exif;
        config.behavior.auto_upload_captures = false;
        config.uploader_kind = UploaderKind::Catbox;
    });

    app.change(Desktop::reset_settings);
    assert!(summary(&mut app).contains("Not public"));

    app.click("setup-continue");
    assert!(app.shows("setup-changes"));
    assert!(says(
        &mut app,
        "Only upload through a local proxy: On to Off"
    ));
    assert!(says(&mut app, "Remove image metadata: "));
    assert!(!says(&mut app, "Upload every capture: "));
    assert!(
        app.config(|config| config.privacy.require_tor),
        "nothing has happened yet"
    );

    app.click("setup-finish");
    assert_eq!(
        app.config(|config| (
            config.privacy.require_tor,
            config.behavior.auto_upload_captures,
        )),
        (false, false),
        "nobody agreed to uploads"
    );
}

#[gpui_kit::test]
fn a_folder_that_cannot_be_used_is_said_at_the_folder(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.resize((640., 460.));
    choose(&mut app, "setup-upload");
    app.click("setup-continue");
    app.change(|desktop| {
        // As the core answers when the folder cannot be created at the end.
        desktop.state.wizard.step = WizardStep::Destination;
        desktop.state.wizard.folder_error = "permission denied".to_owned();
    });

    assert_eq!(
        app.find("setup-folder-error").label(),
        Some("ShareR cannot save there. Permission denied.")
    );
    assert!(!app.shows("setup-error"), "it is said once");

    let list = app.find("setup-destination-page").bounds();
    let error = app.find("setup-folder-error").bounds();

    assert!(list.top() <= error.top() && error.bottom() <= list.bottom());

    app.effects();
    app.click("setup-folder-change");
    assert_eq!(app.effects().len(), 1, "it asks for another folder");
}

/// Not every desktop has a folder dialog, and without one nothing else could be chosen.
#[gpui_kit::test]
fn a_folder_that_cannot_be_used_can_be_typed_in_the_settings(cx: &mut TestAppContext) {
    let mut app = first_run(cx);
    let refuse = |app: &mut TestApp<'_>| {
        app.change(|desktop| {
            desktop.state.wizard.step = WizardStep::Destination;
            desktop.state.wizard.folder_error = "permission denied".to_owned();
        });
    };

    app.resize((640., 460.));
    choose(&mut app, "setup-upload");
    app.click("setup-continue");
    assert!(!app.shows("setup-type-folder"));
    refuse(&mut app);

    let page = app.find("setup-destination-page").bounds();
    let button = app.find("setup-type-folder").bounds();

    assert!(page.top() <= button.top() && button.bottom() <= page.bottom());
    app.press("tab");
    assert!(app.is_focused("setup-type-folder"));
    app.effects();
    app.press("enter");

    assert!(!app.shows("setup"));
    assert_eq!(app.state(|state| state.page), Page::Settings);
    assert!(app.is_focused("folder"));
    assert!(app.says("Permission denied"));
    assert!(app.effects().is_empty(), "nothing is captured");
    assert!(app.config(|config| {
        config.behavior.onboarding_complete && !config.behavior.auto_upload_captures
    }));

    // Whoever opens the setup again can cancel it, and is in the settings then.
    app.change(Desktop::restart_setup);
    refuse(&mut app);
    assert!(app.shows("setup-folder-error"));
    assert!(!app.shows("setup-type-folder"));
    app.click("setup-cancel");
    assert!(!app.shows("setup"));
}

#[gpui_kit::test]
fn a_shortcut_during_the_first_step_is_answered(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.change(|desktop| desktop.run(TrayAction::Region));
    assert!(app.shows("setup"));
    assert_eq!(
        app.find("setup-error").label(),
        Some("Finish the setup first, then you can capture.")
    );

    let note = app.find("setup-error").bounds();
    let button = app.find("setup-continue").bounds();

    assert!(note.bottom() <= button.top());

    app.press("enter");
    assert!(!app.shows("setup-error"));

    // This is the shortcut that the step has just explained.
    app.change(|desktop| desktop.run(TrayAction::Region));
    assert!(!app.shows("setup"));
    assert!(app.config(|config| {
        config.behavior.onboarding_complete && !config.behavior.auto_upload_captures
    }));
}

/// The bench of the last step looks like the one that starts captures, so it does that as well.
#[gpui_kit::test]
fn a_click_on_the_bench_does_what_the_shortcut_does(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    // The sample of the first step only explains something.
    app.click("bench");
    assert!(app.shows("setup"));

    app.press("enter");
    app.effects();
    app.click("bench");
    assert!(!app.shows("setup"));
    assert!(app.config(|config| config.behavior.onboarding_complete));
    assert!(app.effects().iter().any(|effect| effect == "SelectRegion"));
}

#[gpui_kit::test]
fn a_long_folder_leaves_the_other_place_its_room(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.resize((640., 460.));

    let public = app.find("setup-public").bounds();
    let button = app.find("setup-folder-change").bounds();
    let folder = format!("/srv/{}", "a-long-name-without-end/".repeat(5));

    app.change(|desktop| {
        desktop.edit_wizard(|wizard| wizard.draft.capture_directory = folder);
    });
    assert_eq!(app.find("setup-public").bounds(), public);
    assert_eq!(app.find("setup-folder-change").bounds(), button);
    assert!(summary(&mut app).contains("Not public"));

    let folder = app.find("setup-folder").bounds();

    assert!(folder.right() < public.left());
}

#[gpui_kit::test]
fn the_hosts_come_into_view_when_uploads_are_chosen(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.resize((640., 460.));
    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.click("setup-upload");
    wait(&mut app);

    let is_in_view = |app: &mut TestApp<'_>, id: &'static str| {
        let list = app.find("setup-destination-page").bounds();
        let part = app.find(id).bounds();

        list.top() <= part.top() && part.bottom() <= list.bottom()
    };

    for part in ["setup-hosts-title", "img.fish", "Catbox", "Litterbox"] {
        assert!(is_in_view(&mut app, part), "{part}");
    }

    app.click("setup-more-hosts");
    wait(&mut app);
    assert!(is_in_view(&mut app, "Imgur"));

    choose(&mut app, "Your own server");
    wait(&mut app);
    assert!(is_in_view(&mut app, "Your own server"));
    assert!(is_in_view(&mut app, "server-address"));
}

/// A scroll bar would come with the answer, and the page would jump.
#[gpui_kit::test]
fn the_suggested_host_needs_no_scrolling(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.click("setup-upload");
    wait(&mut app);

    let last = app.find("setup-more-hosts").bounds();

    turn_wheel(&mut app, px(-200.));
    assert_eq!(app.find("setup-more-hosts").bounds(), last);
}

/// Its field is only about to open in the first frame after the choice.
#[gpui_kit::test]
fn a_host_that_needs_something_gets_the_cursor(cx: &mut TestAppContext) {
    for (key, host, field) in [
        (None, "Your own server", "server-address"),
        (None, "Pixeldrain", "pixeldrain-key"),
        (Some("enter"), "Imgur", "imgur-key"),
        (Some("space"), "Imgur", "imgur-key"),
    ] {
        let mut app = first_run(cx);

        app.cx.update(|cx| cx.set_reduce_motion(false));
        app.click("setup-upload");
        wait(&mut app);

        if let Some(key) = key {
            app.tab_to("setup-more-hosts");
            app.press("enter");
            wait(&mut app);
            assert!(app.is_focused(host));
            app.press(key);
        } else {
            choose(&mut app, "setup-more-hosts");
            wait(&mut app);
            choose(&mut app, host);
        }

        wait(&mut app);

        assert!(app.is_focused(field), "{host}, {key:?}");
        assert_eq!(step(&mut app), WizardStep::Destination);

        let list = app.find("setup-destination-page").bounds();
        let field = app.find(field).bounds();

        assert!(list.top() <= field.top() && field.bottom() <= list.bottom());
    }
}

/// The arrow keys only pass by the hosts that want something.
#[gpui_kit::test]
fn the_arrow_keys_stay_among_the_hosts(cx: &mut TestAppContext) {
    let mut app = first_run(cx);

    app.cx.update(|cx| cx.set_reduce_motion(false));
    choose(&mut app, "setup-upload");
    wait(&mut app);
    choose(&mut app, "setup-more-hosts");
    wait(&mut app);
    app.tab_to("img.fish");

    for host in [
        "Your own server",
        "s-ul",
        "Pixeldrain",
        "Imgur",
        "Litterbox",
        "Catbox",
    ] {
        app.press("up");
        wait(&mut app);
        assert!(app.is_focused(host), "{host}");

        let chosen = app.find(host);

        assert_eq!(chosen.checked(), Some(true));
        assert_eq!(chosen.selected(), None, "a screen reader would follow that");
    }

    // Tab reaches the group once.
    app.press("tab");
    assert!(!app.focused().iter().any(|name| name == "img.fish"));
}

#[gpui_kit::test]
fn the_keys_of_a_page_turn_the_last_step(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        // Enough differences to fill more than the smallest window.
        config.privacy.require_tor = true;
        config.privacy.remove_exif = !AppConfig::default().privacy.remove_exif;
        config.behavior.auto_upload_captures = true;
        config.behavior.copy_link_after_upload =
            !AppConfig::default().behavior.copy_link_after_upload;
        config.capture_naming.custom_name = "report".to_owned();
        "ctrl+alt+r".clone_into(&mut config.shortcuts.region);
        "ctrl+alt+s".clone_into(&mut config.shortcuts.screen);
    });

    app.resize((640., 460.));
    app.change(Desktop::reset_settings);
    app.press("enter");

    let top = |app: &mut TestApp<'_>| app.find("setup-title").bounds().top();
    let start = top(&mut app);

    app.press("pagedown");
    assert!(top(&mut app) < start - px(50.));
    app.press("home");
    assert_eq!(top(&mut app), start);
    app.press("down");
    assert!(top(&mut app) < start);
    assert_eq!(step(&mut app), WizardStep::Review);
}
