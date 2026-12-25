//! Nothing is cut off, covered, or squeezed, whatever is typed.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    ElementId, TestAppContext, px,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use sharer::{
    config::{CaptureNameMode, SettingsMode},
    upload::UploaderKind,
};

use super::{A_WHILE, click_label, configured, draft, on, turn_wheel};
use crate::{
    app::state::SettingsSection,
    ui::{
        hosts::{WITH_CONNECTION, WITHOUT_ACCOUNT},
        tests::harness::TestApp,
    },
};

#[gpui_kit::test]
fn a_section_is_complete_in_its_first_frame(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::General, |config| {
        config.settings_mode = SettingsMode::Advanced;
        config.uploader_kind = UploaderKind::Litterbox;
        config.capture_naming.mode = CaptureNameMode::Custom;
        "holiday".clone_into(&mut config.capture_naming.custom_name);
    });

    app.change(|desktop| desktop.edit_settings(|draft| draft.privacy.remove_exif = true));

    for (section, last) in [
        (SettingsSection::Upload, "change-uploads"),
        (SettingsSection::Privacy, "require-proxy"),
    ] {
        let desktop = app.test.entity.clone();
        let first = Rc::new(Cell::new(None));
        let seen = Rc::clone(&first);

        app.with(|window, cx| {
            desktop.update(cx, |desktop, cx| {
                desktop.show_settings(section);
                cx.notify();
            });
            // The page hears about the section, and then this draws the first frame with it.
            window.defer(cx, move |window, cx| {
                window.render_frame(cx);
                seen.set(Some(window.find(last).bounds()));
            });
        });

        app.settle();
        app.settle();
        assert_eq!(first.get(), Some(app.find(last).bounds()));
    }
}

#[gpui_kit::test]
fn a_changed_setting_is_not_covered_by_the_bar_that_saves_it(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::General);
    let floor = |app: &mut TestApp<'_>| app.find("settings-content").bounds().bottom();
    let before = floor(&mut app);

    // Turn the wheel until the switch stands on the lower edge of the page.
    let way = before - app.find("sound").bounds().bottom() - px(4.);

    turn_wheel(&mut app, way);
    assert!(app.find("sound").bounds().bottom() > before - px(12.));

    app.click("sound");
    app.wait(A_WHILE);

    let after = floor(&mut app);

    assert!(after < before);
    assert!(app.find("sound").bounds().bottom() <= after);

    // From now on the page stays where it is scrolled to.
    turn_wheel(&mut app, px(-40.));
    let place = app.find("sound").bounds();

    app.click_label("Appearance: Dark");
    assert_eq!(app.find("sound").bounds(), place);
}

/// Whatever is chosen or typed, the names stay readable and no row grows into a column.
#[gpui_kit::test]
fn nothing_is_squeezed_in_the_smallest_window(cx: &mut TestAppContext) {
    const LONG: &str = "a-very-long-name-that-nobody-would-choose-but-everybody-can-type-in-here";

    let mut app = configured(cx, SettingsSection::General, |config| {
        config.settings_mode = SettingsMode::Advanced;
        config.behavior.auto_upload_captures = true;
        config.recording_fps = 47;
        config.recording_max_seconds = 3_599;
        config.capture_naming.mode = CaptureNameMode::Custom;
        LONG.clone_into(&mut config.capture_naming.custom_name);
        config.capture_directory = format!("/home/{LONG}/{LONG}/{LONG}");
    });

    app.resize((640., 460.));

    for section in SECTIONS {
        app.change(|desktop| desktop.show_settings(section));
        fits_the_page(&mut app);
    }

    for kind in WITHOUT_ACCOUNT.into_iter().chain(WITH_CONNECTION) {
        app.change(|desktop| {
            desktop.show_settings(SettingsSection::Upload);
            desktop.edit_settings(|draft| draft.uploader_kind = kind);
        });
        fits_the_page(&mut app);
    }

    for seconds in [0, 1, 5_000, 86_400, 604_799] {
        app.change(|desktop| {
            desktop.edit_settings(|draft| {
                draft.uploader_url = format!("https://{LONG}.files.example/upload");
                draft.lifetime_seconds = seconds;
            });
            desktop.edit_settings(|draft| {
                LONG.clone_into(&mut draft.upload_header_name);
                LONG.clone_into(&mut draft.upload_header_value);
            });
        });
        fits_the_page(&mut app);

        // The pictures and strips of the other sections show the server and its time.
        app.change(|desktop| desktop.show_settings(SettingsSection::Capture));
        fits_the_page(&mut app);
        app.change(|desktop| desktop.show_settings(SettingsSection::Upload));
    }
}

const SECTIONS: [SettingsSection; 4] = [
    SettingsSection::General,
    SettingsSection::Capture,
    SettingsSection::Upload,
    SettingsSection::Privacy,
];

/// Everything ends left of the scrollbar, names have room, and rows have at most four lines.
fn fits_the_page(app: &mut TestApp<'_>) {
    let page = ElementId::from("settings-content");
    let edge = app.find(page.clone()).bounds().right() - px(18.);

    app.with(|window, _| {
        let rows = window.elements().into_iter().filter(|element| {
            element.path().contains(&page) && element.path().last() != Some(&page)
        });

        for element in rows {
            let (path, bounds) = (element.path(), element.bounds());
            let is_name = matches!(
                path.last(),
                Some(ElementId::NamedChild(kind, _)) if **kind == ElementId::from("words")
            );

            assert!(bounds.right() <= edge, "{path:?}");

            if is_name {
                assert!(bounds.size.width >= px(160.), "{path:?}: {bounds:?}");
                assert!(bounds.size.height <= px(76.), "{path:?}: {bounds:?}");
            }
        }
    });
}

/// The segments beside a number that is typed stay as they are.
#[gpui_kit::test]
fn typing_a_time_moves_no_segment(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        "https://files.example/upload".clone_into(&mut config.uploader_url);
        config.lifetime_seconds = 5_000;
    });
    let segments = |app: &mut TestApp<'_>| {
        ["Never", "1 hour", "1 day", "1 week", "Custom"].map(|name| {
            let label = format!("Ask the server to delete after: {name}");

            app.with(|window, _| window.find_by_label(&label).bounds())
        })
    };

    click_label(&mut app, "Delete after, up to one week");

    let before = segments(&mut app);

    for (text, seconds) in [("1", 1), ("604799", 604_799), ("90000000", 604_800)] {
        app.retype(text);
        assert_eq!(
            draft(&mut app, |draft| draft.lifetime_seconds),
            seconds,
            "{text}"
        );
        assert_eq!(segments(&mut app), before, "{text}");
    }
}

/// The kit names the inner entry by its placeholder, which would be cut off in so small a field.
#[gpui_kit::test]
fn an_emptied_number_shows_what_comes_back(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Capture, |config| {
        config.settings_mode = SettingsMode::Advanced;
        config.recording_max_seconds = 300;
    });
    let names = |app: &mut TestApp<'_>| {
        app.with(|window, _| {
            window
                .elements()
                .into_iter()
                .filter(|element| element.focused() == Some(true))
                .filter_map(|element| element.label().map(str::to_owned))
                .collect::<Vec<_>>()
        })
    };

    click_label(&mut app, "Maximum length, up to one hour");
    assert_eq!(names(&mut app), ["Maximum length"]);

    app.press("end");
    app.press("backspace");
    // The number is seen. The name is out of sight, and still what a screen reader says.
    let name = names(&mut app).join(" ");

    assert_eq!(
        name.split_whitespace().collect::<Vec<_>>(),
        ["5", "Maximum", "length"]
    );

    app.retype("7");
    assert_eq!(names(&mut app), ["Maximum length"]);
}
