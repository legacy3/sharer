//! The Capture page in the states of the controller.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use gpui_kit::{DisplayId, Role, TestAppContext, px, test::TestWindowExt as _};
use sharer::{
    capture::{DesktopLayout, DisplayLayout},
    clipboard::stand_in,
    config::AppConfig,
    history::HistoryEntry,
    presentation::{COMPUTER, by_system},
    upload::{UploadPayload, UploaderKind},
};

use super::harness::{LINK, TestApp, plain_shortcuts, recording, uploading, words};
use crate::{
    app::{
        capture::ACCESS_REQUIRED,
        desktop::DesktopEvent,
        job::{FailureStage, JobResult, JobSource, ProcessedUpload},
        picture_file::{HDR_JPEG, Picture},
        shell::testing::{finish_canceled_upload, finish_capture},
        state::{
            Copied, DeadShortcut, Failure, JobFile, NoticeArea, Page, Preview, RefusedFolder,
            SettingsSection, ShortcutSlot, UpdateState, UploadWork, Work,
        },
        tests::support::take_away,
    },
    ui::motion,
};

const CAPTURES: [&str; 3] = ["capture-region", "capture-screen", "record-region"];
const UPLOADS: [&str; 2] = ["upload-clipboard", "upload-file"];

/// Capability URL of an upload. It must never reach the screen.
const DELETION_LINK: &str = "https://files.example/delete/secret";

const ASLEEP: &str = "The host did not answer";

#[gpui_kit::test]
fn every_key_asks_for_its_job(cx: &mut TestAppContext) {
    for (key, effect) in [
        ("capture-region", "SelectRegion"),
        ("capture-screen", "CaptureScreen"),
        ("record-region", "SelectRegion"),
        ("upload-file", "PickUploadFile"),
    ] {
        let mut app = TestApp::open(cx);

        app.click(key);
        assert!(app.effects().iter().any(|asked| asked == effect), "{key}");
        app.close();
    }
}

/// Remote Desktop brings a display of another size, and nobody leaves the window for that.
#[gpui_kit::test]
fn the_page_follows_the_displays_while_it_is_open(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.looked_at_desktop();
    app.cx.simulate_display_added(DisplayId::new(7), None);
    assert!(app.looked_at_desktop());

    app.cx.simulate_display_removed(DisplayId::new(7));
    assert!(app.looked_at_desktop());
}

#[gpui_kit::test]
fn the_page_asks_on_which_of_several_displays_the_pointer_is(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let display = |left, is_in_use| DisplayLayout {
        place: [left, 0., 1000., 800.],
        pixels: (1000, 800),
        is_in_use,
    };
    let mut looks = |displays: Vec<DisplayLayout>| {
        app.change(|desktop| {
            desktop.desktop_changed(DesktopLayout {
                displays,
                windows: Vec::new(),
            });
        });
        app.looked_at_desktop();
        app.with(|window, cx| window.hover("capture-screen", cx));

        let looked = app.looked_at_desktop();

        app.with(|window, cx| window.hover("destination", cx));
        looked
    };

    assert!(looks(vec![display(0., true), display(1000., false)]));
    assert!(!looks(vec![display(0., true)]), "there is no other one");
}

#[gpui_kit::test]
fn a_history_is_only_called_empty_after_it_was_read(cx: &mut TestAppContext) {
    const NOTHING: &str = "No captures yet. They appear here, ready to copy, open, or share.";

    let mut app = TestApp::open(cx);

    assert!(!app.says(NOTHING));
    app.answer_history();
    assert!(app.says(NOTHING));
}

#[gpui_kit::test]
fn the_clipboard_and_the_result_are_sent_at_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.click("upload-clipboard");
    assert!(matches!(
        app.test.jobs.try_recv().unwrap().source,
        JobSource::Clipboard
    ));

    app.change(|desktop| desktop.state.work = Work::Idle);
    app.show_saved_capture();
    app.click("upload-result");
    assert!(matches!(
        app.test.jobs.try_recv().unwrap().source,
        JobSource::ExistingLocal(_)
    ));
    assert!(app.shows("cancel-upload"));
    assert!(app.shows("copy-image"), "the result stays while it travels");
}

#[gpui_kit::test]
fn a_file_has_its_name_and_its_actions_while_it_travels(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ready = |file: &Path, saved: bool| {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let entry = saved.then(|| Box::new(HistoryEntry::local(name.clone(), 13, file)));

        DesktopEvent::Job(JobResult::FileReady {
            file: JobFile {
                name,
                size_bytes: 13,
                ..JobFile::default()
            },
            saved: entry,
        })
    };
    let notes = app.test.file("notes.txt");
    let picture = app.test.file("region.png");

    app.click("upload-clipboard");
    assert!(!app.shows("upload-name"));
    app.change(|desktop| desktop.handle(ready(&notes, false), Instant::now()));
    assert_eq!(app.find("upload-name").value(), Some("notes.txt"));

    // A new capture is a file like any other as soon as it is saved.
    app.change(|desktop| {
        desktop.state.work = Work::Saving;
        desktop.handle(ready(&picture, true), Instant::now());
    });
    assert_eq!(app.find("result-name").label(), Some("region.png"));

    for button in ["copy-image", "open-file", "cancel-upload"] {
        assert!(app.offers(button), "{button}");
    }
}

#[gpui_kit::test]
fn keys_that_another_app_has_are_not_offered_as_a_way(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, plain_shortcuts);
    let label = |app: &mut TestApp<'_>, key: &'static str| {
        app.find(key).label().map(ToOwned::to_owned).unwrap()
    };

    assert!(!app.shows("change-shortcut"));
    app.change(|desktop| {
        desktop
            .state
            .settings
            .dead_shortcuts
            .insert(ShortcutSlot::Region, DeadShortcut::Taken);
    });
    assert_eq!(
        label(&mut app, "capture-region"),
        "Capture region, Ctrl+Shift+F8 is taken"
    );
    assert_eq!(
        label(&mut app, "capture-screen"),
        "Full screen, Ctrl+Shift+F10"
    );
    assert_eq!(
        label(&mut app, "dead-shortcut"),
        "Ctrl+Shift+F8 is used by another app. Capture region needs other keys."
    );

    app.click("change-shortcut");
    assert_eq!(app.state(|state| state.page), Page::Settings);
    assert!(app.shows("shortcut-region"));
}

#[gpui_kit::test]
fn a_desktop_that_keeps_its_keys_is_not_promised_any(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, plain_shortcuts);
    let promised = |app: &mut TestApp<'_>| {
        let names = app.with(|window, _| words(window));
        let painted = app.painted();

        ["Ctrl+Shift+F8", "Ctrl+Shift+F9", "Ctrl+Shift+F10"].map(|keys| {
            names.iter().any(|name| name.contains(keys))
                || painted.iter().any(|text| text.contains(keys))
        })
    };

    assert_eq!(promised(&mut app), [true; 3]);
    app.change(|desktop| desktop.state.abilities.hears_shortcuts = false);
    assert_eq!(app.find("capture-region").label(), Some("Capture region"));
    assert_eq!(app.find("record-region").label(), Some("Record region"));
    assert_eq!(promised(&mut app), [false; 3]);
    assert!(app.offers("record-region"));

    app.change(|desktop| desktop.state.abilities.records = false);
    assert!(!app.offers("record-region"));
    assert!(app.offers("capture-region"));

    assert!(app.says("Capture a region or\u{a0}window"));
    app.change(|desktop| desktop.state.abilities.knows_windows = false);
    assert!(app.says("Capture a\u{a0}region"));
}

#[gpui_kit::test]
fn an_empty_bench_starts_a_capture(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.click("bench");

    assert_eq!(app.effects(), ["SelectRegion"]);
}

#[gpui_kit::test]
fn a_long_name_of_a_host_has_room(cx: &mut TestAppContext) {
    const HOST: &str = "share.design-department.example-company.com";

    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Custom;
        config.uploader_url = format!("https://{HOST}/upload");
    });

    for size in [(1000., 680.), (1720., 1050.)] {
        app.resize(size);

        // The frame around the words is drawn for this width.
        let line = app
            .find(format!("Click here, or drop a file to upload it to {HOST}"))
            .bounds();

        assert!(line.size.width <= px(320.), "{size:?}: {line:?}");

        let deck = app.find("deck").bounds();

        for key in UPLOADS {
            let key = app.find(key).bounds();

            assert!(key.size.width > px(200.), "{size:?}: {key:?}");
            assert!(key.right() < deck.right(), "{size:?}: {key:?}");
        }
    }
}

#[gpui_kit::test]
fn keys_lie_flat_while_something_runs(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    assert!(CAPTURES.iter().chain(&UPLOADS).all(|key| app.offers(*key)));

    app.change(|desktop| desktop.state.work = Work::Uploading(UploadWork::default()));
    assert!(CAPTURES.iter().chain(&UPLOADS).all(|key| !app.offers(*key)));

    app.click("capture-region");
    assert_eq!(app.effects(), Vec::<String>::new());
}

#[gpui_kit::test]
fn a_running_recording_can_be_ended_with_the_same_key(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| desktop.state.work = recording());

    assert!(app.offers("record-region"));
    assert!(!app.offers("capture-region"));
    assert!(
        app.find("record-region")
            .label()
            .is_some_and(|label| label.starts_with("Stop recording"))
    );
    assert_eq!(app.find("recording-time").label(), Some("0:00"));
    assert_eq!(app.find("recording-size").value(), Some("640 \u{d7} 480"));

    // The settings of now concern the next capture.
    assert!(!app.state(|state| state.settings.draft.behavior.auto_upload_captures));
    assert!(
        app.find("recording-place")
            .value()
            .is_some_and(|place| place.starts_with("Will be public on"))
    );
}

#[gpui_kit::test]
fn unsaved_settings_are_named_but_stop_nothing(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.behavior.copy_link_after_upload ^= true);
    });
    assert!(app.offers("capture-region"));
    assert!(app.shows("unsaved-settings"));

    app.click("strip-action");
    assert!(app.shows("settings-title"));
}

/// One place, one action: the focus never falls back to the frame of the window.
#[gpui_kit::test]
fn the_focus_stays_where_the_upload_was_started(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| config.uploader_kind = UploaderKind::Litterbox);

    app.show_saved_capture();
    app.tab_to("upload-result");
    app.press("enter");
    assert!(app.is_focused("cancel-upload"));

    app.press("enter");
    assert!(!app.offers("cancel-upload"), "it was canceled already");
    app.change(finish_canceled_upload);
    // An impatient second press of the same key must not begin the upload once more.
    assert!(app.is_focused("result-public"));

    while app.test.jobs.try_recv().is_ok() {}

    app.press("enter");
    assert!(app.test.jobs.try_recv().is_err());
    app.press("tab");
    assert!(app.is_focused("upload-result"));

    // The file of this upload is not on the bench before it has arrived.
    app.change(|desktop| {
        desktop.state.latest.is_source = false;
        desktop.state.work = uploading();
    });
    assert!(app.is_focused("cancel-upload"));
    app.change(|desktop| finish_capture(desktop, None, LINK));
    assert!(app.is_focused("open-link"));
}

#[gpui_kit::test]
fn a_page_with_the_focus_says_its_name(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| desktop.show_settings(SettingsSection::Privacy));
    assert_eq!(app.focused_name().as_deref(), Some("Settings, Privacy"));

    app.change(|desktop| desktop.show_page(Page::Capture));
    assert_eq!(app.focused_name().as_deref(), Some("Capture"));
}

#[gpui_kit::test]
fn a_result_offers_only_what_it_has(cx: &mut TestAppContext) {
    const ALL: [&str; 7] = [
        "copy-link",
        "copy-image",
        "open-file",
        "show-in-folder",
        "upload-result",
        "open-link",
        "open-deletion-page",
    ];
    let mut app = TestApp::open(cx);
    let offered = |app: &mut TestApp<'_>| {
        ALL.into_iter()
            .filter(|id| app.offers(*id))
            .collect::<Vec<_>>()
    };

    app.show_saved_capture();
    assert_eq!(
        offered(&mut app),
        ["copy-image", "open-file", "show-in-folder", "upload-result"]
    );

    app.show_uploaded_capture();
    assert_eq!(
        offered(&mut app),
        [
            "copy-link",
            "copy-image",
            "open-file",
            "show-in-folder",
            "open-link"
        ]
    );

    // The host has deleted the upload by now.
    app.change(|desktop| desktop.state.latest.receipt.link_ends_at = Some(1));
    assert_eq!(
        offered(&mut app),
        ["copy-image", "open-file", "show-in-folder", "upload-result"]
    );

    app.show_uploaded_capture();
    app.change(|desktop| desktop.state.latest.receipt.local_path.clear());
    assert_eq!(offered(&mut app), ["copy-link", "open-link"]);
}

#[gpui_kit::test]
fn a_file_that_is_gone_is_told_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    take_away(app.state(|state| state.latest.receipt.local_path.clone()));
    app.click("open-file");

    assert!(app.state(|state| state.latest.has_lost_its_file()));
    assert_eq!(
        app.find("result-file-gone").label(),
        Some("The file no longer exists. Its public link still works.")
    );
    assert!(!app.shows("failed-action"), "the readout says it already");

    // Other answers are still told below the bench.
    app.change(|desktop| desktop.notify(NoticeArea::Latest, "Could not open the link", true));
    assert!(app.shows("failed-action"));
}

#[gpui_kit::test]
fn a_request_to_wait_leaves_with_what_it_waits_for(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop.state.work = Work::Encoding;
        desktop.ask_to_wait(NoticeArea::Application, "");
    });
    assert!(app.shows("failed-action"));

    // It would read like a failure now, and there is nothing left to wait for.
    app.change(|desktop| desktop.state.work = Work::Idle);
    assert!(!app.shows("failed-action"));
}

#[gpui_kit::test]
fn a_picture_is_copied_as_an_image_and_a_recording_as_a_file(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.click("copy-image");
    let path = app.state(|state| state.latest.receipt.local_path.clone());

    assert_eq!(stand_in::read(), Some(path));
    assert_eq!(app.find("copy-image").label(), Some("Copied"));
    assert!(!app.offers("copy-file"), "that is in the menu");

    let recording = app.test.file("recording.mp4");

    app.change(|desktop| {
        desktop.state.latest.receipt.local_path = recording.to_string_lossy().into_owned();
    });
    assert!(!app.offers("copy-image"));
    assert!(app.offers("copy-file"));
}

#[gpui_kit::test]
fn a_picture_leaves_the_bench_only_where_it_can_be_dropped(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    assert_eq!(app.takes_along("bench-picture"), !cfg!(windows));

    // The menu has the way that works everywhere.
    app.click("result-menu");
    assert!(app.says("Copy file"));
}

#[gpui_kit::test]
fn a_recording_can_be_played_from_its_picture(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    assert!(!app.shows("bench-play"));

    app.change(|desktop| desktop.state.latest.playtime = Some(Duration::from_millis(7600)));
    assert_eq!(app.find("bench-play").label(), Some("Play recording, 0:07"));

    // It opens the file, which is not there any more.
    let path = app.state(|state| state.latest.receipt.local_path.clone());

    take_away(path);
    app.click("bench-play");
    assert!(app.state(|state| state.latest.receipt.local_path.is_empty()));
}

#[gpui_kit::test]
fn a_button_says_what_was_copied_without_a_press(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let label = |app: &mut TestApp<'_>, id: &'static str| {
        app.find(id).label().map(ToOwned::to_owned).unwrap()
    };

    app.show_saved_capture();
    assert_eq!(label(&mut app, "copy-image"), "Copy image");

    // The second one of the same kind is news as well.
    for _ in 0..2 {
        app.change(|desktop| finish_capture(desktop, Some(Copied::Image), ""));
        assert_eq!(label(&mut app, "copy-image"), "Copied");
        app.wait(motion::CONFIRM + Duration::from_millis(100));
        assert_eq!(label(&mut app, "copy-image"), "Copy image");
    }

    for _ in 0..2 {
        app.change(|desktop| finish_capture(desktop, Some(Copied::Link), LINK));
        assert_eq!(label(&mut app, "copy-link"), "Copied");
        app.wait(motion::CONFIRM + Duration::from_millis(100));
        assert_eq!(label(&mut app, "copy-link"), "Copy link");
    }

    // Whatever else happens to the result does not repeat it.
    app.change(|desktop| desktop.state.latest.file_is_gone = false);
    assert_eq!(label(&mut app, "copy-link"), "Copy link");
}

#[gpui_kit::test]
fn deletion_links_are_offered_but_never_displayed(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    assert!(!app.shows("copy-deletion-link"));
    assert!(app.says("The host sent no deletion link."));
    app.change(|desktop| {
        DELETION_LINK.clone_into(&mut desktop.state.latest.receipt.delete_url);
    });

    assert!(app.shows("copy-deletion-link"));
    assert!(!app.says("The host sent no deletion link."));
    app.click("result-menu");
    app.with(|window, cx| window.hover("open-deletion-page", cx));
    app.settle();

    assert!(app.with(|window, _| words(window).iter().all(|word| !word.contains("secret"))));
}

#[gpui_kit::test]
fn a_deletion_link_without_a_record_comes_first(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let top = |app: &mut TestApp, id: &'static str| app.find(id).bounds().top();

    app.show_uploaded_capture();
    app.change(|desktop| {
        DELETION_LINK.clone_into(&mut desktop.state.latest.receipt.delete_url);
        desktop.state.latest.receipt.history_saved = false;
    });
    assert!(top(&mut app, "copy-deletion-link") < top(&mut app, "copy-link"));

    app.change(|desktop| desktop.state.latest.receipt.history_saved = true);
    assert!(top(&mut app, "copy-deletion-link") > top(&mut app, "open-link"));
}

#[gpui_kit::test]
fn without_access_to_the_screen_the_page_leads_to_the_system(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.resize((640., 460.));
    app.fail(FailureStage::Access, ACCESS_REQUIRED);

    assert!(app.tells_screen_reader(ACCESS_REQUIRED));
    assert!(app.says("Open System Settings"));
    assert!(app.find("ended-attempt-action").bounds().bottom() < px(460.));
}

#[gpui_kit::test]
fn a_failed_attempt_stands_beside_the_result_before_it(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.fail(FailureStage::Capture, ASLEEP);
    assert!(app.shows("ended-attempt"), "also when there is no result");

    app.show_saved_capture();
    app.fail(FailureStage::Upload, ASLEEP);
    assert!(app.shows("ended-attempt"));
    assert!(app.offers("copy-image"));

    app.click("ended-attempt-action");
    assert_eq!(
        app.state(|state| state.settings.section),
        SettingsSection::Upload
    );
}

#[gpui_kit::test]
fn a_capture_says_that_it_is_hdr_and_what_a_copy_loses(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    assert!(app.tells_screen_reader("PNG, 640 \u{d7} 400"));
    assert_eq!(
        app.find("copy-image").description(),
        Some("Copy the image, to paste it into another app")
    );

    app.change(|desktop| {
        let mut picture = Picture::sample(640, 400);

        picture.format = HDR_JPEG;
        desktop.state.latest.preview = Preview::Ready(picture);
    });
    assert!(app.tells_screen_reader("HDR JPEG, 640 \u{d7} 400"));
    assert_eq!(
        app.find("copy-image").description(),
        Some("Copies the standard version. Copy file keeps HDR.")
    );
}

/// Another program can have made it smaller since it was captured.
#[gpui_kit::test]
fn the_size_beside_a_capture_is_that_of_its_file(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.change(|desktop| desktop.state.latest.receipt.size_bytes = 900);
    assert!(app.tells_screen_reader("PNG, 640 \u{d7} 400, 900 B"));

    app.change(|desktop| desktop.state.latest.file_bytes = Some(13));
    assert!(app.tells_screen_reader("PNG, 640 \u{d7} 400, 13 B"));
}

#[gpui_kit::test]
fn a_screen_reader_finds_what_stands_beside_a_capture(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
    });

    app.show_saved_capture();

    let folder = app.test.file("region.png");
    let folder = folder.parent().unwrap().display().to_string();

    for words in [
        "PNG, 640 \u{d7} 400",
        &folder,
        "Creates a link that anyone can open for 3\u{a0}days.",
    ] {
        assert!(app.tells_screen_reader(words), "{words}");
    }

    app.click("upload-result");
    app.change(|desktop| desktop.state.work = uploading());

    let progress = app.find("upload-progress");

    assert_eq!(progress.role(), Some(Role::ProgressIndicator));
    assert_eq!(progress.label(), Some("Uploading to Litterbox"));
    assert_eq!(progress.numeric_value(), Some(40.));
    assert!(progress.value().unwrap().starts_with("40%, "));

    app.fail(FailureStage::Upload, ASLEEP);
    assert_eq!(app.find("upload-failure").role(), Some(Role::Label));

    app.show_uploaded_capture();
    assert_eq!(app.find("result-link").value(), Some(LINK));
}

#[gpui_kit::test]
fn a_failed_upload_of_the_result_is_tried_again_in_its_place(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.click("upload-result");
    app.change(|desktop| {
        desktop.state.work = Work::Uploading(UploadWork {
            progress: 0.62,
            ..UploadWork::default()
        });
    });
    app.fail(FailureStage::Upload, ASLEEP);

    assert_eq!(
        app.find("result-public").label(),
        Some("Upload stopped at 62%")
    );
    assert!(!app.shows("ended-attempt"), "the reason is told once");
    assert!(app.offers("upload-result"));
    assert!(app.offers("remedy"));
}

#[gpui_kit::test]
fn a_newer_attempt_stays_failed_after_saving_settings(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.click("upload-clipboard");
    app.fail(FailureStage::Upload, ASLEEP);
    assert!(app.shows("ended-attempt"));
    save_another_setting(&mut app);
    assert!(app.shows("ended-attempt"), "after saving another setting");
}

#[gpui_kit::test]
fn a_failed_upload_of_the_result_stays_failed_until_the_host_changes(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.click("upload-result");
    app.fail(FailureStage::Upload, ASLEEP);
    assert_eq!(app.find("result-public").label(), Some("Upload failed"));
    save_another_setting(&mut app);
    assert_eq!(app.find("result-public").label(), Some("Upload failed"));

    // What one host has refused says nothing about another one.
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.uploader_kind = UploaderKind::Catbox);
        desktop.save_settings();
    });
    assert_eq!(app.find("result-public").label(), Some("Not public"));
    assert_eq!(app.find("upload-result").label(), Some("Upload to Catbox"));
    assert!(!app.shows("upload-failure"));
}

fn save_another_setting(app: &mut TestApp<'_>) {
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.recording_fps = 24);
        desktop.save_settings();
    });
    assert!(!app.state(|state| state.settings.dirty));
}

#[gpui_kit::test]
fn a_failure_leads_to_what_helps(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let way = |app: &mut TestApp<'_>| {
        app.shows("ended-attempt-action")
            .then(|| {
                let action = app.find("ended-attempt-action");

                action.label().map(ToOwned::to_owned)
            })
            .flatten()
    };

    app.fail(FailureStage::UploadKey, "the host did not accept your key");
    assert_eq!(way(&mut app).as_deref(), Some("Check the key\u{2026}"));
    app.fail(FailureStage::Upload, ASLEEP);
    assert_eq!(
        way(&mut app).as_deref(),
        Some("Choose another host\u{2026}")
    );
    app.fail(
        FailureStage::Source,
        "The clipboard contains no file, image, or text",
    );
    assert_eq!(way(&mut app), None, "no host can change that");
}

/// Whoever has to correct something does not look for it as well.
#[gpui_kit::test]
fn the_way_out_leads_to_the_field_itself(cx: &mut TestAppContext) {
    fn custom(name: &'static str, value: &'static str) -> impl FnOnce(&mut AppConfig) {
        move |config| {
            config.uploader_kind = UploaderKind::Custom;
            "https://files.example/upload".clone_into(&mut config.uploader_url);
            name.clone_into(&mut config.upload_header_name);
            value.clone_into(&mut config.upload_header_value);
        }
    }

    fn with_login(header: impl FnOnce(&mut AppConfig)) -> impl FnOnce(&mut AppConfig) {
        |config| {
            header(config);
            "https://user:password@files.example/upload".clone_into(&mut config.uploader_url);
        }
    }

    fn go(cx: &mut TestAppContext, change: impl FnOnce(&mut AppConfig), label: &str, field: &str) {
        let mut app = TestApp::open_with(cx, change);

        app.fail(FailureStage::UploadKey, "the host did not accept it");
        assert_eq!(app.find("ended-attempt-action").label(), Some(label));
        app.click("ended-attempt-action");
        app.settle();
        assert_eq!(app.state(|state| state.page), Page::Settings);
        assert_eq!(app.find(field.to_owned()).focused(), Some(true), "{field}");
        app.close();
    }

    let key = "Check the key\u{2026}";
    let login = "Check the login\u{2026}";

    go(cx, custom("X-Token", "old"), key, "header-value");
    go(cx, custom("", ""), key, "header-value");
    go(cx, with_login(custom("", "")), login, "server-address");
    go(
        cx,
        with_login(custom("X-Token", "old")),
        key,
        "header-value",
    );
    go(
        cx,
        |config| config.uploader_kind = UploaderKind::Imgur,
        key,
        "imgur-key",
    );
}

/// The drive with the chosen folder is away. Both places are named, and one leads to the setting.
#[gpui_kit::test]
fn a_capture_in_another_folder_says_where_it_is_and_leads_to_the_setting(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.change(|desktop| {
        desktop.state.latest.receipt.refused_folder = Some(RefusedFolder {
            path: "/media/usb/Shots".to_owned(),
            reason: "the drive is not there".to_owned(),
        });
    });

    let note = app.find("result-elsewhere").label().map(ToOwned::to_owned);
    let note = note.unwrap_or_default();

    assert!(
        note.starts_with("Not saved in /media/usb/Shots. The drive is not there. Saved in "),
        "{note}"
    );
    assert!(note.ends_with(" instead."), "{note}");

    app.click("change-folder");
    app.settle();
    assert_eq!(
        app.state(|state| (state.page, state.settings.section)),
        (Page::Settings, SettingsSection::Capture)
    );
    assert_eq!(app.find("folder").focused(), Some(true));
}

#[gpui_kit::test]
fn a_dropped_file_that_did_not_arrive_can_be_sent_again(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let path = app.test.file("notes.txt");
    let dropped = path.clone();

    app.change(|desktop| desktop.upload_file(dropped));
    assert!(app.test.jobs.try_recv().is_ok());
    app.fail(FailureStage::Upload, ASLEEP);

    let note = app.find("ended-attempt");

    assert!(
        note.label()
            .unwrap()
            .starts_with("Upload failed. notes.txt. ")
    );
    assert_eq!(app.find("ended-attempt-action").label(), Some("Try again"));
    assert!(app.offers("remedy"), "another host may take it");

    // The file waits for the host that somebody chooses then.
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.uploader_kind = UploaderKind::Catbox);
        desktop.save_settings();
    });
    assert_eq!(
        app.find("ended-attempt").label(),
        Some("Not uploaded. notes.txt")
    );
    assert_eq!(
        app.find("ended-attempt-action").label(),
        Some("Upload to Catbox")
    );
    assert!(!app.shows("remedy"));

    app.click("ended-attempt-action");
    let job = app.test.jobs.try_recv().unwrap();

    assert!(matches!(job.source, JobSource::File(file) if file == path));
    assert!(!app.shows("ended-attempt"));

    // Nothing leads to a file that is not the reason.
    app.fail(FailureStage::Source, "file does not exist");
    assert!(!app.shows("ended-attempt-action"));
}

#[gpui_kit::test]
fn what_a_host_wrote_waits_behind_a_button(cx: &mut TestAppContext) {
    const ANSWER: &str = "HTTP 502: Bad Gateway.";
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.click("upload-result");
    app.fail_with(Failure {
        details: Some(ANSWER.to_owned()),
        ..Failure::new(FailureStage::Upload, "the host has a problem")
    });
    assert_eq!(
        app.find("upload-failure").value(),
        Some(by_system(
            "The host has a problem. Your file is safe on this Mac.",
            "The host has a problem. Your file is safe on this PC."
        ))
    );
    assert!(!app.shows("failure-text"));
    let place = app.find("upload-result").bounds();

    app.click("failure-details");
    assert_eq!(app.find("failure-text").value(), Some(ANSWER));
    assert_eq!(app.find("upload-result").bounds(), place, "nothing moves");
    app.click("failure-details");
    assert!(!app.shows("failure-text"));
}

/// Such a recording is complete, and nobody has tried to upload it.
#[gpui_kit::test]
fn a_warning_is_no_failed_upload(cx: &mut TestAppContext) {
    const WARNING: &str = "The recording reached the 1 GB size limit and stopped";
    let mut app = TestApp::open(cx);
    let path = app.test.file("region.png");
    let result = ProcessedUpload {
        entry: HistoryEntry {
            id: 7,
            ..HistoryEntry::local("region.png".to_owned(), 3, &path)
        },
        was_unwanted: false,
        was_rescued: false,
        history_warning: None,
        clipboard_warning: None,
        copied: None,
        local_copy: Some(path),
        capture_warnings: vec![WARNING.to_owned()],
        refused_folder: None,
        upload_failure: None,
        undecided: None,
        unsaved: None,
        original: None,
        lost_copy: None,
    };

    app.change(|desktop| {
        let result = JobResult::Success(Box::new(result));

        desktop.handle(DesktopEvent::Job(result), Instant::now());
    });
    assert_eq!(app.find("result-public").label(), Some("Not public"));
    assert_eq!(app.find(("result-problem", 0_usize)).label(), Some(WARNING));
}

#[gpui_kit::test]
fn a_running_upload_can_be_cancelled_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.upload_clipboard();
    app.click("cancel-upload");

    assert!(app.state(|state| matches!(state.work, Work::Uploading(upload) if upload.cancelling)));
    assert!(!app.offers("cancel-upload"));

    // The host has everything, so waiting for its answer is a choice again.
    app.change(|desktop| {
        if let Work::Uploading(upload) = &mut desktop.state.work {
            upload.transferred = Some(Instant::now());
        }
    });
    assert_eq!(app.find("cancel-upload").label(), Some("Stop waiting"));
    app.click("cancel-upload");
    assert!(!app.offers("cancel-upload"));
}

/// Where nothing moves, the seconds tell that somebody still waits.
#[gpui_kit::test]
fn waiting_for_the_host_shows_that_it_goes_on(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let sent = |seconds| {
        let since = Instant::now().checked_sub(Duration::from_secs(seconds));

        Work::Uploading(UploadWork {
            progress: 1.,
            transferred: Some(since.unwrap()),
            ..UploadWork::default()
        })
    };

    // The file is not on the bench, so no line leads from there to the host.
    app.change(|desktop| desktop.state.work = sent(0));
    assert!(app.says("Sent. Waiting for img.fish."));
    app.change(|desktop| desktop.state.work = sent(4));
    assert!(app.says("Sent. Waiting for img.fish, 4 s"));

    // On the line a light moves, which not everybody wants to see.
    app.show_saved_capture();
    app.change(|desktop| desktop.state.latest.is_source = true);
    assert!(app.says("Sent. Waiting for img.fish, 4 s"));
    app.with(|_, cx| cx.set_reduce_motion(false));
    app.change(|desktop| desktop.state.work = sent(5));
    assert!(app.says("Sent. Waiting for img.fish."));
}

#[gpui_kit::test]
fn a_capture_that_may_be_public_is_never_called_private(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    assert_eq!(app.find("result-public").label(), Some("Not public"));
    app.change(|desktop| desktop.state.latest.receipt.is_unanswered = true);
    assert_eq!(app.find("result-public").label(), Some("May be public"));
    assert!(app.offers("upload-result"));

    // The reason of the last attempt does not turn it into a plain failure.
    app.change(|desktop| desktop.state.latest.is_source = true);
    app.fail(FailureStage::UploadUnanswered, ASLEEP);
    assert_eq!(app.find("result-public").label(), Some("May be public"));
    assert!(app.shows("upload-failure"));

    // The next attempt was refused, and that says nothing about the one before it.
    app.fail(FailureStage::Upload, ASLEEP);
    assert_eq!(app.find("result-public").label(), Some("Upload failed"));
    let words = app
        .find("upload-failure")
        .value()
        .unwrap_or_default()
        .to_owned();

    assert!(
        words.ends_with("An earlier attempt may have reached the host."),
        "{words}"
    );
}

#[gpui_kit::test]
fn a_new_version_is_announced_below_the_bench(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    assert!(!app.shows("update-available"));
    app.change(|desktop| {
        desktop.state.update = UpdateState::Available {
            version: "9.9.9".to_owned(),
            url: "https://example.invalid/release".to_owned(),
        };
    });

    assert!(app.shows("update-available"));
}

#[gpui_kit::test]
fn the_color_under_the_loupe_is_copied_with_a_key(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.press("i");
    app.with(|window, cx| window.hover("bench-picture", cx));
    app.press("c");

    let copied = app.cx.read_from_clipboard().and_then(|item| item.text());

    assert_eq!(copied.as_deref(), Some("#808080"));
}

#[gpui_kit::test]
fn the_loupe_can_be_used_without_a_mouse(cx: &mut TestAppContext) {
    fn spoken(app: &mut TestApp) -> String {
        app.find("bench").label().unwrap_or_default().to_owned()
    }

    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.press("tab");
    let before = app.focused();

    // It opens in the middle of the picture, which has 640 by 400 pixels.
    app.press("i");
    assert!(app.is_focused("bench"));
    assert_eq!(spoken(&mut app), "320, 200, #808080");

    app.press("left");
    app.press("shift-down");
    assert_eq!(spoken(&mut app), "319, 210, #808080");

    app.press("c");
    assert_eq!(spoken(&mut app), "#808080 copied");

    // It stops at the edge of the picture.
    for _ in 0..40 {
        app.press("shift-right");
    }

    assert_eq!(spoken(&mut app), "639, 210, #808080");

    // The mouse leads again as soon as it points at something.
    app.with(|window, cx| window.hover("bench-picture", cx));
    assert_eq!(spoken(&mut app), "320, 200, #808080");

    app.press("escape");
    assert!(!spoken(&mut app).contains("#808080"));
    assert_eq!(app.focused(), before);
}

#[gpui_kit::test]
fn a_menu_tells_the_keys(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();
    app.click("result-menu");
    let painted = app.painted();

    let modifier = by_system("\u{2318}", "Ctrl+");

    for letter in ["C", "U", "O", "E"] {
        let key = format!("{modifier}{letter}");

        assert!(painted.contains(&key), "{key}");
    }
}

/// Nothing can be captured then, so the bench asks for no click and promises no place.
#[gpui_kit::test]
fn the_empty_bench_says_why_nothing_can_be_captured(cx: &mut TestAppContext) {
    const MISSING: &str = "Choose a host, or keep new captures here";

    let here = format!("Click here to start. Captures stay on this {COMPUTER}.");
    let mut app = TestApp::open(cx);

    assert!(app.says("Click here, or drop a file to upload it to img.fish"));
    assert!(!app.says(MISSING));

    let test = &app.test;

    app.cx.update(|cx| test.retire_host(UploaderKind::Uguu, cx));
    app.settle();
    assert!(app.says(MISSING));
    assert!(!app.says(&here));

    // Keeping them here is the other way out, and then a click starts one again.
    app.change(|desktop| desktop.upload_new_captures(false));
    assert!(app.says(&here));
}

/// No folder takes a new capture.
pub(super) fn refuse_capture(app: &mut TestApp) {
    app.change(|desktop| {
        desktop.handle(
            DesktopEvent::Job(JobResult::Error {
                failure: Failure::new(FailureStage::Save, "This drive is full"),
                payload: Some(Box::new(UploadPayload::from_bytes(
                    vec![0; 1024],
                    "capture.png".to_owned(),
                    "image/png".to_owned(),
                ))),
            }),
            Instant::now(),
        );
    });
}

#[gpui_kit::test]
fn captures_without_a_folder_are_counted(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for headline in [
        "The capture is not saved yet",
        "2 captures are not saved yet",
    ] {
        refuse_capture(&mut app);
        assert!(
            app.find("capture-not-saved")
                .label()
                .unwrap()
                .starts_with(headline)
        );
    }

    app.click("strip-dismiss");
    assert!(app.says("Discard these captures?"));
    assert!(app.says("2 captures"));
    app.click("confirmation-accept");
    assert!(!app.shows("capture-not-saved"));
}

#[gpui_kit::test]
fn a_capture_without_a_folder_can_be_saved_from_the_line_below_the_bench(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    refuse_capture(&mut app);
    assert!(app.shows("capture-not-saved"));
    assert!(
        app.find("ended-attempt")
            .label()
            .unwrap()
            .contains("This drive is full")
    );

    app.click("strip-dismiss");
    assert!(app.says("Discard this capture?"));
    app.click("confirmation-cancel");

    app.click("strip-action");
    assert!(matches!(
        app.test.jobs.try_recv().unwrap().source,
        JobSource::Prepared { .. }
    ));
    assert!(!app.shows("capture-not-saved"));
}

/// The host has it, but a link can end any day.
#[gpui_kit::test]
fn a_capture_with_a_link_can_still_be_saved_from_the_line_below_the_bench(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let result = ProcessedUpload {
        entry: HistoryEntry {
            id: 7,
            link: LINK.to_owned(),
            ..HistoryEntry::default()
        },
        was_unwanted: false,
        was_rescued: false,
        history_warning: None,
        clipboard_warning: None,
        copied: None,
        local_copy: None,
        capture_warnings: Vec::new(),
        refused_folder: Some(RefusedFolder {
            path: "/captures".to_owned(),
            reason: "this drive is full".to_owned(),
        }),
        upload_failure: None,
        undecided: None,
        unsaved: Some(Box::new(UploadPayload::from_bytes(
            vec![0; 1024],
            "capture.png".to_owned(),
            "image/png".to_owned(),
        ))),
        original: None,
        lost_copy: None,
    };

    app.change(|desktop| {
        let result = JobResult::Success(Box::new(result));

        desktop.handle(DesktopEvent::Job(result), Instant::now());
    });
    assert!(app.offers("copy-link"));
    assert!(app.shows("result-elsewhere"));
    assert!(app.shows("capture-not-saved"));

    app.click("strip-action");
    let job = app.test.jobs.try_recv().unwrap();

    assert_eq!(job.upload, None);
    assert!(matches!(job.source, JobSource::Prepared { .. }));
}
