//! Where captures go, and the numbers of a recording.

use gpui_kit::{TestAppContext, test::TestQueryExt as _};
use sharer::{config::SettingsMode, upload::UploaderKind};

use super::{
    A_WHILE, SAVE, bar, click, click_label, configured, draft, explanation, is_dirty, is_on, on,
    one,
};
use crate::{app::state::SettingsSection, ui::tests::harness::TestApp};

#[gpui_kit::test]
fn a_chosen_folder_appears_in_its_field(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Capture);
    let folder = app.test.file("elsewhere");

    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    click(&mut app, "choose-folder");
    assert_eq!(app.effects(), ["PickCaptureFolder"]);

    app.change(|desktop| desktop.capture_folder_chosen(&folder));
    assert_eq!(app.value("folder"), folder.display().to_string());
    assert_eq!(bar(&mut app).as_deref(), Some("1 unsaved change"));

    click(&mut app, "discard-settings");
    assert_eq!(
        app.value("folder"),
        app.config(|config| config.capture_directory.clone())
    );
}

#[gpui_kit::test]
fn captures_always_have_a_place(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Capture, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
        config.behavior.auto_upload_captures = true;
        config.behavior.save_captures = false;
    });

    assert!(!app.offers("choose-folder"));

    click(&mut app, "upload-captures");
    assert!(is_on(&mut app, "save-captures"));
    assert!(!app.offers("save-captures"));
    assert!(app.offers("choose-folder"));

    click(&mut app, "save-settings");
    assert!(app.config(|config| config.behavior.save_captures));
}

#[gpui_kit::test]
fn a_folder_that_cannot_work_is_not_saved(cx: &mut TestAppContext) {
    const COMPLETE: &str = "Enter a full path, or choose a folder";

    let mut app = on(cx, SettingsSection::Capture);
    let before = app.config(|config| config.capture_directory.clone());

    click(&mut app, "folder");

    for path in ["", "relative/path"] {
        app.retype(path);

        if path.is_empty() {
            app.press("backspace");
        }

        assert_eq!(bar(&mut app).as_deref(), Some(COMPLETE), "{path}");
        assert!(!app.offers("save-settings"), "{path}");

        // The shortcut does not get past it either.
        app.press(SAVE);
        assert_eq!(explanation(&mut app, "Capture folder"), COMPLETE);
        assert_eq!(app.find("folder").focused(), Some(true));
    }

    // This one is complete, and stands inside of a file.
    let file = app.test.file("not-a-folder").join("captures");

    app.retype(&file.display().to_string());
    assert!(app.offers("save-settings"));
    click(&mut app, "settings-general");
    click(&mut app, "save-settings");
    assert_eq!(
        app.config(|config| config.capture_directory.clone()),
        before
    );
    assert_eq!(
        draft(&mut app, |draft| draft.capture_directory.clone()),
        file.display().to_string()
    );

    // The bar leads there, and names the same reason.
    assert_eq!(
        app.state(|state| state.settings.section),
        SettingsSection::Capture
    );
    assert_ne!(explanation(&mut app, "Capture folder"), "");
    assert_eq!(
        bar(&mut app).unwrap(),
        explanation(&mut app, "Capture folder")
    );
    assert!(app.shows("show-problem"));
}

#[gpui_kit::test]
fn a_folder_is_created_with_the_settings(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Capture);
    let file = app.test.file("beside");
    let folder = file.with_file_name("captures").join("work");

    click(&mut app, "folder");
    app.retype(&folder.display().to_string());
    click(&mut app, "save-settings");
    assert!(!is_dirty(&mut app));
    assert!(folder.is_dir());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

#[gpui_kit::test]
fn numbers_stay_within_their_limits(cx: &mut TestAppContext) {
    const RATE: &str = "Frame rate, 1 to 60";

    let mut app = on(cx, SettingsSection::Capture);
    let has_exact_field =
        |app: &mut TestApp<'_>| app.with(|window, _| window.try_find_by_label(RATE).is_some());

    assert!(!has_exact_field(&mut app));

    // Whoever clicks "Custom" can type at once.
    click_label(&mut app, "Frame rate: Custom");
    assert!(has_exact_field(&mut app));
    assert!(!is_dirty(&mut app));
    app.retype("240");
    assert_eq!(draft(&mut app, |draft| draft.recording_fps), 60);

    // An empty field means nothing, and the last number comes back.
    app.retype("");
    app.press("backspace");
    assert_eq!(draft(&mut app, |draft| draft.recording_fps), 60);
    click(&mut app, "settings-capture");
    assert_eq!(
        app.with(|window, _| window.find_by_label(RATE).numeric_value()),
        Some(60.)
    );

    click_label(&mut app, "Frame rate: 15 fps");
    assert_eq!(draft(&mut app, |draft| draft.recording_fps), 15);
    assert!(!has_exact_field(&mut app));
}

/// The switch is at the foot of the list, and what it brings can be below the lower edge.
#[gpui_kit::test]
fn all_options_are_shown_where_they_appear(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Capture);
    let last = one("words", "Maximum file size");

    assert!(!app.shows(last.clone()));
    app.click("all-options");
    app.wait(A_WHILE);
    assert!(app.find(last.clone()).visible());

    app.click("all-options");
    assert!(!app.shows(last));
}

#[gpui_kit::test]
fn change_leads_to_an_option_that_was_hidden(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Capture);

    click(&mut app, "change-limits");
    assert_eq!(
        app.config(|config| config.settings_mode),
        SettingsMode::Advanced
    );
    // Which options are shown is no part of the draft.
    assert!(!is_dirty(&mut app));

    // The focus is in the field, which counts minutes.
    app.retype("3");
    assert_eq!(draft(&mut app, |draft| draft.recording_max_seconds), 180);
    app.retype("90");
    assert_eq!(draft(&mut app, |draft| draft.recording_max_seconds), 3_600);

    click(&mut app, "all-options");
    assert_eq!(
        app.config(|config| config.settings_mode),
        SettingsMode::Simple
    );
}
