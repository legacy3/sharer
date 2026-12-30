//! The settings page without a mouse.

use gpui_kit::{
    ElementId, Role, TestAppContext, px,
    test::{ElementSnapshot, TestQueryExt as _},
};
use sharer::{
    config::{AppConfig, Appearance, CaptureNameMode, SettingsMode},
    upload::UploaderKind,
};

use super::{click, configured, draft, on, one, turn_wheel};
use crate::{
    app::state::SettingsSection,
    ui::{motion, tests::harness::TestApp},
};

#[gpui_kit::test]
fn sections_are_reached_by_mouse_and_with_the_arrow_keys(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "settings-upload");
    assert_eq!(
        app.state(|state| state.settings.section),
        SettingsSection::Upload
    );
    assert_eq!(app.find("settings-title").label(), Some("Upload"));
    assert_eq!(app.find("settings-upload").selected(), Some(true));

    app.press("down");
    assert_eq!(app.find("settings-title").label(), Some("Privacy"));
    assert_eq!(app.find("settings-privacy").focused(), Some(true));

    app.press("down");
    assert_eq!(app.find("settings-title").label(), Some("General"));

    app.press("up");
    assert_eq!(app.find("settings-title").label(), Some("Privacy"));
}

#[gpui_kit::test]
fn the_sections_are_reached_without_a_mouse(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    app.tab_to("settings-general");
    app.press("down");
    assert_eq!(app.find("settings-title").label(), Some("Capture"));
    assert_eq!(app.find("settings-capture").focused(), Some(true));

    app.press("end");
    assert_eq!(app.find("settings-title").label(), Some("Privacy"));
    app.press("home");
    assert_eq!(app.find("settings-title").label(), Some("General"));
}

/// Everything that can be pressed or typed into, compared with everything that Tab visits.
#[gpui_kit::test]
fn tab_visits_every_control_of_every_section(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, everything);

    // The save bar and the question before the setup have controls too.
    app.change(|desktop| desktop.edit_settings(|draft| draft.privacy.remove_exif = true));
    click(&mut app, "reset-settings");
    assert!(app.shows("save-and-reset"));

    for section in [
        SettingsSection::General,
        SettingsSection::Capture,
        SettingsSection::Upload,
        SettingsSection::Privacy,
    ] {
        app.change(|desktop| desktop.show_settings(section));

        let controls = controls(&mut app);
        let visited = walk(&mut app);

        assert!(controls.len() > 8, "{section:?}: {controls:?}");

        for control in &controls {
            assert!(visited.contains(control), "{section:?}: {control:?}");
        }

        for stop in &visited {
            assert!(controls.contains(stop), "{section:?}: {stop:?}");
        }
    }
}

/// Settings under which every control of the page is there.
fn everything(config: &mut AppConfig) {
    config.settings_mode = SettingsMode::Advanced;
    config.uploader_kind = UploaderKind::Custom;
    config.lifetime_seconds = 5_000;
    config.recording_fps = 47;
    config.capture_naming.mode = CaptureNameMode::Custom;
    "holiday".clone_into(&mut config.capture_naming.custom_name);
}

type Path = Vec<ElementId>;

/// What the keyboard has to reach. Of options that belong together that is the chosen one.
fn controls(app: &mut TestApp<'_>) -> Vec<Path> {
    app.with(|window, _| {
        window
            .elements()
            .into_iter()
            .filter(is_control)
            .filter(|element| {
                let is_option = matches!(element.role(), Some(Role::Tab | Role::RadioButton));

                !is_option || element.selected() == Some(true) || element.checked() == Some(true)
            })
            .map(|element| element.path().to_vec())
            .collect()
    })
}

fn is_control(element: &ElementSnapshot) -> bool {
    element.role().is_some() && element.focused().is_some() && element.disabled() != Some(true)
}

/// Press Tab until the focus is where it was after the first time.
fn walk(app: &mut TestApp<'_>) -> Vec<Path> {
    let mut visited = Vec::new();

    for _ in 0..80 {
        app.press("tab");

        let place = app.with(|window, _| {
            window
                .elements()
                .into_iter()
                .find(|element| is_control(element) && element.focused() == Some(true))
                .map(|element| (element.path().to_vec(), element.visible()))
        });
        let Some((path, is_visible)) = place else {
            continue;
        };

        assert!(is_visible, "{path:?}");

        if visited.first() == Some(&path) {
            return visited;
        }

        visited.push(path);
    }

    panic!("the focus never comes back");
}

#[gpui_kit::test]
fn the_hosts_are_one_stop_and_change_with_the_arrow_keys(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Upload);
    let host = |name| one("host", name);

    while app.find(host("img.fish")).focused() != Some(true) {
        app.press("tab");
    }

    for (key, name) in [
        ("right", "Catbox"),
        ("down", "Litterbox"),
        // The others are not shown, so this is the end.
        ("down", "img.fish"),
        ("up", "Litterbox"),
        ("home", "img.fish"),
        ("end", "Litterbox"),
    ] {
        app.press(key);
        assert_eq!(app.find(host(name)).focused(), Some(true), "{key}");
        assert_eq!(app.find(host(name)).checked(), Some(true), "{key}");
    }

    // The next stop is no other host.
    app.press("tab");
    assert_eq!(app.find("more-hosts").focused(), Some(true));
    app.press("enter");
    app.press("shift-tab");
    app.press("end");
    assert_eq!(
        draft(&mut app, |draft| draft.uploader_kind),
        UploaderKind::Custom
    );
}

#[gpui_kit::test]
fn the_looks_are_one_stop_and_change_with_the_arrow_keys(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, |config| {
        config.appearance = Appearance::System;
    });
    let look = |name| one("appearance", name);

    while app.find(look("System")).focused() != Some(true) {
        app.press("tab");
    }

    app.press("right");
    assert_eq!(app.find(look("Light")).focused(), Some(true));
    app.press("end");
    assert_eq!(draft(&mut app, |draft| draft.appearance), Appearance::Dark);
    app.press("tab");
    assert_eq!(app.find("version-action").focused(), Some(true));
}

#[gpui_kit::test]
fn keys_without_another_use_scroll_the_page(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let top = |app: &mut TestApp<'_>| app.find("shortcuts-title").bounds().top();
    let start = top(&mut app);

    for (key, is_further) in [("pagedown", true), ("home", false), ("down", true)] {
        app.press(key);
        assert_eq!(top(&mut app) < start, is_further, "{key}");
    }

    app.press("end");
    assert!(app.find("reset-settings").visible());

    // A switch does nothing with these keys. The focus stays there, and does not pull back.
    app.press("home");
    app.tab_to("start-at-login");
    app.press("end");
    assert!(app.find("reset-settings").visible());
    app.press("escape");
    assert!(app.find("reset-settings").visible());

    // In a text field they belong to the text.
    app.change(|desktop| desktop.show_settings(SettingsSection::Capture));
    app.click("folder");

    let place = app.find("folder").bounds();

    for key in ["end", "home", "pagedown"] {
        app.press(key);
        assert_eq!(app.find("folder").bounds(), place, "{key}");
    }
}

#[gpui_kit::test]
fn the_focus_brings_its_whole_row_into_view(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        config.settings_mode = SettingsMode::Advanced;
    });

    app.resize((1000., 460.));

    let id = |name| one("explanation", name);
    let page = app.find("settings-content").bounds();
    // The fade covers this much at both edges.
    let (top, bottom) = (page.top() + px(8.), page.bottom() - px(8.));

    click(&mut app, "server-address");

    for (control, name) in [
        ("header-name", "Header name"),
        ("header-value", "Header value"),
    ] {
        while app.find(control).focused() != Some(true) {
            app.press("tab");
        }

        assert!(app.find(id(name)).bounds().bottom() <= bottom, "{name}");
    }

    // The wheel hides the field, and the first letter brings it back.
    turn_wheel(&mut app, px(200.));
    assert!(app.find("header-value").bounds().bottom() > bottom);
    app.press("a");
    assert!(app.find(id("Header value")).bounds().bottom() <= bottom);

    turn_wheel(&mut app, px(-2000.));

    while app.find("server-address").focused() != Some(true) {
        app.press("shift-tab");
    }

    assert!(app.find("server-address").bounds().top() >= top);
}

/// The save bar leaves with the button that was pressed.
#[gpui_kit::test]
fn the_focus_returns_to_the_last_change_after_saving(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    app.tab_to("sound");

    for button in ["save-settings", "discard-settings"] {
        app.press("space");
        app.tab_to(button);
        app.press("enter");
        assert!(!app.shows(button));
        assert!(app.is_focused("sound"), "{button}");
        // The answer of the save bar leaves before the next change.
        app.wait(motion::CONFIRM);
    }
}

/// Its ring lies outside of it.
#[gpui_kit::test]
fn the_edge_of_the_page_does_not_cut_a_lonely_control(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        config.settings_mode = SettingsMode::Advanced;
    });

    for height in [480., 500., 520., 540., 560., 580.] {
        app.resize((1000., height));
        turn_wheel(&mut app, px(2000.));

        for (first, key) in [("server-address", "tab"), ("header-name", "shift-tab")] {
            app.tab_to(first);

            while app.find("server-example").focused() != Some(true) {
                app.press(key);
            }

            let page = app.find("settings-content").bounds();
            let line = app.find("server-example").bounds();

            assert!(line.top() >= page.top() + px(4.), "{height} {key}");
            assert!(line.bottom() <= page.bottom() - px(4.), "{height} {key}");
        }
    }
}

#[gpui_kit::test]
fn a_field_with_a_menu_is_changed_by_the_arrow_keys(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Privacy, |config| {
        config.capture_naming.mode = CaptureNameMode::Friendly;
    });

    app.tab_to("file-name");
    assert_eq!(app.find("file-name").value(), Some("Random words"));
    assert_eq!(app.find("file-name").expanded(), Some(false));

    // The menu begins at the current value, and not at the first one.
    app.press("down");
    assert_eq!(app.find("file-name").expanded(), Some(true));
    app.press("down");
    app.press("enter");
    assert!(app.is_focused("file-name"));
    assert_eq!(app.find("file-name").value(), Some("Random characters"));
    assert_eq!(
        draft(&mut app, |draft| draft.capture_naming.mode),
        CaptureNameMode::Random
    );

    app.press("up");
    app.press("escape");
    assert_eq!(app.find("file-name").value(), Some("Random characters"));
}

#[gpui_kit::test]
fn a_field_at_the_lower_edge_opens_its_menu_above(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Privacy);

    app.tab_to("file-name");

    let below = app.find("file-name").bounds();

    app.press("down");
    assert!(app.find("popup-menu").bounds().top() >= below.bottom());
    app.press("escape");

    app.resize((1000., f32::from(below.bottom()) + 30.));
    app.press("down");

    let menu = app.find("popup-menu").bounds();

    assert!(menu.bottom() <= app.find("file-name").bounds().top());
    assert!(menu.top() >= px(0.));
}
