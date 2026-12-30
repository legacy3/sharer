use std::path::Path;

#[cfg(unix)]
use rustix::process::{WaitId, WaitIdOptions, waitid};
use sharer::{
    history::HistoryEntry,
    upload::{UploadPayload, UploaderKind},
};

use super::*;
use crate::app::{
    desktop::DesktopEvent,
    job::{JobResult, ProcessedUpload},
    result::SAVED,
    state::{Failure, NoticeArea},
    tests::support::{Fixture, UNSAVED, png, processed, thumbnail},
};

mod frozen;

/// The history could not keep the latest upload, so its links only exist on screen.
fn previous_artifact() -> Fixture {
    let mut fixture = Fixture::new();
    let path = fixture.directory.path().join("previous.png");

    std::fs::write(&path, png(1, 1, [82, 224, 191, 255])).unwrap();
    fixture.desktop.window_shown();
    fixture.finish_job(ProcessedUpload {
        history_warning: Some(UNSAVED.to_owned()),
        ..processed(HistoryEntry {
            link: "https://public.example/previous".to_owned(),
            delete_url: "https://delete.example/private-unsaved-capability".to_owned(),
            ..HistoryEntry::local("previous.png".to_owned(), 1, &path)
        })
    });
    fixture.wait_for_preview();
    fixture.effects();
    fixture
}

fn assert_previous_artifact(desktop: &Desktop, directory: &Path) {
    let latest = &desktop.state.latest;
    let receipt = &latest.receipt;

    assert_eq!(
        Path::new(&receipt.local_path),
        directory.join("previous.png")
    );
    assert_eq!(receipt.link, "https://public.example/previous");
    assert_eq!(
        receipt.delete_url,
        "https://delete.example/private-unsaved-capability"
    );
    assert!(!receipt.history_saved);
    assert_eq!(receipt.problems, [UNSAVED]);
    assert_eq!(receipt.display_name(), "previous.png");
    assert_eq!(latest.outcome.tone, Tone::Caution);
    assert_eq!(latest.outcome.headline, "Uploaded");
    assert_eq!(
        latest.outcome.detail,
        format!("Link ready to copy. {SAVED}. {UNSAVED}")
    );
    let picture = latest.preview.picture().unwrap();

    assert_eq!((picture.format, picture.natural), ("PNG", (1, 1)));
    assert_eq!(picture.size, (1, 1));
    assert_eq!(thumbnail(desktop).as_bytes(0).unwrap(), [191, 224, 82, 255]);
}

/// A shortcut opens the overlay while there is no window, and the user presses Escape.
fn leave_overlay(fixture: &mut Fixture) {
    fixture.desktop.capture_region();
    let effects = fixture.effects();
    let [Effect::SelectRegion(request)] = effects.as_slice() else {
        panic!("expected only a region selection, found {effects:?}");
    };

    assert!(!request.restore_window);
    fixture.desktop.region_cancelled(request);
    assert_eq!(fixture.desktop.state.work, Work::Idle);
    assert!(fixture.effects().is_empty());
}

fn prepared() -> Job {
    Job {
        source: JobSource::Prepared {
            payload: sharer::upload::UploadPayload::from_bytes(
                vec![1],
                "next.png".to_owned(),
                "image/png".to_owned(),
            ),
            warning: None,
            save_directory: Some(PathBuf::from("captures")),
            is_unanswered: false,
        },
        upload: None,
        shown: None,
        remove_exif: true,
        copy_image: false,
        cancellation: Arc::default(),
    }
}

#[test]
fn escape_and_confirmed_capture_preserve_the_previous_artifact() {
    for area in [NoticeArea::Latest, NoticeArea::History] {
        let mut fixture = previous_artifact();
        let directory = fixture.directory.path().to_owned();

        fixture
            .desktop
            .notify(area, "Could not copy public link", true);
        let notice = fixture.desktop.state.notice.clone();

        fixture.desktop.capture_region();
        assert_eq!(
            fixture.desktop.state.work,
            Work::Selecting(SelectionPurpose::Screenshot)
        );
        assert_previous_artifact(&fixture.desktop, &directory);
        assert_eq!(fixture.desktop.state.latest.ended, None);
        assert_eq!(fixture.desktop.state.notice, notice);
        let effects = fixture.effects();
        let [Effect::SelectRegion(request)] = effects.as_slice() else {
            panic!("expected only a region selection, found {effects:?}");
        };

        // Escape, on any of the overlays.
        fixture.desktop.region_cancelled(request);
        assert!(!fixture.desktop.state.work.is_busy());
        assert_eq!(fixture.desktop.state.status.tone, Tone::Neutral);
        assert_eq!(
            fixture.desktop.state.status.detail,
            "Region selection canceled"
        );
        assert!(matches!(
            fixture.effects().as_slice(),
            [Effect::RestoreWindow]
        ));
        assert_previous_artifact(&fixture.desktop, &directory);
        assert_eq!(fixture.desktop.state.latest.ended, None);
        assert_eq!(fixture.desktop.state.notice, notice);
        assert!(fixture.jobs.try_recv().is_err());

        // The native macOS selector sends a prepared payload through this same path.
        // Confirmation clears stale action feedback, while the previous receipt remains
        // recoverable until the new attempt produces a replacement.
        fixture.desktop.send_capture(prepared());
        let job = fixture.jobs.try_recv().unwrap();

        assert!(matches!(job.source, JobSource::Prepared { .. }));
        assert!(fixture.desktop.state.work.is_busy());
        assert_previous_artifact(&fixture.desktop, &directory);
        assert_eq!(fixture.desktop.state.notice, None);
    }
}

/// Record the middle of a small display.
fn record(fixture: &mut Fixture) -> RecordingWork {
    let request = fixture
        .desktop
        .region_request(SelectionPurpose::Recording)
        .unwrap();
    let screen = CapturedScreen::from_preview(image::RgbaImage::new(64, 48), (0, 0));

    fixture.choose(&request, screen, [0.25, 0.25, 0.5, 0.5]);

    match fixture.desktop.state.work {
        Work::Recording(recording) => recording,
        ref work => panic!("expected a recording, found {work:?}"),
    }
}

#[test]
fn a_recording_keeps_the_options_with_which_it_was_started() {
    for uploads in [true, false] {
        for stops_by_itself in [true, false] {
            let mut fixture = Fixture::with_config(|config| {
                config.uploader_kind = UploaderKind::Litterbox;
                config.behavior.auto_upload_captures = uploads;
            });
            let recording = record(&mut fixture);

            assert_eq!(recording.uploads, uploads);

            // The switch on the capture page only concerns the next capture.
            fixture.desktop.upload_new_captures(!uploads);
            assert_eq!(
                fixture.desktop.config().behavior.auto_upload_captures,
                !uploads
            );

            if stops_by_itself {
                fixture.finish_capture();
            } else {
                fixture.desktop.toggle_recording();
            }

            let state = &fixture.desktop.state;

            assert_eq!(state.work, Work::Encoding);
            assert_eq!(
                state.status.detail.contains("upload"),
                uploads,
                "{}",
                state.status.detail
            );
        }
    }
}

#[test]
fn a_recording_that_no_folder_has_taken_keeps_its_destination() {
    for uploads in [true, false] {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
            config.behavior.auto_upload_captures = uploads;
        });

        record(&mut fixture);
        fixture.jobs.try_recv().unwrap();
        fixture.desktop.handle(
            DesktopEvent::Job(JobResult::Error {
                failure: Failure::new(FailureStage::Save, "This drive is full"),
                payload: Some(Box::new(UploadPayload::from_bytes(
                    vec![1, 2, 3],
                    "recording.mp4".to_owned(),
                    "video/mp4".to_owned(),
                ))),
            }),
            Instant::now(),
        );
        fixture.desktop.config.behavior.auto_upload_captures = true;
        fixture.desktop.retry_held();
        assert_eq!(fixture.jobs.try_recv().unwrap().upload.is_some(), uploads);
    }
}

#[test]
fn a_recording_knows_the_size_of_its_frames() {
    let mut fixture = Fixture::with_config(|config| {
        config.behavior.capture_resolution = CaptureResolution::Logical;
    });

    assert_eq!(record(&mut fixture).size, Some((32, 24)));

    // A length that is odd gets another line in a video, and only there.
    let screen = CapturedScreen::from_preview(image::RgbaImage::new(100, 100), (0, 0));
    let region = screen
        .desktop_region(NormalizedRegion::new([0., 0., 0.33, 0.21]))
        .unwrap();
    let size = |format| frame_size(region, CaptureResolution::Logical, format);

    assert_eq!(size(RecordingFormat::Webp), Some((33, 21)));
    assert_eq!(size(RecordingFormat::Mp4), Some((34, 22)));
}

#[test]
fn stopped_capture_worker_preserves_the_previous_artifact() {
    let mut fixture = previous_artifact();

    fixture
        .desktop
        .notify(NoticeArea::Latest, "Could not copy public link", true);
    drop(fixture.jobs);
    fixture.desktop.send_capture(prepared());

    assert!(!fixture.desktop.state.work.is_busy());
    assert_eq!(fixture.desktop.state.status.tone, Tone::Failure);
    assert_eq!(fixture.desktop.state.status.headline, "Capture failed");
    assert_eq!(
        fixture.desktop.state.status.detail,
        "The background worker has stopped. Restart ShareR."
    );
    assert_previous_artifact(&fixture.desktop, fixture.directory.path());
    assert!(fixture.desktop.state.latest.ended.is_some());
    assert_eq!(fixture.desktop.state.notice, None);
}

#[test]
fn leaving_the_overlay_without_a_window_returns_to_the_latest_result() {
    let mut fixture = previous_artifact();
    let directory = fixture.directory.path().to_owned();
    let outcome = fixture.desktop.state.latest.outcome.clone();

    fixture.fail_job(FailureStage::Capture, "no display was found");
    assert!(fixture.desktop.state.latest.ended.is_some());
    fixture.desktop.window_closed();
    leave_overlay(&mut fixture);
    assert_eq!(*fixture.desktop.state.status, outcome);
    assert_eq!(fixture.desktop.state.latest.ended, None);

    fixture.desktop.window_shown();
    fixture.wait_for_preview();
    assert_previous_artifact(&fixture.desktop, &directory);
    assert_eq!(*fixture.desktop.state.status, outcome);

    // Without any result there is only the welcome.
    let mut fixture = Fixture::new();
    let welcome = fixture.desktop.state.status.clone();

    leave_overlay(&mut fixture);
    assert_eq!(*fixture.desktop.state.status, *welcome);
}

/// The shortcut can come between the choice and the next look at the tool.
#[cfg(unix)]
#[test]
fn a_program_that_has_ended_by_itself_is_not_withdrawn_any_more() {
    let directory = tempfile::tempdir().unwrap();
    let sign = directory.path().join("process");
    let mut tool = Command::new("sh");

    tool.args([
        "-c",
        "echo $$ > \"$0.new\"; mv \"$0.new\" \"$0\"; sleep 0.1",
    ])
    .arg(&sign);

    let (open, withdrawn) = mpsc::channel::<()>();
    let hand = std::thread::spawn(move || {
        while !sign.exists() {
            std::thread::sleep(Duration::from_millis(1));
        }

        let process = std::fs::read_to_string(sign).unwrap();
        let process = Pid::from_raw(process.trim().parse().unwrap()).unwrap();

        // It only looks. Whoever has started the program still has to hear of its end.
        let _ = waitid(
            WaitId::Pid(process),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        );

        drop(open);
    });
    let output = run_until_withdrawn(&mut tool, &withdrawn).unwrap();

    hand.join().unwrap();
    assert!(output.is_some_and(|output| output.status.success()));
}

/// The selection tool of macOS stays on the screen until its process ends.
#[cfg(unix)]
#[test]
fn a_program_that_nobody_waits_for_any_more_is_ended() {
    let (_open, withdrawn) = mpsc::channel();
    let mut tool = Command::new("sh");
    let output = run_until_withdrawn(tool.args(["-c", "echo no display >&2"]), &withdrawn)
        .unwrap()
        .unwrap();

    assert!(output.status.success());
    assert_eq!(output.stderr, b"no display\n");

    // The second one does not listen to the signal.
    for habit in ["", "trap '' INT;"] {
        let directory = tempfile::tempdir().unwrap();
        let sign = directory.path().join("running");
        let mut tool = Command::new("sh");

        tool.args(["-c", &format!("{habit} : > \"$0\"; exec sleep 60")])
            .arg(&sign);

        let (open, withdrawn) = mpsc::channel();
        let hand = std::thread::spawn(move || {
            while !sign.exists() {
                std::thread::sleep(Duration::from_millis(10));
            }

            drop(open);
        });
        let start = Instant::now();
        let output = run_until_withdrawn(&mut tool, &withdrawn).unwrap();

        hand.join().unwrap();
        assert!(output.is_none(), "{habit}");
        assert!(start.elapsed() < Duration::from_secs(30), "{habit}");
    }
}
