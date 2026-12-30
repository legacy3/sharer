use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use image::{Rgba, RgbaImage};
use sharer::{history::HistoryEntry, presentation::format_size, upload::UploaderKind};

use super::{Reply, Thumbnailer};
use crate::app::{
    artifact::CaptureTarget,
    desktop::Desktop,
    history::{FILE_NOT_FOUND, RowToken},
    picture_file::{Head, Picture},
    state::{Page, Preview, WindowPresence},
    tests::support::Fixture,
};

/// Add a record whose file holds a picture of `width`, and return its identity.
fn add_picture(fixture: &Fixture, name: &str, width: u32) -> i64 {
    draw(fixture, name, width);
    add_file(fixture, name)
}

/// Put a picture of `width` into a file, whatever was there.
fn draw(fixture: &Fixture, name: &str, width: u32) {
    RgbaImage::from_pixel(width, 20, Rgba([200, 100, 50, 255]))
        .save(fixture.directory.path().join(name))
        .unwrap();
}

fn add_file(fixture: &Fixture, name: &str) -> i64 {
    let path = fixture.directory.path().join(name);

    fixture
        .open_storage()
        .insert_history(&HistoryEntry {
            // The clock of the machine may step back while the records are written.
            created_at: 1_700_000_000,
            ..HistoryEntry::local(name.to_owned(), 1, &path)
        })
        .unwrap()
}

/// Let the workers finish everything that is on their list.
fn settle(fixture: &mut Fixture) {
    settle_while(fixture, Desktop::needs_tick);
}

/// The same while an upload is on its way, which nobody works on here.
fn settle_files(fixture: &mut Fixture) {
    settle_while(fixture, |desktop| {
        desktop.is_glancing()
            || desktop.history_is_pending()
            || desktop.preview_is_pending()
            || desktop.thumbnails_are_pending()
    });
}

fn settle_while(fixture: &mut Fixture, is_busy: impl Fn(&Desktop) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);

    while is_busy(&fixture.desktop) {
        assert!(
            Instant::now() < deadline,
            "the pictures were never finished"
        );
        thread::sleep(Duration::from_millis(2));
        fixture.desktop.tick(Instant::now());
    }
}

fn natural_width(fixture: &Fixture, entry_id: i64) -> Option<u32> {
    fixture
        .desktop
        .state
        .history
        .thumbnails
        .get(&entry_id)
        .map(|picture| picture.natural.0)
}

fn recent_token(fixture: &Fixture, entry_id: i64) -> RowToken {
    fixture
        .desktop
        .state
        .history
        .recent
        .iter()
        .map(|row| row.token)
        .find(|token| token.entry_id == entry_id)
        .unwrap()
}

#[test]
fn the_newest_records_get_pictures_before_anybody_opens_the_history() {
    let mut fixture = Fixture::new();
    let old = (0..12)
        .map(|index| add_picture(&fixture, &format!("{index}.png"), 30 + index))
        .collect::<Vec<_>>();

    fixture.desktop.window_shown();
    settle(&mut fixture);

    assert_eq!(natural_width(&fixture, old[11]), Some(41));
    assert_eq!(natural_width(&fixture, old[4]), Some(34));
    assert_eq!(natural_width(&fixture, old[3]), None);

    fixture.desktop.show_page(Page::History);
    settle(&mut fixture);

    assert_eq!(natural_width(&fixture, old[0]), Some(30));
    assert_eq!(fixture.desktop.state.history.thumbnails.len(), 12);

    // Going back and forth does not decode anything again.
    fixture.desktop.show_page(Page::Capture);
    fixture.desktop.show_page(Page::History);

    assert!(!fixture.desktop.thumbnails_are_pending());
    assert_eq!(fixture.desktop.state.history.thumbnails.len(), 12);
}

#[test]
fn files_without_a_picture_do_not_stop_the_others() {
    let mut fixture = Fixture::new();
    let picture = add_picture(&fixture, "picture.png", 30);
    let text = add_file(&fixture, "notes.txt");
    let broken = add_file(&fixture, "broken.png");

    std::fs::write(fixture.directory.path().join("notes.txt"), "text").unwrap();
    std::fs::write(
        fixture.directory.path().join("broken.png"),
        b"\x89PNG\r\n\x1a\nbroken",
    )
    .unwrap();
    fixture.desktop.window_shown();
    settle(&mut fixture);

    assert_eq!(natural_width(&fixture, picture), Some(30));
    assert_eq!(natural_width(&fixture, text), None);
    assert_eq!(natural_width(&fixture, broken), None);
}

#[test]
fn dimensions_are_known_as_long_as_the_record_is_shown() {
    let mut fixture = Fixture::new();
    let picture = add_picture(&fixture, "picture.png", 30);
    let text = add_file(&fixture, "notes.txt");

    std::fs::write(fixture.directory.path().join("notes.txt"), "text").unwrap();
    fixture.desktop.window_shown();
    settle(&mut fixture);
    let heads = &fixture.desktop.state.history.heads;

    assert_eq!(heads.get(&picture), Some(&Head::sample(30, 20)));
    assert_eq!(heads.get(&text), None);

    // The page of the history is not visible yet, and it must not move when it is.
    for index in 0..9 {
        add_picture(&fixture, &format!("{index}.png"), 40 + index);
    }

    fixture.desktop.refresh_history().unwrap();
    fixture.desktop.wait_for_history();
    let history = &fixture.desktop.state.history;

    assert!(
        history
            .recent
            .iter()
            .all(|row| row.token.entry_id != picture)
    );
    assert_eq!(history.heads.get(&picture), Some(&Head::sample(30, 20)));

    fixture.desktop.window_closed();
    assert!(fixture.desktop.state.history.heads.is_empty());
}

#[test]
fn a_worker_that_ends_does_not_leave_the_records_waiting() {
    let mut fixture = Fixture::new();
    let (requests, request_rx) = mpsc::channel();
    let (reply_tx, replies) = mpsc::channel();

    fixture.desktop.thumbnailer = Thumbnailer {
        requests,
        replies,
        generation: Arc::new(Mutex::new(0)),
        wanted: Vec::new(),
    };
    add_picture(&fixture, "first.png", 30);
    add_picture(&fixture, "second.png", 31);
    fixture.desktop.window_shown();
    let deadline = Instant::now() + Duration::from_secs(10);
    let request = loop {
        // The pictures are only requested once the records are loaded.
        fixture.desktop.tick(Instant::now());

        match request_rx.recv_timeout(Duration::from_millis(2)) {
            Ok(request) => break request,
            Err(error) => assert!(Instant::now() < deadline, "no pictures requested: {error}"),
        }
    };

    assert_eq!(request.pictures.len(), 2);
    reply_tx
        .send(Reply {
            entry_id: request.pictures[0].entry_id,
            picture: None,
        })
        .unwrap();
    fixture.desktop.tick(Instant::now());
    assert!(fixture.desktop.thumbnails_are_pending());

    drop((request_rx, reply_tx));
    fixture.desktop.tick(Instant::now());
    assert!(!fixture.desktop.thumbnails_are_pending());

    // Records that turn up later are not waited for either.
    add_picture(&fixture, "third.png", 32);
    fixture.desktop.refresh_history().unwrap();
    settle(&mut fixture);
    assert!(!fixture.desktop.thumbnails_are_pending());
    assert!(fixture.desktop.state.history.thumbnails.is_empty());
}

#[test]
fn pictures_are_kept_while_their_record_stays_and_released_with_the_window() {
    let mut fixture = Fixture::new();
    let first = add_picture(&fixture, "first.png", 30);

    fixture.desktop.window_shown();
    settle(&mut fixture);
    let kept = fixture.desktop.state.history.thumbnails[&first]
        .for_width(1.0)
        .clone();
    let second = add_picture(&fixture, "second.png", 31);

    fixture.desktop.refresh_history().unwrap();
    settle(&mut fixture);

    assert_eq!(natural_width(&fixture, second), Some(31));
    assert!(Arc::ptr_eq(
        fixture.desktop.state.history.thumbnails[&first].for_width(1.0),
        &kept
    ));
    assert_eq!(fixture.desktop.take_retired_images().len(), 0);

    fixture.open_storage().remove_history(first).unwrap();
    fixture.desktop.refresh_history().unwrap();
    settle(&mut fixture);

    assert_eq!(natural_width(&fixture, first), None);
    assert!(
        fixture
            .desktop
            .take_retired_images()
            .iter()
            .any(|image| Arc::ptr_eq(image, &kept))
    );

    fixture.desktop.window_closed();

    assert_eq!(fixture.desktop.state.window, WindowPresence::Closed);
    assert!(fixture.desktop.state.history.thumbnails.is_empty());
    assert!(!fixture.desktop.thumbnails_are_pending());
}

#[test]
fn a_recent_record_returns_to_the_capture_page_with_its_actions() {
    let mut fixture = Fixture::new();
    let entry_id = add_picture(&fixture, "design.png", 30);

    fixture.desktop.window_shown();
    settle(&mut fixture);
    let token = recent_token(&fixture, entry_id);

    fixture.desktop.open_recent(token);
    settle(&mut fixture);
    let latest = &fixture.desktop.state.latest;

    assert_eq!(latest.receipt.entry_id, entry_id);
    assert_eq!(latest.receipt.display_name(), "design.png");
    assert!(latest.receipt.history_saved);
    assert_eq!(latest.ended, None);
    assert!(matches!(latest.preview, Preview::Ready(_)));
}

/// An upload sends the file as it is now, and nobody may see another picture beside the button.
#[test]
fn a_file_that_another_program_has_changed_is_shown_as_it_is_now() {
    let mut fixture = Fixture::with_config(|config| config.uploader_kind = UploaderKind::Litterbox);
    let entry_id = add_picture(&fixture, "photo.png", 30);

    fixture.desktop.window_shown();
    settle(&mut fixture);
    let token = recent_token(&fixture, entry_id);

    fixture.desktop.open_recent(token);
    settle(&mut fixture);

    // Nothing is different yet, so even an open menu keeps its row.
    let token = recent_token(&fixture, entry_id);

    fixture.desktop.window_activated();
    settle(&mut fixture);
    assert_eq!(recent_token(&fixture, entry_id), token);

    for (width, look) in [
        (50, Desktop::window_activated as fn(&mut Desktop)),
        (60, |desktop| desktop.upload(CaptureTarget::Latest)),
    ] {
        draw(&fixture, "photo.png", width);
        look(&mut fixture.desktop);
        settle_files(&mut fixture);
        let state = &fixture.desktop.state;

        assert_eq!(natural_width(&fixture, entry_id), Some(width));
        assert_eq!(
            state.history.heads.get(&entry_id),
            Some(&Head::sample(width, 20))
        );
        assert_eq!(
            state
                .latest
                .preview
                .picture()
                .map(|picture| picture.natural),
            Some((width, 20)),
            "the Capture page has the same picture"
        );
    }

    // The list was loaded for another reason, and the Capture page still has the old pixels.
    draw(&fixture, "photo.png", 70);
    fixture.desktop.refresh_history().unwrap();
    settle_files(&mut fixture);
    assert_eq!(natural_width(&fixture, entry_id), Some(70));
}

/// It stands beside the picture and its dimensions, which come from the same file.
#[test]
fn the_size_of_a_file_that_was_changed_is_told_and_not_recorded() {
    let mut fixture = Fixture::new();
    let entry_id = add_picture(&fixture, "photo.png", 30);
    let path = fixture.directory.path().join("photo.png");
    let recent_size = |fixture: &Fixture| {
        let recent = &fixture.desktop.state.history.recent;

        recent[0].size.to_string()
    };

    fixture.desktop.window_shown();
    settle(&mut fixture);
    let token = recent_token(&fixture, entry_id);

    fixture.desktop.open_recent(token);
    settle(&mut fixture);

    for width in [40, 4_000] {
        draw(&fixture, "photo.png", width);
        fixture.desktop.window_activated();
        settle_files(&mut fixture);
        let size = path.metadata().unwrap().len();

        assert_eq!(recent_size(&fixture), format_size(size));
        assert_eq!(fixture.desktop.state.latest.size_bytes(), size);
    }

    // The file is read again, and the old size does not come back meanwhile.
    fixture.desktop.previewer.forget_source();
    fixture.desktop.refresh_preview();
    assert!(fixture.desktop.preview_is_pending());
    assert!(fixture.desktop.state.latest.size_bytes() > 100);
    settle_files(&mut fixture);

    // Without the file only its record tells how large it was.
    std::fs::remove_file(path).unwrap();
    fixture.desktop.refresh_history().unwrap();
    settle_files(&mut fixture);
    assert_eq!(recent_size(&fixture), "1 B");
    assert_eq!(fixture.desktop.state.latest.size_bytes(), 1);
}

#[test]
fn a_recent_record_without_its_file_says_so_and_changes_nothing_else() {
    let mut fixture = Fixture::new();
    let kept = add_picture(&fixture, "kept.png", 30);
    let entry_id = add_picture(&fixture, "gone.png", 30);

    fixture.desktop.window_shown();
    settle(&mut fixture);
    let token = recent_token(&fixture, kept);

    fixture.desktop.open_recent(token);
    std::fs::remove_file(fixture.directory.path().join("gone.png")).unwrap();
    let token = recent_token(&fixture, entry_id);

    fixture.desktop.open_recent(token);
    let state = &fixture.desktop.state;

    assert_eq!(state.latest.receipt.display_name(), "kept.png");
    assert_eq!(state.notice.as_ref().unwrap().text, FILE_NOT_FOUND);
    assert!(
        state
            .history
            .recent
            .iter()
            .any(|row| row.token.entry_id == entry_id && !row.has_local_file())
    );
}

#[test]
fn the_latest_capture_is_in_the_list_with_its_first_frame() {
    let mut fixture = Fixture::new();

    fixture.desktop.window_shown();
    settle(&mut fixture);

    let entry_id = add_picture(&fixture, "map.png", 2000);
    let latest = &mut fixture.desktop.state.latest;
    let preview = Picture::sample(2000, 20);

    latest.receipt.local_path = fixture
        .directory
        .path()
        .join("map.png")
        .display()
        .to_string();
    latest.preview = Preview::Ready(preview.clone());
    fixture.desktop.refresh_history().unwrap();
    fixture.desktop.wait_for_history();

    let copy = &fixture.desktop.state.history.thumbnails[&entry_id];

    assert!(!fixture.desktop.thumbnails_are_pending(), "nothing is read");
    assert_eq!(copy.natural, (2000, 20));
    assert!((512..1024).contains(&copy.size.0), "{:?}", copy.size);
    // Each of them is taken back from the graphics card alone.
    assert!(!Arc::ptr_eq(copy.for_width(1.), preview.for_width(1.)));
}
