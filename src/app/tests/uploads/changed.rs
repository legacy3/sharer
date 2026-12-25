//! Files that another program changes between the look at a picture and its upload.

use super::*;
use crate::app::{quitting::Quitting, tests::support::png};

const LINK: &str = r#"{"data":{"originalName":"capture.png","size":3,"link":"https://public.example/new","deleteLink":"","expiresAt":""}}"#;
const CHANGED: &str = "The file has changed since it was shown. Upload sends it as it is now.";

/// What the user has seen, and what another program makes of it.
const SEEN: [u8; 4] = [20, 120, 40, 255];
const OTHER: [u8; 4] = [180, 20, 20, 255];

/// A capture whose picture is on the Capture page.
fn visible_capture(endpoint: String) -> (Fixture, HistoryEntry) {
    let mut fixture = Fixture::with_config(|config| use_custom_uploader(config, endpoint));
    let entry = local_history_file(
        fixture.directory.path(),
        &fixture.open_storage(),
        "capture.png",
        &png(4, 3, SEEN),
    );

    fixture.finish_job(processed(entry.clone()));
    fixture.desktop.window_shown();
    fixture.wait_for_preview();

    (fixture, entry)
}

/// Another program saves another picture under the same name.
fn change(entry: &HistoryEntry) {
    change_to(entry, (40, 30));
}

fn change_to(entry: &HistoryEntry, (width, height): (u32, u32)) {
    std::fs::write(&entry.local_path, png(width, height, OTHER)).unwrap();
}

fn told(desktop: &Desktop) -> Option<&str> {
    Some(desktop.state.notice.as_ref()?.text.as_str())
}

/// The size of the picture on the Capture page.
fn shown(fixture: &mut Fixture) -> (u32, u32) {
    fixture.wait_for_preview();

    fixture
        .desktop
        .state
        .latest
        .preview
        .picture()
        .unwrap()
        .natural
}

#[test]
fn a_changed_file_is_shown_before_it_is_uploaded() {
    for is_listed in [false, true] {
        let (endpoint, server) = fake_upload_server("200 OK", LINK);
        let (mut fixture, entry) = visible_capture(endpoint);
        let mut target = CaptureTarget::Latest;

        if is_listed {
            show_history(&mut fixture.desktop);
            target = CaptureTarget::Row(row(&fixture.desktop, &entry).token);
        }

        change(&entry);
        fixture.desktop.upload(target);
        assert!(fixture.desktop.state.work.is_uploading());
        work_off(&mut fixture);

        // Nothing went out, and nobody has to put anything right.
        let state = &fixture.desktop.state;

        assert_eq!(told(&fixture.desktop), Some(CHANGED));
        assert_eq!(state.work, Work::Idle);
        assert_eq!(state.page, Page::Capture);
        assert!(!state.status.tone.needs_attention());
        assert_eq!(state.latest.receipt.upload_failure, None);
        assert_eq!(state.latest.ended, None);
        assert!(state.failed_uploads.is_empty());
        assert_eq!(
            fixture.open_storage().history_page(0, 25).unwrap(),
            std::slice::from_ref(&entry)
        );
        assert_eq!(shown(&mut fixture), (40, 30));

        fixture.desktop.upload(CaptureTarget::Latest);
        work_off(&mut fixture);
        assert_eq!(
            fixture.desktop.state.latest.receipt.link,
            "https://public.example/new"
        );
        assert_eq!(told(&fixture.desktop), None);
        let sent = server.join().unwrap();
        let picture = png(40, 30, OTHER);

        assert!(sent.windows(picture.len()).any(|part| part == picture));
    }
}

/// The message about the first change stays on the page, but is no leave for the next one.
#[test]
fn a_file_that_changes_again_is_shown_again() {
    let (mut fixture, entry) = visible_capture("https://upload.example/never".to_owned());

    for size in [(40, 30), (77, 55)] {
        change_to(&entry, size);
        fixture.desktop.upload(CaptureTarget::Latest);
        work_off(&mut fixture);
        assert_eq!(told(&fixture.desktop), Some(CHANGED), "{size:?}");
        assert_eq!(shown(&mut fixture), size);
    }
}

#[test]
fn a_second_click_does_not_overtake_the_new_picture() {
    let (mut fixture, entry) = visible_capture("https://upload.example/never".to_owned());

    change(&entry);

    for _ in 0..2 {
        fixture.desktop.upload(CaptureTarget::Latest);
        work_off(&mut fixture);
        assert_eq!(told(&fixture.desktop), Some(CHANGED));
        assert!(fixture.desktop.state.latest.preview.is_loading());
    }
}

#[test]
fn a_new_picture_that_is_still_awaited_was_not_seen() {
    for is_listed in [false, true] {
        let (mut fixture, entry) = visible_capture("https://upload.example/never".to_owned());
        let desktop = &mut fixture.desktop;
        let mut target = CaptureTarget::Latest;

        // The window comes back, and the click that does it goes to the button at once.
        if is_listed {
            show_history(desktop);
            finish_pictures(desktop);
            change(&entry);
            reload_history(desktop);
            assert!(desktop.thumbnails_are_pending());
            target = CaptureTarget::Row(row(desktop, &entry).token);
        } else {
            change(&entry);
            desktop.previewer.forget_source();
            desktop.refresh_preview();
            assert!(desktop.state.latest.preview.is_loading());
        }

        desktop.upload(target);
        work_off(&mut fixture);
        assert_eq!(told(&fixture.desktop), Some(CHANGED), "listed: {is_listed}");
    }
}

/// Tick until every picture of the history is there.
fn finish_pictures(desktop: &mut Desktop) {
    let deadline = Instant::now() + Duration::from_secs(10);

    while desktop.thumbnails_are_pending() {
        assert!(Instant::now() < deadline, "a picture was never finished");
        desktop.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_file_that_nobody_has_seen_is_sent_by_its_name() {
    let (endpoint, server) = fake_upload_server("200 OK", LINK);
    let mut fixture = Fixture::with_config(|config| use_custom_uploader(config, endpoint));
    let entry = local_history_capture(fixture.directory.path(), &fixture.open_storage());

    // Its window is closed, so no picture was read.
    fixture.finish_job(processed(entry.clone()));
    change(&entry);
    fixture.desktop.upload(CaptureTarget::Latest);
    work_off(&mut fixture);
    server.join().unwrap();
    assert_eq!(
        fixture.desktop.state.latest.receipt.link,
        "https://public.example/new"
    );
}

#[test]
fn a_changed_file_brings_up_the_window_unless_the_user_quits_anyway() {
    for quitting in [None, Some(Quitting::WhenDone), Some(Quitting::Anyway)] {
        let (mut fixture, entry) = visible_capture("https://upload.example/never".to_owned());

        change(&entry);
        fixture.desktop.upload(CaptureTarget::Latest);
        fixture.desktop.show_page(Page::Settings);
        fixture.desktop.window_minimized(true);

        if quitting.is_some() {
            fixture.desktop.quit_requested();
        }

        match quitting {
            Some(Quitting::WhenDone) => fixture.desktop.quit_when_done(),
            Some(Quitting::Anyway) => fixture.desktop.answer_confirmation(true),
            None => {}
        }

        fixture.effects();
        work_off(&mut fixture);
        let effects = fixture.effects();
        let has = |wanted: fn(&Effect) -> bool| effects.iter().any(wanted);
        let quits = has(|effect| matches!(effect, Effect::Quit));
        let brings_window = has(|effect| matches!(effect, Effect::ShowWindow));
        let gives_up = quitting == Some(Quitting::Anyway);

        assert_eq!(quits, gives_up, "{quitting:?}: {effects:?}");
        assert_eq!(brings_window, !gives_up, "{quitting:?}: {effects:?}");

        if !gives_up {
            assert_eq!(fixture.desktop.state.page, Page::Capture);
            assert_eq!(told(&fixture.desktop), Some(CHANGED));
            assert!(!fixture.desktop.quits_when_done());
        }
    }
}
