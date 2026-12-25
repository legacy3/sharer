//! The global shortcuts: recording, refusals, conflicts, and what they cost.

use gpui_kit::{TestAppContext, test::TestWindowExt as _};
use sharer::{clipboard::stand_in, presentation::by_system};

use super::{
    A_WHILE, SAVE, bar, click, click_label, configured, draft, explanation, is_dirty, on, one,
};
use crate::{
    app::state::{Abilities, DeadShortcut, SettingsSection, ShortcutSlot, Status, Tone},
    ui::tests::harness::{TestApp, plain_shortcuts, words},
};

#[gpui_kit::test]
fn a_shortcut_is_recorded_by_mouse_and_keyboard(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "shortcut-clipboard");
    assert!(app.state(|state| state.settings.recording.is_some()));

    app.press("ctrl-shift-u");
    assert!(app.state(|state| state.settings.recording.is_none()));
    assert_eq!(
        draft(&mut app, |draft| draft.shortcuts.clipboard.clone()).to_lowercase(),
        "control+shift+u"
    );
    assert_eq!(
        app.find("shortcut-clipboard").label(),
        Some("Upload clipboard: Ctrl+Shift+U")
    );
    // The new keys in the field are the answer.
    assert_eq!(explanation(&mut app, "Upload clipboard"), "");

    // The field keeps the focus, and the keyboard belongs to the window again.
    assert_eq!(app.find("shortcut-clipboard").focused(), Some(true));
    app.wait(A_WHILE);
    app.press("enter");
    assert!(app.state(|state| state.settings.recording.is_some()));
    app.wait(A_WHILE);
    app.press("escape");
    assert!(app.state(|state| state.settings.recording.is_none()));
    assert_eq!(
        app.find("shortcut-clipboard").label(),
        Some("Upload clipboard: Ctrl+Shift+U")
    );

    app.wait(A_WHILE);
    app.press("enter");
    app.press("backspace");
    assert_eq!(
        app.find("shortcut-clipboard").label(),
        Some("Upload clipboard: Add shortcut")
    );
}

#[gpui_kit::test]
fn keys_that_would_disturb_other_programs_are_refused_with_a_reason(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "shortcut-clipboard");

    for (keys, reason) in [
        ("k", "needed for typing"),
        (by_system("cmd-c", "ctrl-c"), "is Copy in most apps"),
        (by_system("cmd-w", "ctrl-w"), "is Close in most apps"),
        (by_system("cmd-t", "ctrl-t"), "is New tab in most apps"),
        ("ctrl-tab", "is Next tab in most apps"),
        (by_system("cmd-tab", "alt-f4"), "belongs to the system"),
        // Without another key these three remove the shortcut or end the recording.
        ("shift-escape", "belongs to the system"),
        ("ctrl-backspace", "needed for deleting text"),
        ("shift-delete", "needed for deleting text"),
    ] {
        app.press(keys);
        assert!(
            explanation(&mut app, "Upload clipboard").contains(reason),
            "{keys}"
        );
        assert!(app.state(|state| state.settings.recording.is_some()));
    }

    assert!(!is_dirty(&mut app));
}

#[gpui_kit::test]
fn a_shortcut_that_is_taken_can_change_its_owner(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, |config| {
        config.shortcuts.region = "control+shift+KeyR".to_owned();
    });

    click(&mut app, "shortcut-clipboard");
    app.press("ctrl-shift-r");
    assert_eq!(
        explanation(&mut app, "Upload clipboard"),
        "Already used for Capture region"
    );
    assert!(!is_dirty(&mut app));

    click(&mut app, "keep-shortcut");
    assert!(!app.shows("use-here-instead"));
    assert!(!is_dirty(&mut app));

    app.wait(A_WHILE);
    click(&mut app, "shortcut-clipboard");
    app.press("ctrl-shift-r");
    click(&mut app, "use-here-instead");
    assert_eq!(bar(&mut app).as_deref(), Some("2 unsaved changes"));
    assert_eq!(
        app.find("shortcut-region").label(),
        Some("Capture region: Add shortcut")
    );
    assert_eq!(
        app.find("shortcut-clipboard").label(),
        Some("Upload clipboard: Ctrl+Shift+R")
    );
}

#[gpui_kit::test]
fn a_shortcut_is_removed_without_recording(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click_label(&mut app, "Remove the shortcut for Capture full screen");
    assert_eq!(
        app.find("shortcut-screen").label(),
        Some("Capture full screen: Add shortcut")
    );
    assert_eq!(app.state(|state| state.settings.recording), None);
    assert!(
        app.is_focused("shortcut-screen"),
        "the button is gone, and its field takes other keys"
    );
}

#[gpui_kit::test]
fn leaving_the_field_ends_a_recording(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    for elsewhere in ["settings-capture", "sound"] {
        app.change(|desktop| desktop.show_settings(SettingsSection::General));
        click(&mut app, "shortcut-clipboard");
        assert!(app.state(|state| state.settings.recording.is_some()));

        click(&mut app, elsewhere);
        assert_eq!(app.state(|state| state.settings.recording), None);
    }

    // The keyboard is free again.
    app.press(SAVE);
    assert!(!is_dirty(&mut app));
}

#[gpui_kit::test]
fn a_shortcut_that_another_app_has_is_marked_by_name(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, plain_shortcuts);

    app.change(|desktop| {
        desktop
            .state
            .settings
            .dead_shortcuts
            .insert(ShortcutSlot::Region, DeadShortcut::Taken);
    });
    assert_eq!(
        explanation(&mut app, "Capture region"),
        "Ctrl+Shift+F8 is used by another app"
    );

    // Whether other keys are free is not known before they are saved.
    click(&mut app, "shortcut-region");
    app.press("ctrl-alt-r");
    assert!(app.with(|window, _| {
        words(window)
            .iter()
            .all(|word| !word.contains("is used by another app"))
    }));
}

#[gpui_kit::test]
fn keys_that_other_programs_lose_come_with_a_word_about_it(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    click(&mut app, "shortcut-clipboard");
    app.press("ctrl-k");
    assert_eq!(
        app.find("shortcut-clipboard").label(),
        Some("Upload clipboard: Ctrl+K")
    );
    assert_eq!(
        explanation(&mut app, "Upload clipboard"),
        "Ctrl+K will no longer reach other apps."
    );
}

#[gpui_kit::test]
fn escape_keeps_both_shortcuts_of_a_conflict(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, |config| {
        config.shortcuts.region = "control+shift+KeyR".to_owned();
    });

    click(&mut app, "shortcut-clipboard");
    app.press("ctrl-shift-r");
    assert!(app.shows("use-here-instead"));

    // From the field, and from one of the answers.
    for steps in 0..2 {
        for _ in 0..steps {
            app.press("tab");
        }

        app.press("escape");
        assert!(!app.shows("use-here-instead"));
        assert!(!is_dirty(&mut app));
        assert_eq!(app.find("shortcut-clipboard").focused(), Some(true));

        app.wait(A_WHILE);
        app.press("enter");
        app.press("ctrl-shift-r");
        assert!(app.shows("use-here-instead"));
    }
}

/// Where the lower edge would hide the answer, the page moves.
#[gpui_kit::test]
fn an_answer_to_keys_is_in_view(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    app.resize((640., 460.));

    let page = app.find("settings-content").bounds();
    let field = app.find("shortcut-clipboard").bounds();

    // The field stands on the lower edge, and there is no room for a line below it.
    app.resize((
        640.,
        (460. - f32::from(page.bottom() - field.bottom()) + 4.).max(300.),
    ));
    click(&mut app, "shortcut-clipboard");
    app.press("ctrl-w");
    assert!(app.with(|window, _| {
        window
            .find(one("explanation", "Upload clipboard"))
            .visible()
    }));
}

#[gpui_kit::test]
fn a_key_that_windows_keeps_can_be_freed_there(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, |config| {
        config.shortcuts.screen = "PrintScreen".to_owned();
    });

    assert!(!app.shows("open-windows-settings"));
    app.change(|desktop| {
        let settings = &mut desktop.state.settings;

        settings
            .dead_shortcuts
            .insert(ShortcutSlot::Screen, DeadShortcut::TakenByWindows);
        settings.hotkeys = Status::new(Tone::Caution, "Not all shortcuts work", "");
    });
    assert_eq!(
        explanation(&mut app, "Capture full screen"),
        by_system(
            "F13 is used by Windows or another app",
            "PrtSc is used by Windows or another app"
        )
    );
    assert!(app.offers("open-windows-settings"));
}

/// The answer is there when the keys are pressed, and not only after they were saved.
#[gpui_kit::test]
fn keys_of_another_app_are_marked_before_they_are_saved(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);

    app.change(|desktop| {
        desktop
            .state
            .settings
            .refused_shortcuts
            .insert("control+shift+4".to_owned(), DeadShortcut::Taken);
        desktop.edit_settings(|draft| draft.shortcuts.region = "control+shift+4".to_owned());
    });
    assert_eq!(
        explanation(&mut app, "Capture region"),
        "Ctrl+Shift+4 is used by another app"
    );

    // Other keys are not marked with it, and pressing them asks again.
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.shortcuts.region = "control+shift+5".to_owned());
    });
    assert!(!app.shows(one("explanation", "Capture region")));
}

#[gpui_kit::test]
fn a_desktop_that_keeps_its_keys_gets_commands_for_them(cx: &mut TestAppContext) {
    stand_in::install();
    let mut app = on(cx, SettingsSection::General);
    let command = |app: &mut TestApp<'_>, id| {
        let line = app.with(|window, _| window.try_find(one("command", id)));

        line.and_then(|line| line.value().map(ToOwned::to_owned))
    };

    app.change(|desktop| {
        desktop.state.abilities = Abilities {
            hears_shortcuts: false,
            records: false,
            knows_windows: false,
        };
    });

    for (id, action) in [
        ("shortcut-region", "region"),
        ("shortcut-screen", "screen"),
        ("shortcut-clipboard", "clipboard"),
    ] {
        assert!(!app.shows(id), "there is no field for keys");
        assert!(
            command(&mut app, id).is_some_and(|line| line.ends_with(&format!(" --start {action}")))
        );
    }

    // Nothing is offered that would only fail.
    assert_eq!(command(&mut app, "shortcut-recording"), None);

    let region = command(&mut app, "shortcut-region");

    click(&mut app, one("copy-command", "shortcut-region"));
    assert_eq!(stand_in::read(), region);

    // No other words promise keys.
    assert_eq!(
        explanation(&mut app, "Start at login"),
        "Starts hidden in the tray."
    );
    assert!(!explanation(&mut app, "Quit").contains("Shortcuts"));
}
