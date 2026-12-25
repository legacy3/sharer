use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Duration,
};

use sharer::history::HistoryEntry;

use super::{
    BOUNDS, Preview, PreviewReply, PreviewRequest, Previewer, decode_requests, load_preview,
    unavailable,
};
use crate::app::{
    job::ProcessedUpload,
    picture_file::{self, Contents, MAX_SOURCE_BYTES, Picture},
    result::SAVED,
    tests::support::{Fixture, png, processed, thumbnail},
};

/// An open window whose preview worker is played by the test.
struct Harness {
    fixture: Fixture,
    requests: Receiver<PreviewRequest>,
    replies: SyncSender<PreviewReply>,
}

impl Harness {
    fn new() -> Self {
        let (requests, request_rx) = mpsc::sync_channel(1);
        let (reply_tx, replies) = mpsc::sync_channel(1);
        let mut fixture = Fixture::new();

        fixture.desktop.previewer = Previewer {
            requests,
            replies,
            current_generation: Arc::new(Mutex::new(0)),
            generation: 0,
            path: PathBuf::new(),
            decoded: None,
            seen: None,
            pending: None,
        };
        fixture.desktop.window_shown();

        Self {
            fixture,
            requests: request_rx,
            replies: reply_tx,
        }
    }

    /// A capture was saved, and is the latest result now.
    fn save(&mut self, path: &str) {
        self.fixture.finish_job(processed(saved(path)));
    }

    fn answer(&self, request: PreviewRequest, preview: Preview) {
        self.replies
            .send(PreviewReply {
                request,
                preview,
                stamp: None,
            })
            .unwrap();
    }

    /// Time passes. Returns whether the interface has to show another preview.
    fn refresh(&mut self) -> bool {
        self.fixture.desktop.refresh_preview()
    }

    fn preview(&self) -> &Preview {
        &self.fixture.desktop.state.latest.preview
    }
}

fn saved(path: &str) -> HistoryEntry {
    HistoryEntry::local(path.to_owned(), 3, Path::new(path))
}

/// The size tells one sample from another.
fn sample_preview(width: u32) -> Preview {
    let Ok(Contents::Picture(picture)) =
        picture_file::decode(&png(width, 3, [40, 180, 200, 255]), BOUNDS)
    else {
        panic!("expected a picture");
    };

    Preview::Ready(picture)
}

/// Why there is no picture.
fn explanation(preview: &Preview) -> &str {
    match preview {
        Preview::Unsupported(words) | Preview::Unavailable(words) => words,

        Preview::Empty | Preview::Loading | Preview::Ready(_) => {
            panic!("expected an explanation, found {preview:?}")
        }
    }
}

fn picture(preview: &Preview) -> &Picture {
    preview
        .picture()
        .unwrap_or_else(|| panic!("expected a picture, found {preview:?}"))
}

#[test]
fn a_picture_is_described_by_its_format_and_its_original_size() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("capture.png");
    let bytes = png(3200, 1800, [2, 4, 6, 255]);

    std::fs::write(&path, &bytes).unwrap();
    let preview = load_preview(&path).unwrap();

    // A capture of a common display fills a maximized window without being blurred.
    assert_eq!((BOUNDS.width, BOUNDS.height), (2560, 1600));
    let picture = picture(&preview);

    assert_eq!(picture.size, (2560, 1440));
    assert_eq!((picture.format, picture.natural), ("PNG", (3200, 1800)));
}

#[test]
fn files_without_a_picture_say_what_can_be_done_with_them() {
    let directory = tempfile::tempdir().unwrap();
    let text = directory.path().join("notes.txt");
    let large = tempfile::NamedTempFile::new_in(directory.path()).unwrap();

    std::fs::write(&text, "a plain text artifact").unwrap();
    std::fs::write(large.path(), png(40, 30, [2, 4, 6, 255])).unwrap();
    large.as_file().set_len(MAX_SOURCE_BYTES + 1).unwrap();
    let preview = load_preview(&text).unwrap();

    assert!(matches!(preview, Preview::Unsupported(_)));
    assert_eq!(
        explanation(&preview),
        "21 B. Open the file to view its contents."
    );
    let preview = load_preview(large.path()).unwrap();

    assert!(matches!(preview, Preview::Unavailable(_)));
    assert!(explanation(&preview).starts_with("Too large for a preview: 40 \u{d7} 30, "));
}

#[test]
fn stale_reply_never_replaces_a_new_receipt_or_changes_job_status() {
    let mut harness = Harness::new();

    harness.save("first.png");
    let old_request = harness.requests.try_recv().unwrap();

    // The first picture is still being decoded when an upload finishes.
    harness.fixture.finish_job(ProcessedUpload {
        copied: Some(crate::app::state::Copied::Link),
        ..processed(HistoryEntry {
            link: "https://public.example/second".to_owned(),
            ..saved("second.png")
        })
    });
    let current_request = harness.requests.try_recv().unwrap();
    let status = harness.fixture.desktop.state.status.clone();

    assert_eq!(status.headline, "Uploaded");
    assert_eq!(status.detail, format!("Link copied to clipboard. {SAVED}"));

    let old_picture = sample_preview(4);
    let old_pixels = Arc::downgrade(picture(&old_picture).for_width(4.0));

    harness.answer(old_request, old_picture);
    assert!(!harness.refresh());
    assert!(harness.preview().is_loading());
    assert!(old_pixels.upgrade().is_none());
    assert!(harness.fixture.desktop.needs_tick());

    harness.answer(current_request, unavailable("No preview for this file"));
    assert!(harness.refresh());
    assert!(matches!(harness.preview(), Preview::Unavailable(_)));
    assert_eq!(explanation(harness.preview()), "No preview for this file");
    assert_eq!(harness.fixture.desktop.state.status, status);
    assert_eq!(harness.fixture.desktop.state.latest.outcome, *status);
}

#[test]
fn clearing_and_reusing_the_same_path_invalidates_old_bytes() {
    let mut harness = Harness::new();

    harness.save("capture.png");
    let old_request = harness.requests.try_recv().unwrap();

    // Another capture took over the name of the file.
    harness.save("capture.png");
    let current_request = harness.requests.try_recv().unwrap();

    assert_eq!(old_request.path, current_request.path);
    assert_ne!(old_request.generation, current_request.generation);
    harness.answer(old_request, sample_preview(4));
    harness.refresh();
    assert!(harness.preview().is_loading());

    harness.answer(current_request, sample_preview(5));
    harness.refresh();
    assert_eq!(picture(harness.preview()).size, (5, 3));
    let pixels = Arc::downgrade(thumbnail(&harness.fixture.desktop));

    // A result without a local file has nothing to show.
    harness.fixture.finish_job(processed(HistoryEntry {
        link: "https://public.example/remote".to_owned(),
        local_path: String::new(),
        ..saved("remote.png")
    }));
    assert!(harness.preview().is_empty());
    // The renderer releases its copy before the last reference goes.
    assert_eq!(harness.fixture.desktop.take_retired_images().len(), 1);
    assert!(pixels.upgrade().is_none());
    assert!(harness.requests.try_recv().is_err());
}

#[test]
fn recreated_window_requests_the_same_path_again_without_an_empty_tick() {
    let mut harness = Harness::new();

    harness.save("capture.png");
    let first_request = harness.requests.try_recv().unwrap();

    harness.fixture.desktop.window_closed();
    harness.fixture.desktop.window_shown();
    let second_request = harness.requests.try_recv().unwrap();

    assert_eq!(first_request.path, second_request.path);
    assert_ne!(first_request.generation, second_request.generation);
    harness.answer(first_request, sample_preview(4));
    harness.refresh();
    assert!(harness.preview().is_loading());

    // The same holds when only the picture was dropped.
    harness.fixture.desktop.state.latest.preview = Preview::Empty;
    assert!(harness.refresh());
    let third_request = harness.requests.try_recv().unwrap();

    assert_ne!(second_request.generation, third_request.generation);
    harness.answer(second_request, sample_preview(4));
    harness.refresh();
    assert!(harness.preview().is_loading());
}

#[test]
fn saturated_request_queue_retains_only_the_newest_pending_path() {
    let mut harness = Harness::new();

    harness.save("first.png");
    harness.save("second.png");
    harness.save("newest.png");
    let first = harness.requests.try_recv().unwrap();

    assert_eq!(first.path, PathBuf::from("first.png"));
    assert!(harness.fixture.desktop.needs_tick());
    harness.refresh();
    let newest = harness.requests.try_recv().unwrap();

    assert_eq!(newest.path, PathBuf::from("newest.png"));
    assert!(harness.requests.try_recv().is_err());
    assert!(harness.fixture.desktop.previewer.pending.is_none());
}

#[test]
fn suspension_drains_completed_images_and_releases_the_queue() {
    let mut harness = Harness::new();

    harness.save("capture.png");
    let request = harness.requests.try_recv().unwrap();
    let completed = sample_preview(4);
    let pixels = Arc::downgrade(picture(&completed).for_width(4.0));

    harness.answer(request, completed);
    harness.fixture.desktop.window_closed();
    let previewer = &harness.fixture.desktop.previewer;

    assert!(previewer.replies.try_recv().is_err());
    assert!(previewer.path.as_os_str().is_empty());
    assert!(previewer.pending.is_none());
    assert!(pixels.upgrade().is_none());
    assert!(harness.preview().is_empty());
    assert!(!harness.refresh());
    assert!(harness.requests.try_recv().is_err());
}

#[test]
fn a_picture_on_screen_is_released_when_the_window_closes() {
    let mut harness = Harness::new();

    harness.save("capture.png");
    let request = harness.requests.try_recv().unwrap();

    harness.answer(request, sample_preview(4));
    harness.refresh();
    let pixels = Arc::downgrade(thumbnail(&harness.fixture.desktop));

    harness.fixture.desktop.window_closed();
    assert!(harness.preview().is_empty());
    assert!(pixels.upgrade().is_none());
    assert_eq!(
        harness.fixture.desktop.state.latest.receipt.local_path,
        "capture.png"
    );
}

#[test]
fn the_worker_ignores_a_request_that_was_given_up() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("capture.png");

    std::fs::write(&path, png(4, 3, [40, 180, 200, 255])).unwrap();

    for (current_generation, is_published) in [(1, true), (2, false)] {
        let (requests, request_rx) = mpsc::sync_channel(1);
        let (reply_tx, replies) = mpsc::sync_channel(1);

        requests
            .send(PreviewRequest {
                generation: 1,
                path: path.clone(),
            })
            .unwrap();
        drop(requests);
        decode_requests(&request_rx, &reply_tx, &Mutex::new(current_generation));
        let published = replies
            .try_recv()
            .is_ok_and(|reply| matches!(reply.preview, Preview::Ready(_)));

        assert_eq!(published, is_published);
    }
}

#[test]
fn a_picture_given_up_while_it_was_decoded_is_never_left_behind() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("capture.png");

    std::fs::write(&path, png(1920, 1080, [40, 180, 200, 255])).unwrap();

    for delay in [0, 5, 20] {
        let (requests, request_rx) = mpsc::sync_channel(1);
        let (reply_tx, replies) = mpsc::sync_channel(1);
        let current_generation = Arc::new(Mutex::new(0));
        let worker_generation = Arc::clone(&current_generation);
        let worker =
            thread::spawn(move || decode_requests(&request_rx, &reply_tx, &worker_generation));
        let mut previewer = Previewer {
            requests,
            replies,
            current_generation,
            generation: 0,
            path: PathBuf::new(),
            decoded: None,
            seen: None,
            pending: None,
        };
        let mut preview = Preview::Empty;

        previewer.refresh(path.to_str().unwrap(), &mut preview);
        assert!(preview.is_loading());
        thread::sleep(Duration::from_millis(delay));
        previewer.suspend();
        let Previewer {
            requests, replies, ..
        } = previewer;

        // The worker finishes what it has begun, and nobody would collect the result.
        drop(requests);
        worker.join().unwrap();
        assert!(replies.try_recv().is_err(), "given up after {delay} ms");
    }
}

#[test]
fn real_worker_decodes_a_saved_image() {
    let mut fixture = Fixture::new();
    let path = fixture.directory.path().join("local.png");
    let bytes = png(8, 6, [20, 30, 40, 255]);

    std::fs::write(&path, &bytes).unwrap();
    fixture.desktop.window_shown();
    fixture.finish_job(processed(HistoryEntry::local(
        "local.png".to_owned(),
        3,
        &path,
    )));
    assert!(fixture.desktop.state.latest.preview.is_loading());
    assert!(fixture.desktop.needs_tick());
    fixture.wait_for_preview();
    let preview = &fixture.desktop.state.latest.preview;

    let picture = picture(preview);

    assert_eq!(picture.size, (8, 6));
    assert_eq!((picture.format, picture.natural), ("PNG", (8, 6)));
    assert_eq!(
        thumbnail(&fixture.desktop).as_bytes(0).unwrap(),
        [40, 30, 20, 255].repeat(8 * 6)
    );
    assert!(!fixture.desktop.preview_is_pending());
}

#[test]
fn disconnected_worker_finishes_loading_with_an_unavailable_preview() {
    let mut harness = Harness::new();

    harness.save("capture.png");
    let _request = harness.requests.try_recv().unwrap();
    let status = harness.fixture.desktop.state.status.clone();
    let Harness {
        mut fixture,
        replies,
        ..
    } = harness;

    drop(replies);
    assert!(fixture.desktop.refresh_preview());
    assert!(matches!(
        fixture.desktop.state.latest.preview,
        Preview::Unavailable(_)
    ));
    assert_eq!(fixture.desktop.state.status, status);
    assert_eq!(status.headline, SAVED);
    assert!(!fixture.desktop.preview_is_pending());
}

#[test]
fn a_waiting_request_without_a_worker_tells_the_interface() {
    let mut harness = Harness::new();

    // The second request has to wait, because the worker did not take the first one yet.
    harness.save("first.png");
    harness.save("second.png");
    let Harness {
        mut fixture,
        requests,
        replies,
    } = harness;

    drop(requests);
    assert!(fixture.desktop.refresh_preview());
    assert_eq!(
        explanation(&fixture.desktop.state.latest.preview),
        "Preview could not be loaded."
    );
    drop(replies);
}
