//! The settings page: every way to change, save, and discard the draft.

mod captures;
mod hosts;
mod keyboard;
mod layout;
mod setup;
mod shortcuts;
mod tray;

use std::time::Duration;

use gpui_kit::{
    ElementId, InputEvent as _, Pixels, Role, ScrollDelta, ScrollEvent, SharedString,
    TestAppContext, Window, point, px,
    test::{ElementSnapshot, TestQueryExt as _, TestWindowExt as _},
};
use sharer::{
    config::{AppConfig, Appearance, CaptureNameMode},
    presentation::by_system,
    upload::UploaderKind,
};

use super::harness::{TestApp, uploading, words};
use crate::{
    app::{
        desktop::Desktop,
        state::{Page, SettingsSection, Status, Tone, UpdateState, Work},
    },
    ui::theme::Palette as _,
};

const SAVE: &str = by_system("cmd-s", "ctrl-s");
/// Longer than any animation, and than the answer of the save bar.
const A_WHILE: Duration = Duration::from_secs(3);

fn on(cx: &mut TestAppContext, section: SettingsSection) -> TestApp<'_> {
    configured(cx, section, |_| {})
}

fn configured(
    cx: &mut TestAppContext,
    section: SettingsSection,
    change: impl FnOnce(&mut AppConfig),
) -> TestApp<'_> {
    let mut app = TestApp::open_with(cx, change);

    app.change(|desktop| {
        desktop.show_page(Page::Settings);
        desktop.show_settings(section);
    });
    // A window in the background does not tell its fields that the focus has moved.
    app.with(|window, _| window.activate_window());
    app.settle();
    app
}

fn draft<R>(app: &mut TestApp<'_>, read: impl FnOnce(&AppConfig) -> R) -> R {
    app.state(|state| read(&state.settings.draft))
}

fn is_dirty(app: &mut TestApp<'_>) -> bool {
    app.state(|state| state.settings.dirty)
}

/// The words in the save bar.
fn bar(app: &mut TestApp<'_>) -> Option<String> {
    app.with(|window, _| {
        window
            .try_find("save-bar-message")
            .and_then(|message| message.label().map(ToOwned::to_owned))
    })
}

/// The id of one of several elements of the same kind.
fn one(kind: &'static str, name: &'static str) -> ElementId {
    ElementId::from((ElementId::from(kind), SharedString::from(name)))
}

/// What a screen reader says about a setting besides its name, or nothing if there is no line.
///
/// It is heard with the control, or on its own where it stands apart from one.
fn explanation(app: &mut TestApp<'_>, name: &'static str) -> String {
    app.with(|window, _| {
        let line = window.try_find(one("explanation", name))?;

        if let Some(words) = line.value().or(line.label()) {
            return Some(words.to_owned());
        }

        let row = one("row", name);
        let in_name = format!("{name}. ");

        window.elements().into_iter().find_map(|element| {
            let with_name = || element.label()?.strip_prefix(&in_name);
            let control = element.path().contains(&row).then(|| element.description());

            control.flatten().or_else(with_name).map(ToOwned::to_owned)
        })
    })
    .unwrap_or_default()
}

fn is_on(app: &mut TestApp<'_>, id: &'static str) -> bool {
    app.find(id).checked() == Some(true)
}

/// Turn the wheel until a setting is in the middle of the page, and click it.
fn click(app: &mut TestApp<'_>, id: impl Into<ElementId>) {
    let id = id.into();

    reach(app, |window| window.find(id.clone()));
    app.click(id);
}

/// The same with the name that a screen reader reads out.
fn click_label(app: &mut TestApp<'_>, label: &str) {
    reach(app, |window| window.find_by_label(label));
    app.click_label(label);
}

fn turn_wheel(app: &mut TestApp<'_>, way: Pixels) {
    let turn = ScrollEvent {
        position: point(px(640.), px(360.)),
        delta: ScrollDelta::Pixels(point(px(0.), way)),
        ..ScrollEvent::default()
    };

    app.with(|window, cx| {
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    app.settle();
}

fn reach(app: &mut TestApp<'_>, find: impl Fn(&Window) -> ElementSnapshot) {
    let way = app.with(|window, cx| {
        window.render_frame(cx);

        let target = find(window);
        let is_scrolled = target
            .path()
            .iter()
            .any(|part| *part == ElementId::from("settings-content"));
        let way = px(360.) - target.bounds().center().y;

        (is_scrolled && (way.abs() > px(180.) || !target.visible())).then_some(way)
    });

    if let Some(way) = way {
        turn_wheel(app, way);
    }
}

#[gpui_kit::test]
fn a_switch_edits_the_draft_and_the_bar_saves_it(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let before = app.config(|config| config.behavior.completion_sound);

    assert!(!app.shows("save-bar"));

    click(&mut app, "sound");
    assert_eq!(is_on(&mut app, "sound"), !before);
    assert_eq!(bar(&mut app).as_deref(), Some("1 unsaved change"));

    // The words beside a switch belong to it.
    click(&mut app, one("words", "Copy the link"));
    assert_eq!(bar(&mut app).as_deref(), Some("2 unsaved changes"));

    click(&mut app, "save-settings");
    assert_eq!(
        app.config(|config| config.behavior.completion_sound),
        !before
    );
    assert_eq!(bar(&mut app).as_deref(), Some("Saved"));
    assert!(!app.shows("save-settings"));

    app.wait(A_WHILE);
    assert!(!app.shows("save-bar"));
}

/// Whoever tabs through the page hears what a setting is before what follows from it.
#[gpui_kit::test]
fn a_setting_is_heard_with_its_name_first(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let mut explained = 0;

    for section in [
        SettingsSection::General,
        SettingsSection::Capture,
        SettingsSection::Upload,
        SettingsSection::Privacy,
    ] {
        app.change(|desktop| desktop.show_settings(section));

        let (groups, described) = app.with(|window, _| {
            let elements = window.elements();
            let labels = |role| {
                elements
                    .iter()
                    .filter(move |element| element.role() == Some(role))
                    .filter_map(|element| element.label().map(ToOwned::to_owned))
                    .collect::<Vec<_>>()
            };
            let described = elements
                .iter()
                .filter(|element| element.role() == Some(Role::Switch))
                .filter_map(|element| Some((element.label()?, element.description()?)))
                .filter(|(label, description)| label != description)
                .count();

            (labels(Role::Group), described)
        });

        explained += described;
        assert!(
            groups.iter().all(|name| !name.ends_with('.')),
            "a sentence is said before the settings in it: {groups:?}"
        );
    }

    assert!(explained > 3, "a switch does not say what follows from it");
}

#[gpui_kit::test]
fn a_draft_can_be_discarded_or_taken_back_by_hand(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let before = app.config(Clone::clone);

    click(&mut app, "sound");
    click(&mut app, "discard-settings");
    assert_eq!(draft(&mut app, Clone::clone), before);
    assert_eq!(bar(&mut app).as_deref(), Some("Changes discarded"));

    click(&mut app, "sound");
    click(&mut app, "sound");
    assert!(!is_dirty(&mut app));
    assert!(!app.shows("save-settings"));
}

#[gpui_kit::test]
fn the_save_shortcut_works_on_this_page_only(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "sound");
    app.change(|desktop| desktop.show_page(Page::Capture));
    app.press(SAVE);
    assert!(is_dirty(&mut app));

    app.change(|desktop| desktop.show_page(Page::Settings));
    app.press(SAVE);
    assert!(!is_dirty(&mut app));
}

#[gpui_kit::test]
fn a_running_job_blocks_saving_and_says_so(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "sound");
    app.change(|desktop| desktop.state.work = uploading());
    assert_eq!(
        bar(&mut app).as_deref(),
        Some("You can save when the upload is finished")
    );
    assert!(!app.offers("save-settings"));
    assert!(!app.offers("discard-settings"));
    assert_eq!(
        app.find("discard-settings").description(),
        Some("You can discard your changes when the upload is finished")
    );
    assert!(!app.offers("restart-setup"));

    app.press(SAVE);
    assert!(is_dirty(&mut app));

    // A recorder that nobody ends would keep the whole keyboard.
    click(&mut app, "shortcut-region");
    assert_eq!(app.state(|state| state.settings.recording), None);

    app.change(|desktop| desktop.state.work = Work::Idle);
    assert!(app.offers("save-settings"));
}

#[gpui_kit::test]
fn an_untouched_field_is_not_called_a_mistake(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Privacy);

    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.capture_naming.mode = CaptureNameMode::Custom);
    });
    assert_eq!(
        bar(&mut app).as_deref(),
        Some("Enter a name for new captures")
    );
    assert_ne!(
        explanation(&mut app, "Custom name"),
        "Enter a name for new captures"
    );

    // Whoever leaves it empty has made a decision that cannot stay.
    click(&mut app, "custom-name");
    app.press("tab");
    // The frame that moves the focus away tells the field, the next one shows it.
    app.settle();
    assert_eq!(
        explanation(&mut app, "Custom name"),
        "Enter a name for new captures"
    );

    click(&mut app, "custom-name");
    app.retype("holiday");
    assert_ne!(
        explanation(&mut app, "Custom name"),
        "Enter a name for new captures"
    );
}

/// Until an input method is done, the field has a text that the draft does not know yet.
#[gpui_kit::test]
fn a_name_and_a_folder_can_be_composed_while_a_job_begins_and_ends(cx: &mut TestAppContext) {
    type Read = fn(&AppConfig) -> &String;

    let mut app = configured(cx, SettingsSection::Privacy, |config| {
        config.capture_naming.mode = CaptureNameMode::Custom;
        config.capture_naming.custom_name = "saved".to_owned();
        config.capture_directory = "/saved".to_owned();
    });

    for (section, id, read) in [
        (
            SettingsSection::Privacy,
            "custom-name",
            (|config| &config.capture_naming.custom_name) as Read,
        ),
        (SettingsSection::Capture, "folder", |config| {
            &config.capture_directory
        }),
    ] {
        let saved = app.config(|config| read(config).clone());

        app.change(|desktop| desktop.show_settings(section));
        click(&mut app, id);
        app.press("end");
        app.compose("ni");

        for work in [uploading(), Work::Idle] {
            app.change(|desktop| desktop.state.work = work);
            assert!(app.is_composing(), "{id}");
            assert_eq!(app.value(id), format!("{saved}ni"));
        }

        app.commit("\u{4f60}");
        assert_eq!(
            draft(&mut app, |draft| read(draft).clone()),
            format!("{saved}\u{4f60}")
        );
        app.compose("ni");
        app.change(Desktop::discard_settings);
        assert_eq!(app.value(id), saved);
        assert!(!app.is_composing());
    }
}

#[gpui_kit::test]
fn the_title_of_a_window_is_only_shown_to_others_if_that_is_wanted(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Privacy);

    app.change(|desktop| {
        desktop.edit_settings(|draft| {
            draft.uploader_kind = UploaderKind::Catbox;
            draft.capture_naming.mode = CaptureNameMode::Friendly;
        });
    });
    assert!(!app.offers("send-window-title"));
    assert_eq!(
        explanation(&mut app, "Filename"),
        "Example: quiet-otter-4821.png. Anyone with a link can see it."
    );

    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.capture_naming.mode = CaptureNameMode::ActiveWindow);
    });
    app.settle();
    assert!(!is_on(&mut app, "send-window-title"));
    assert_eq!(
        explanation(&mut app, "Filename"),
        "Example: Release-checklist.png. Uploads get a neutral name."
    );

    // img.fish never gets the title, whatever the switch says.
    assert_eq!(
        explanation(&mut app, "Use the window title in uploads"),
        "Anyone with a link can read it, except on img.fish. Titles can contain names, subjects, \
         and addresses."
    );

    click(&mut app, "send-window-title");
    assert!(draft(&mut app, |draft| draft
        .capture_naming
        .send_window_title));
    assert_eq!(
        explanation(&mut app, "Filename"),
        "Example: Release-checklist.png. Anyone with a link can see it."
    );
}

#[gpui_kit::test]
fn a_forced_proxy_is_shown_and_leaves_the_preference_alone(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Privacy);

    assert!(app.offers("require-proxy"));
    assert!(!is_on(&mut app, "require-proxy"));

    let test = &app.test;

    app.cx.update(|cx| test.force_proxy(cx));
    app.settle();
    assert!(is_on(&mut app, "require-proxy"));
    assert!(!app.offers("require-proxy"));

    click(&mut app, "require-proxy");
    assert!(!is_dirty(&mut app));
    assert!(!draft(&mut app, |draft| draft.privacy.require_tor));
}

#[gpui_kit::test]
fn a_hidden_window_comes_back_with_the_draft(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Privacy);

    app.change(|desktop| {
        desktop.edit_settings(|draft| {
            draft.capture_naming.mode = CaptureNameMode::Custom;
            "holiday".clone_into(&mut draft.capture_naming.custom_name);
        });
    });
    // Where a window cannot be hidden, it is closed, and another one opens.
    app.hide_during(|_| {});

    assert_eq!(app.find("settings-title").label(), Some("Privacy"));
    assert_eq!(app.value("custom-name"), "holiday");
    assert_eq!(bar(&mut app).as_deref(), Some("2 unsaved changes"));
}

#[gpui_kit::test]
fn a_refused_setup_explains_itself_on_this_page(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "sound");
    app.change(Desktop::restart_setup);
    assert!(app.shows("settings-error"));

    click(&mut app, "dismiss-error");
    assert!(!app.shows("settings-error"));
    assert!(is_dirty(&mut app));
}

#[gpui_kit::test]
fn the_setup_waits_for_a_decision_about_the_draft(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let is_silent = |app: &mut TestApp<'_>| app.config(|config| !config.behavior.completion_sound);

    click(&mut app, "sound");
    assert!(is_silent(&mut app));

    // "Cancel" and Esc leave everything as it was, and the focus is back at the button.
    for (errand, cancel) in [
        ("restart-setup", Some("do-not-restart")),
        ("reset-settings", Some("do-not-reset")),
        ("restart-setup", None),
    ] {
        click(&mut app, errand);
        assert!(app.shows("unsaved-question"));

        if let Some(cancel) = cancel {
            click(&mut app, cancel);
        } else {
            app.press("escape");
        }

        assert!(!app.shows("unsaved-question"));
        assert!(!app.shows("setup-title"));
        assert!(is_dirty(&mut app));
        assert_eq!(app.find(errand).focused(), Some(true));
    }

    // The first answer has the focus.
    click(&mut app, "restart-setup");
    assert_eq!(app.find("save-and-restart").focused(), Some(true));
    app.press("enter");
    assert!(app.shows("setup-title"));
    assert!(!is_silent(&mut app));
}

#[gpui_kit::test]
fn a_draft_can_be_dropped_for_the_setup(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let before = app.config(|config| config.behavior.completion_sound);

    click(&mut app, "sound");
    click(&mut app, "restart-setup");
    click(&mut app, "discard-and-restart");
    assert!(app.shows("setup-title"));
    assert_eq!(
        app.config(|config| config.behavior.completion_sound),
        before
    );
}

#[gpui_kit::test]
fn a_draft_that_cannot_be_saved_keeps_the_setup_closed(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.capture_naming.mode = CaptureNameMode::Custom);
    });
    click(&mut app, "restart-setup");
    click(&mut app, "save-and-restart");
    assert!(!app.shows("setup-title"));
    assert_eq!(app.find("custom-name").focused(), Some(true));
}

#[gpui_kit::test]
fn the_appearance_changes_at_once_and_with_the_draft(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, |config| {
        config.appearance = Appearance::Light;
    });
    let is_dark = |app: &mut TestApp<'_>| app.with(|_, cx| cx.tk().dark);

    assert!(!is_dark(&mut app));

    click_label(&mut app, "Appearance: Dark");
    assert!(is_dark(&mut app));
    assert_eq!(app.config(|config| config.appearance), Appearance::Light);

    click(&mut app, "discard-settings");
    assert!(!is_dark(&mut app));
}

#[gpui_kit::test]
fn a_newer_version_is_offered(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    assert_eq!(app.find("version-action").label(), Some("Check now"));

    app.change(|desktop| {
        desktop.state.update = UpdateState::Available {
            version: "9.9.9".to_owned(),
            url: "https://releases.example/9.9.9".to_owned(),
        };
    });
    assert!(app.offers("version-action"));
    assert_eq!(app.find("version-action").label(), Some("View release"));
    assert!(app.with(|window, _| words(window).iter().any(|word| word.contains("9.9.9"))));
}

#[gpui_kit::test]
fn the_latest_version_can_be_asked_for(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    app.tab_to("version-action");
    app.press("enter");
    assert_eq!(
        app.state(|state| state.update.clone()),
        UpdateState::Checking
    );

    app.change(|desktop| desktop.state.update = UpdateState::Current);
    app.wait(A_WHILE);
    assert!(app.says("You have the latest version."));
    assert_eq!(
        app.find("version-action").focused(),
        Some(true),
        "it can be asked again"
    );
}

/// Nothing floats over the settings. A message has a place of its own, and can be closed.
#[gpui_kit::test]
fn a_message_of_another_page_covers_nothing(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "sound");
    app.change(|desktop| {
        desktop.tell(Status::new(
            Tone::Failure,
            "Capture failed",
            "no screen was found",
        ));
    });
    app.wait(A_WHILE);

    let page = app.find("settings-content").bounds();
    let news = app.find("news").bounds();

    assert!(page.bottom() <= news.top());
    assert!(news.bottom() <= app.find("save-bar").bounds().top());

    app.click("close-news");
    app.wait(A_WHILE);
    assert!(!app.shows("news"));
    assert!(app.find("settings-content").bounds().bottom() > page.bottom());

    // It is not told a second time on another page.
    app.change(|desktop| desktop.show_page(Page::History));
    assert!(!app.shows("show-capture"));
}
