//! The questions before something irreversible, and the offer of the encoder.

use std::{path::Path, time::Duration};

use gpui_kit::{
    Bounds, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Role,
    TestAppContext,
    base::Theme,
    point, px,
    test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _},
};
use sharer::{
    config::RecordingFormat,
    history::HistoryEntry,
    presentation::format_size,
    upload::{UploadPayload, UploaderKind},
};

use super::harness::{TestApp, words};
use crate::{
    app::{
        capture::upload_options,
        desktop::Desktop,
        history::HistoryRow,
        job::{FailureStage, JobSource},
        picture_file::Picture,
        state::{
            Confirmation, ConfirmedAction, EncoderPhase, EncoderSetup, HistorySelection,
            WizardStep, Work,
        },
    },
    ui::{Legibility, voice},
};

/// Longer than news wait for the focus.
const A_MOMENT: Duration = Duration::from_millis(250);
const SECRET: &str = "https://files.example/delete/secret";

/// A question about the file at this path, or with this name.
fn question(target: &str) -> Confirmation {
    let name = Path::new(target).file_name().unwrap().to_string_lossy();
    let entry = HistoryEntry {
        id: 7,
        filename: name.into_owned(),
        local_path: target.to_owned(),
        size_bytes: 300_000,
        delete_url: SECRET.to_owned(),
        ..HistoryEntry::default()
    };
    let row = HistoryRow {
        // Another program has made it smaller.
        size_bytes: 248_000,
        delete_link: SECRET.to_owned(),
        ..HistoryRow::default()
    };

    Confirmation {
        title: "Delete **this** file?",
        description: "It is gone <b>afterwards</b>.".into(),
        target: target.to_owned(),
        action_label: "Delete [it](now)",
        action: ConfirmedAction::DeleteLocalFile(Box::new(HistorySelection { row, entry })),
    }
}

fn quit_question() -> Confirmation {
    Confirmation {
        action: ConfirmedAction::DiscardDraftAndQuit,
        ..question("Unsaved settings")
    }
}

/// A window whose own words have been said already.
fn listening(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = TestApp::open(cx);

    app.wait(Duration::from_secs(1));
    app
}

fn ask(app: &mut TestApp<'_>, confirmation: Confirmation) {
    app.change(|desktop| desktop.state.confirmation = Some(confirmation));
}

fn is_open(app: &mut TestApp<'_>) -> bool {
    app.state(|state| state.confirmation.is_some())
}

fn dialog(app: &mut TestApp<'_>) -> ElementSnapshot {
    app.with(|window, _| {
        window
            .elements()
            .into_iter()
            .find(|element| element.role() == Some(Role::AlertDialog))
            .expect("a dialog must be open")
    })
}

fn setup(phase: EncoderPhase, download_available: bool) -> EncoderSetup {
    EncoderSetup {
        message: "MP4 recording needs FFmpeg.".to_owned(),
        phase,
        download_available,
    }
}

fn show_encoder(app: &mut TestApp<'_>, phase: EncoderPhase) {
    app.change(|desktop| desktop.state.encoder = Some(setup(phase, true)));
}

#[gpui_kit::test]
fn a_question_is_read_out_and_painted_as_it_was_asked(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    ask(&mut app, question("/tmp/captures/*region*.png"));

    let dialog = dialog(&mut app);
    let facts = format!("/tmp/captures, {}", format_size(248_000));

    assert_eq!(dialog.label(), Some("Delete **this** file?"));
    assert_eq!(dialog.description(), Some("It is gone <b>afterwards</b>."));

    // Some screen readers never say the description of a dialog, but all of its texts.
    for (id, words) in [
        ("confirmation-explanation", "It is gone <b>afterwards</b>."),
        ("*region*.png", "*region*.png"),
        ("confirmation-facts", &facts),
    ] {
        assert_eq!(app.find(id).value(), Some(words));
    }

    assert_eq!(
        app.find("confirmation-target").label(),
        Some("/tmp/captures/*region*.png")
    );
    assert_eq!(
        app.find("confirmation-accept").label(),
        Some("Delete [it](now)")
    );
    // They read these texts when it opens, and would say them twice.
    app.wait(A_MOMENT);
    assert_eq!(app.with(|_, cx| voice::last(cx)), None);
}

/// A screen reader leaves out a text that is called like the group around it.
#[gpui_kit::test]
fn a_file_without_a_folder_is_named_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    ask(&mut app, question("region.png"));

    assert_eq!(app.find("region.png").value(), Some("region.png"));
    assert_eq!(app.find("confirmation-target").label(), None);
}

/// Nobody hears the rows of a list when the dialog opens.
#[gpui_kit::test]
fn unsaved_settings_are_told_after_their_question(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.behavior.completion_sound = true);
    });
    ask(&mut app, quit_question());
    app.wait(A_MOMENT);

    let words = "Play a sound when an upload finishes: Off to On";

    assert_eq!(
        app.with(|_, cx| voice::last(cx)),
        Some((words.into(), false))
    );
}

#[gpui_kit::test]
fn a_deletion_link_is_never_part_of_the_question(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    ask(&mut app, question("region.png"));

    let words = app.with(|window, _| words(window));

    assert!(words.iter().any(|text| text.contains("region.png")));
    assert!(!words.iter().any(|text| text.contains("secret")));
}

#[gpui_kit::test]
fn only_the_button_means_yes(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for key in ["enter", "space", "escape"] {
        ask(&mut app, quit_question());
        assert!(app.is_focused("confirmation-cancel"));

        app.press(key);
        assert!(!is_open(&mut app), "{key}");
        assert!(!app.shows("confirmation-cancel"), "{key}");
        assert_eq!(app.effects(), [""; 0], "{key}");
    }

    ask(&mut app, quit_question());
    app.press("tab");
    app.press("enter");
    assert_eq!(app.effects(), ["Quit"]);
}

#[gpui_kit::test]
fn unsaved_settings_are_named_and_can_be_saved(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop.edit_settings(|draft| {
            draft.behavior.completion_sound = true;
            draft.privacy.require_tor = true;
            draft.uploader_credentials.sul = "a-secret-key".to_owned();
        });
    });
    ask(&mut app, quit_question());

    let said = app.with(|window, _| words(window));

    for change in [
        "Only upload through a local proxy: Off to On",
        "s-ul account key: changed",
        "Play a sound when an upload finishes: Off to On",
    ] {
        assert!(said.iter().any(|text| text == change), "{change}");
    }

    assert!(!said.iter().any(|text| text.contains("a-secret")));

    app.click("confirmation-save");
    assert_eq!(app.effects(), ["Quit"]);

    let desktop = app.test.entity.clone();
    let (sound, dirty) = app.cx.update(|cx| {
        let desktop = desktop.read(cx);

        (
            desktop.config().behavior.completion_sound,
            desktop.state.settings.dirty,
        )
    });

    assert!(sound);
    assert!(!dirty);
}

#[gpui_kit::test]
fn quitting_during_an_upload_offers_to_wait_for_the_link(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.upload_clipboard();
    app.change(Desktop::quit_requested);
    assert!(app.is_focused("confirmation-cancel"));
    app.click("confirmation-wait");
    assert!(!is_open(&mut app));
    assert_eq!(app.effects(), ["ShowWindow"]);

    // The bench says what is going to happen, and how to prevent it.
    assert_eq!(
        app.find("quits-when-done").label(),
        Some("ShareR quits when this is finished")
    );
    app.click("strip-action");
    assert!(!app.shows("quits-when-done"));

    app.change(Desktop::quit_requested);
    app.click("confirmation-accept");
    assert!(
        app.state(|state| { matches!(state.work, Work::Uploading(upload) if upload.abandoned) })
    );
    assert!(!app.offers("cancel-upload"));
}

#[gpui_kit::test]
fn a_double_click_answers_once(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for button in ["confirmation-accept", "confirmation-save"] {
        ask(&mut app, quit_question());
        app.with(|window, cx| window.double_click(button, cx));
        app.settle();

        assert_eq!(app.effects(), ["Quit"], "{button}");
        assert!(!is_open(&mut app));
    }
}

#[gpui_kit::test]
fn the_focus_stays_between_the_two_answers(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    ask(&mut app, question("region.png"));

    for key in ["tab", "shift-tab"] {
        for expected in [
            "confirmation-accept",
            "confirmation-cancel",
            "confirmation-accept",
            "confirmation-cancel",
        ] {
            app.press(key);
            assert!(app.is_focused(expected), "{key} to {expected}");
        }
    }
}

#[gpui_kit::test]
fn nothing_beside_the_question_can_be_pressed(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let below = app.find("capture-region").bounds().center();

    ask(&mut app, question("region.png"));
    app.with(|window, cx| {
        for place in [below, point(px(12.), px(400.))] {
            window.pointer_down(place, MouseButton::Left, cx);
            window.pointer_up(place, MouseButton::Left, cx);
        }
    });
    app.settle();

    assert!(is_open(&mut app));
    assert_eq!(app.effects(), [""; 0]);
}

#[gpui_kit::test]
fn a_long_target_scrolls_while_the_answers_stay(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    // One letter less than what the core shows of a name.
    let name = "very-long-name ".repeat(273).trim_end().to_owned();

    for (width, height) in [(1000., 680.), (640., 460.)] {
        app.resize((width, height));
        ask(&mut app, question(&name));

        let target = app.find("confirmation-target").bounds();
        let surface = app.find("surface").bounds();

        assert_eq!(app.find(name.clone()).value(), Some(&*name));
        assert!(target.size.height > px(100.), "{target:?}");
        assert!(surface.bottom() <= px(height), "{surface:?}");

        for button in ["confirmation-cancel", "confirmation-accept"] {
            let button = app.find(button);

            assert!(button.visible());
            assert!(button.bounds().top() >= target.bottom());
            assert!(button.bounds().bottom() <= surface.bottom());
        }

        let top = |app: &mut TestApp<'_>| app.find("confirmation-names").bounds().top();
        let start = top(&mut app);

        app.press("down");
        let line = top(&mut app);

        assert!(line < start);
        app.press("pagedown");
        assert!(top(&mut app) < line - px(50.));
        app.press("pageup");
        app.press("up");
        assert_eq!(top(&mut app), start);
        assert!(app.is_focused("confirmation-cancel"));

        app.press("escape");
    }
}

#[gpui_kit::test]
fn a_question_shows_the_picture_of_its_file(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| {
        desktop
            .state
            .history
            .thumbnails
            .insert(7, Picture::sample(64, 40));
    });
    ask(&mut app, question("region.png"));
    assert_eq!(
        app.find("confirmation-picture").label(),
        Some("File preview")
    );

    // The decision is still visible for a moment after the file is gone.
    app.change(|desktop| desktop.state.history.thumbnails.clear());
    assert_eq!(
        app.find("confirmation-picture").label(),
        Some("File preview")
    );

    app.press("escape");
    ask(&mut app, quit_question());
    assert!(!app.shows("confirmation-picture"));
}

/// The history could not keep the latest result, so its number says nothing.
#[gpui_kit::test]
fn a_question_about_a_file_without_a_record_never_shows_another_one(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_saved_capture();

    for (entry_id, action, picture) in [
        (0, ConfirmedAction::DiscardCapture, None),
        (7, question("region.png").action, Some("File preview")),
    ] {
        app.change(|desktop| {
            let receipt = &mut desktop.state.latest.receipt;

            receipt.entry_id = entry_id;
            receipt.history_saved = entry_id != 0;
        });
        ask(
            &mut app,
            Confirmation {
                action,
                ..question("region.png")
            },
        );
        assert_eq!(app.find("confirmation-picture").label(), picture);
        app.press("escape");
    }
}

#[gpui_kit::test]
fn a_second_question_replaces_the_words_of_the_first(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    ask(&mut app, question("first.png"));
    ask(&mut app, question("second.png"));
    assert!(app.shows("second.png"));
    assert!(!app.shows("first.png"));
    assert!(app.is_focused("confirmation-cancel"));

    app.press("escape");
    assert!(!app.shows("confirmation-target"));
}

#[gpui_kit::test]
fn the_setup_waits_behind_a_question(cx: &mut TestAppContext) {
    let mut app = TestApp::open_with(cx, |config| config.behavior.onboarding_complete = false);

    app.change(Desktop::continue_setup);
    assert!(app.shows("setup-finish"));

    ask(&mut app, question("region.png"));
    app.press("tab");
    app.press("tab");
    assert!(app.is_focused("confirmation-cancel"));

    app.press("enter");
    assert!(app.shows("setup-finish"));
    assert_eq!(
        app.state(|state| state.wizard.step),
        WizardStep::Review,
        "the step stays"
    );
}

#[gpui_kit::test]
fn the_focus_returns_to_the_control_that_asked(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    app.change(|desktop| SECRET.clone_into(&mut desktop.state.latest.receipt.delete_url));

    for _ in 0..30 {
        if app.is_focused("open-deletion-page") {
            break;
        }

        app.press("tab");
    }

    app.press("enter");
    assert!(app.is_focused("confirmation-cancel"));
    app.press("escape");
    assert!(app.is_focused("open-deletion-page"));
}

#[gpui_kit::test]
fn the_focus_does_not_get_lost_with_the_menu_that_asked(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.show_uploaded_capture();
    app.change(|desktop| SECRET.clone_into(&mut desktop.state.latest.receipt.delete_url));

    for _ in 0..30 {
        if app.is_focused("result-menu") {
            break;
        }

        app.press("tab");
    }

    app.press("enter");
    // The last command of the menu is the one that asks.
    app.press("up");
    app.press("enter");
    assert!(app.is_focused("confirmation-cancel"));

    app.press("escape");

    assert!(app.is_focused("result-menu"));
}

#[gpui_kit::test]
fn the_download_starts_with_enter_and_ends_with_escape(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    show_encoder(&mut app, EncoderPhase::Offered);
    assert!(app.is_focused("encoder-download"));
    assert_eq!(dialog(&mut app).label(), Some("MP4 recordings need FFmpeg"));

    show_encoder(&mut app, EncoderPhase::Downloading { progress: None });
    assert!(app.is_focused("encoder-cancel"));

    for key in ["tab", "tab", "shift-tab", "shift-tab"] {
        app.press(key);
        assert!(app.is_focused("encoder-cancel"), "{key}");
    }

    show_encoder(
        &mut app,
        EncoderPhase::Downloading {
            progress: Some(0.42),
        },
    );
    assert_eq!(app.find("encoder-progress").numeric_value(), Some(42.));

    app.press("escape");
    assert_eq!(
        app.state(|state| state.encoder.as_ref().map(|setup| setup.phase)),
        Some(EncoderPhase::Cancelling {
            progress: Some(0.42)
        })
    );
    assert_eq!(
        app.find("encoder-progress").numeric_value(),
        Some(42.),
        "the dialog stays until the download has stopped"
    );
    assert!(app.is_focused("encoder-cancel"));

    app.press("escape");
    app.press("enter");
    assert!(app.shows("encoder-progress"));

    app.change(|desktop| desktop.state.encoder = None);
    assert!(!app.shows("encoder-cancel"));
}

#[gpui_kit::test]
fn escape_declines_the_download(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    for phase in [EncoderPhase::Offered, EncoderPhase::Failed] {
        show_encoder(&mut app, phase);
        app.press("escape");
        assert!(app.state(|state| state.encoder.is_none()));
        assert!(!app.shows("encoder-cancel"));
    }
}

#[gpui_kit::test]
fn without_a_download_the_other_format_is_the_way_out(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.change(|desktop| desktop.state.encoder = Some(setup(EncoderPhase::Offered, false)));
    assert!(!app.shows("encoder-download"));
    assert!(app.is_focused("encoder-webp"));

    let format = |app: &mut TestApp<'_>| {
        let desktop = app.test.entity.clone();

        app.cx
            .update(|cx| desktop.read(cx).config().recording_format)
    };

    app.press("enter");
    assert!(app.state(|state| state.encoder.is_none()));
    assert_eq!(format(&mut app), RecordingFormat::Webp);
    assert!(
        app.state(|state| matches!(state.work, Work::Selecting(_))),
        "the recording that asked goes on"
    );
}

#[gpui_kit::test]
fn the_buttons_share_the_width_evenly(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let widths = |app: &mut TestApp<'_>, ids: &[&'static str]| {
        let widths = ids
            .iter()
            .map(|id| app.find(*id).bounds().size.width)
            .collect::<Vec<_>>();

        assert!(
            widths
                .iter()
                .all(|width| (*width - widths[0]).abs() < px(0.6)),
            "{ids:?}: {widths:?}"
        );
        widths[0]
    };
    let offered = ["encoder-cancel", "encoder-webp", "encoder-download"];

    show_encoder(&mut app, EncoderPhase::Offered);
    let third = widths(&mut app, &offered);

    show_encoder(&mut app, EncoderPhase::Failed);
    assert_eq!(widths(&mut app, &offered), third);

    show_encoder(&mut app, EncoderPhase::Downloading { progress: None });
    let whole = widths(&mut app, &["encoder-cancel"]);

    show_encoder(&mut app, EncoderPhase::Ready);
    let half = widths(&mut app, &["encoder-cancel", "encoder-record"]);

    // The gaps are the same between two and between three.
    assert!((whole - half * 2. - px(8.)).abs() < px(1.), "{whole:?}");
    assert!((whole - third * 3. - px(16.)).abs() < px(1.), "{whole:?}");

    app.press("escape");
    ask(&mut app, quit_question());
    widths(
        &mut app,
        &[
            "confirmation-cancel",
            "confirmation-accept",
            "confirmation-save",
        ],
    );
}

#[gpui_kit::test]
fn an_installed_encoder_offers_the_recording(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    show_encoder(&mut app, EncoderPhase::Ready);
    assert_eq!(dialog(&mut app).label(), Some("FFmpeg is ready"));
    assert!(app.is_focused("encoder-record"));

    app.press("enter");
    assert!(app.state(|state| state.encoder.is_none()));
    assert!(app.state(|state| matches!(state.work, Work::Selecting(_))));
}

#[gpui_kit::test]
fn a_failure_is_the_title_and_its_reason_the_message(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    app.simulate_screen_reader();

    app.change(|desktop| {
        desktop.state.encoder = Some(EncoderSetup {
            message: "FFmpeg could not be downloaded. Check your internet connection.".to_owned(),
            ..setup(EncoderPhase::Failed, true)
        });
    });
    assert_eq!(
        dialog(&mut app).label(),
        Some("FFmpeg could not be downloaded")
    );
    assert!(app.tells_screen_reader("Check your internet connection."));
}

/// Title and message change while nobody can read them, and the dialog keeps its height.
#[gpui_kit::test]
fn the_words_change_while_they_are_invisible(cx: &mut TestAppContext) {
    let mut app = listening(cx);

    app.simulate_screen_reader();
    show_encoder(&mut app, EncoderPhase::Offered);
    assert!(app.tells_screen_reader("MP4 recording needs FFmpeg."));
    // A screen reader reads the offer together with its dialog, but not what follows it.
    app.wait(A_MOMENT);
    assert_eq!(app.with(|_, cx| voice::last(cx)), None);

    let height = app.find("surface").bounds().size.height;

    app.cx.update(|cx| cx.set_reduce_motion(false));
    show_encoder(&mut app, EncoderPhase::Downloading { progress: None });
    assert_eq!(
        dialog(&mut app).label(),
        Some("MP4 recordings need FFmpeg"),
        "it is still fading"
    );

    for _ in 0..30 {
        app.frame();
        assert_eq!(app.find("surface").bounds().size.height, height);
    }

    assert_eq!(dialog(&mut app).label(), Some("Downloading FFmpeg"));
    assert!(!app.shows("encoder-download"));
    app.wait(A_MOMENT);
    assert_eq!(
        app.with(|_, cx| voice::last(cx)),
        Some(("Downloading FFmpeg".into(), false))
    );
}

#[gpui_kit::test]
fn a_second_click_does_not_stop_the_download_it_started(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);

    show_encoder(&mut app, EncoderPhase::Downloading { progress: None });
    app.with(|window, cx| {
        let position = window.find("encoder-cancel").bounds().center();
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());

        window.dispatch_event(
            MouseDownEvent {
                button,
                position,
                modifiers,
                click_count: 2,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.dispatch_event(
            MouseUpEvent {
                button,
                position,
                modifiers,
                click_count: 2,
            }
            .to_platform_input(),
            cx,
        );
    });
    app.settle();

    assert!(matches!(
        app.state(|state| state.encoder.as_ref().unwrap().phase),
        EncoderPhase::Downloading { .. }
    ));
}

/// The app with a host that takes texts.
fn open_for_text(cx: &mut TestAppContext) -> TestApp<'_> {
    TestApp::open_with(cx, |config| config.uploader_kind = UploaderKind::Litterbox)
}

/// The question before a text from the clipboard goes to a host.
fn ask_about_text(app: &mut TestApp<'_>, text: &str) {
    let text = UploadPayload::from_bytes(
        text.as_bytes().to_vec(),
        "clipboard.txt".to_owned(),
        "text/plain; charset=utf-8".to_owned(),
    );
    let options = app.config(upload_options).unwrap();

    ask(
        app,
        Confirmation {
            title: "Upload this text?",
            description: "Anyone with the link can read it.".into(),
            target: text.filename.clone(),
            action_label: "Upload",
            action: ConfirmedAction::UploadText {
                text: Box::new(text),
                options: Box::new(options),
            },
        },
    );
}

/// The text that goes to the host. The question is answered with yes for it.
fn agreed_text(app: &mut TestApp<'_>) -> String {
    app.click("confirmation-accept");
    assert!(!is_open(app));

    match app.test.jobs.try_recv().unwrap().source {
        JobSource::AsItIs { payload, .. } => payload.text().unwrap().to_owned(),
        _ => panic!("a text goes out as it is"),
    }
}

#[gpui_kit::test]
fn a_copied_text_can_be_read_before_it_goes_out(cx: &mut TestAppContext) {
    const TEXT: &str = "Meeting notes\n1. Costs";

    let mut app = open_for_text(cx);

    ask_about_text(&mut app, TEXT);
    assert!(app.says(TEXT));
    assert!(app.says("To Litterbox, 22 B, 2 lines"));
    assert!(app.is_focused("confirmation-cancel"));
    assert_eq!(agreed_text(&mut app), TEXT);
    // It stays in sight while it travels.
    assert!(app.state(|state| state.job_file.as_ref().unwrap().excerpt.is_some()));
}

/// Whoever sees the beginning has to know that more than this goes out.
#[gpui_kit::test]
fn a_text_that_is_shown_in_part_goes_out_as_a_whole(cx: &mut TestAppContext) {
    let text = "\u{4f60}\u{597d}\u{202e}\t\r\n".repeat(5_000);
    let facts = format!(
        "To Litterbox, {}, 5000 lines. Only part of the text is shown here, but all of it is \
         uploaded.",
        format_size(text.len() as u64)
    );
    let mut app = open_for_text(cx);

    ask_about_text(&mut app, &text);
    assert_eq!(app.value("confirmation-facts"), facts);
    assert!(app.find("confirmation-facts").visible());
    assert!(app.value("confirmation-text").chars().count() < 2_100);
    assert!(app.is_focused("confirmation-cancel"));
    app.press("enter");
    assert!(!is_open(&mut app));
    assert!(app.test.jobs.try_recv().is_err(), "nobody has agreed");

    ask_about_text(&mut app, &text);
    assert_eq!(agreed_text(&mut app), text);
}

const ARABIC: &str = "\u{0627}\u{062c}\u{062a}\u{0645}\u{0627}\u{0639} ";
const HEBREW: &str = "\u{05e4}\u{05d2}\u{05d9}\u{05e9}\u{05d4} ";
const LATIN: &str = "Meeting ";

/// A line that is longer than the view of the question.
fn long_line(words: [&str; 3]) -> String {
    words.concat().repeat(6).trim_end().to_owned()
}

/// Where such a paragraph would be broken, most of it would not be painted.
#[gpui_kit::test]
fn a_text_from_right_to_left_can_be_read_from_end_to_end(cx: &mut TestAppContext) {
    let latin = (long_line([LATIN; 3]), false);
    let arabic = (long_line([ARABIC; 3]), true);
    let hebrew = (long_line([HEBREW; 3]), true);
    let from_right = (long_line([HEBREW, LATIN, "12 "]), true);
    let mut app = open_for_text(cx);

    for lines in [
        vec![arabic, (String::new(), false), latin.clone()],
        vec![hebrew],
        vec![from_right.clone()],
        vec![latin, from_right, ("x".to_owned(), false)],
    ] {
        let text = lines.iter().map(|(line, _)| line.as_str());
        let text = text.collect::<Vec<_>>().join("\n");

        for (size, scale) in [
            ((640., 460.), 1.),
            ((800., 575.), 1.25),
            ((960., 690.), 1.5),
        ] {
            app.prefer(Legibility {
                text: scale,
                ..Legibility::default()
            });
            app.resize(size);
            ask_about_text(&mut app, &text);
            app.settle();
            assert_eq!(app.value("confirmation-text"), text);

            let window = app.find("confirmation-text").bounds();
            let is_at = |line: Bounds<Pixels>, at_the_right| {
                let gap = if at_the_right {
                    line.right() - window.right()
                } else {
                    line.left() - window.left()
                };

                gap.abs() < px(1.)
            };

            // Every line is in view where it is read first, and all others as a whole.
            for (place, (line, is_from_right)) in lines.iter().enumerate() {
                let area = app.find(("confirmation-line", place)).bounds();
                let is_broken = area.size.height > px(30. * scale);

                assert!(is_at(area, true), "{area:?} in {window:?}");
                assert_eq!(is_broken, line.len() > 1 && !is_from_right, "{area:?}");
                assert_eq!(is_at(area, false), !is_from_right, "{area:?}");
                assert_eq!(area.size.width > window.size.width, *is_from_right);
            }

            // The keys lead from one end to the other.
            let long = lines.iter().position(|(_, is_from_right)| *is_from_right);
            let long = ("confirmation-line", long.unwrap());

            for (key, at_the_right) in [("left", false), ("right", true)] {
                for _ in 0..40 {
                    app.with(|window, cx| window.press(key, cx));
                }

                app.settle();
                assert!(is_at(app.find(long).bounds(), at_the_right), "{key}");
            }

            assert!(app.is_focused("confirmation-cancel"));
            app.press("escape");
            assert!(app.test.jobs.try_recv().is_err());
        }

        ask_about_text(&mut app, &text);
        assert_eq!(agreed_text(&mut app), text);
        app.fail(FailureStage::Upload, "nothing is sent");
    }
}

/// The bar that moves a text sideways, if one is painted.
fn bar_of_the_text(app: &mut TestApp<'_>) -> Option<Bounds<Pixels>> {
    let target = app.find("confirmation-target").bounds();

    app.with(|window, _| {
        let scale = window.scale_factor();

        window
            .painted_quads()
            .iter()
            .map(|quad| quad.bounds.map(|length| px(length.as_f32() / scale)))
            .find(|quad| target.contains(&quad.center()) && quad.size.height < px(10.))
    })
}

/// Without a bar nobody would know that there is more of the text than what is in view.
#[gpui_kit::test]
fn a_text_that_goes_on_out_of_view_always_says_so(cx: &mut TestAppContext) {
    let mut app = open_for_text(cx);

    // Every other bar is gone at once, and not only after a moment.
    app.cx.update(|cx| {
        let bars = &mut Theme::global_mut(cx).scrollbar;
        let motion = bars.motion().with_idle(Duration::ZERO);

        *bars = bars.clone().with_motion(motion);
    });

    for text in [ARABIC.to_owned(), long_line([LATIN; 3])] {
        ask_about_text(&mut app, &text);
        assert_eq!(bar_of_the_text(&mut app), None, "{text}");
        app.press("escape");
    }

    ask_about_text(&mut app, &long_line([ARABIC; 3]));
    app.settle();
    let window = app.find("confirmation-text").bounds();
    let line = ("confirmation-line", 0_usize);
    let start = app.find(line).bounds();

    // It leads to both ends.
    for way in [-1., 1.] {
        let from = bar_of_the_text(&mut app).unwrap().center();
        let to = from + point(window.size.width * way, px(0.));

        app.with(|window, cx| window.pointer_move(from, None, cx));
        app.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
        app.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
        app.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
        app.settle();

        if way < 0. {
            let line = app.find(line).bounds();

            assert!((line.left() - window.left()).abs() < px(1.), "{line:?}");
        }
    }

    assert_eq!(app.find(line).bounds(), start);
}

/// Everybody else reads long lines without moving anything.
#[gpui_kit::test]
fn a_text_from_left_to_right_is_broken_into_lines(cx: &mut TestAppContext) {
    let mut app = open_for_text(cx);

    for text in [
        "Meeting notes ".repeat(40),
        "Meeting \u{05e4}\u{05d2}\u{05d9}\u{05e9}\u{05d4} ".repeat(20),
    ] {
        ask_about_text(&mut app, &text);
        assert!(!app.shows(("confirmation-line", 0_usize)));

        let area = app.find("confirmation-text").bounds();

        assert!(area.size.height > px(60.), "{area:?}");
        app.press("right");
        assert_eq!(app.find("confirmation-text").bounds(), area);
        app.press("escape");
    }
}

/// Their labels are the choice between losing and keeping something.
#[gpui_kit::test]
fn the_buttons_of_a_question_grow_with_their_words(cx: &mut TestAppContext) {
    const QUIT: [&str; 3] = [
        "confirmation-cancel",
        "confirmation-accept",
        "confirmation-save",
    ];
    const UPLOAD: [&str; 3] = [
        "confirmation-cancel",
        "confirmation-accept",
        "confirmation-wait",
    ];
    const FFMPEG: [&str; 3] = ["encoder-cancel", "encoder-webp", "encoder-download"];

    let mut app = TestApp::open(cx);
    let asks: [(fn(&mut TestApp<'_>), _); 3] = [
        (|app| ask(app, quit_question()), QUIT),
        (
            |app| {
                app.upload_clipboard();
                app.change(Desktop::quit_requested);
            },
            UPLOAD,
        ),
        (|app| show_encoder(app, EncoderPhase::Offered), FFMPEG),
    ];

    // This is the smallest window with such a text.
    app.resize((960., 690.));

    for (ask, buttons) in asks {
        ask(&mut app);

        let widths = [1., 1.5].map(|text| {
            app.prefer(Legibility {
                text,
                ..Legibility::default()
            });

            buttons.map(|button| app.find(button).bounds().size.width)
        });

        for (button, (usual, large)) in buttons.iter().zip(widths[0].iter().zip(widths[1])) {
            assert!(large >= *usual * 1.45, "{button}: {usual:?}, {large:?}");
        }

        app.press("escape");
    }
}
