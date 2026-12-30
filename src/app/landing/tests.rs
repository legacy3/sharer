use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use image::Rgba;
use sharer::{
    capture::{CapturedScreen, NormalizedRegion},
    config::AppConfig,
    history::HistoryEntry,
    upload::UploaderKind,
};

use super::*;
use crate::app::{
    desktop::Effect,
    job::{FailureStage, ProcessedUpload},
    state::{Failure, Preview, RecordingWork, Work},
    tests::support::{Fixture, png, processed},
};

#[test]
fn the_bench_gets_every_chosen_pixel_from_its_place_on_the_screen() {
    let screen = CapturedScreen::from_preview(RgbaImage::new(100, 80), (-300, 40));
    let region = screen
        .desktop_region(NormalizedRegion::new([0.25, 0.5, 0.5, 0.25]))
        .unwrap();
    // Every pixel names its own position.
    let pixels = RgbaImage::from_fn(50, 20, |x, y| {
        Rgba([x.to_u8().unwrap(), y.to_u8().unwrap(), 7, 255])
    });
    let Cut { picture, origin } = Cut::new(&pixels, region, Some((-310, 60)));
    let seen = origin.unwrap();
    let image = picture.for_width(f32::MAX);

    assert_eq!(picture.natural, (50, 20));
    assert!(picture.is_complete());
    // The renderer has blue first.
    assert!(
        image
            .as_bytes(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pixels.pixels())
            .all(|(shown, chosen)| [shown[2], shown[1], shown[0], shown[3]] == chosen.0)
    );
    assert_eq!(seen.origin, point(DevicePixels(35), DevicePixels(20)));
    assert_eq!(seen.size, size(DevicePixels(50), DevicePixels(20)));

    // Not every platform tells where a window is.
    assert!(Cut::new(&pixels, region, None).origin.is_none());
}

/// Somebody has chosen a region while the window was open.
fn chosen() -> Fixture {
    chosen_with(|_| {})
}

/// Every capture gets a public link, and a copy stays on this computer if somebody wants one.
fn chosen_for_upload(keeps_copy: bool) -> Fixture {
    chosen_with(|config| {
        config.uploader_kind = UploaderKind::Litterbox;
        config.behavior.auto_upload_captures = true;
        config.behavior.save_captures = keeps_copy;
    })
}

fn chosen_with(change: impl FnOnce(&mut AppConfig)) -> Fixture {
    let mut fixture = Fixture::with_config(change);

    fixture.desktop.window_shown();
    choose(&mut fixture);
    fixture
}

fn choose(fixture: &mut Fixture) {
    drop(fixture.effects());
    fixture.desktop.capture_region();
    let effects = fixture.effects();
    let [Effect::SelectRegion(request)] = effects.as_slice() else {
        panic!("expected only a region selection, found {effects:?}");
    };
    let screen = CapturedScreen::from_preview(RgbaImage::new(64, 48), (0, 0));

    fixture.choose(request, screen, [0.25, 0.25, 0.5, 0.5]);
}

/// The worker has written the file of the capture.
fn saved(fixture: &Fixture) -> (PathBuf, ProcessedUpload) {
    let path = fixture.directory.path().join("capture.png");

    std::fs::write(&path, png(32, 24, [82, 224, 191, 255])).unwrap();
    let entry = HistoryEntry::local("capture.png".to_owned(), 1, &path);

    (path, processed(entry))
}

fn landing(fixture: &Fixture) -> &Landing {
    fixture.desktop.state.landing.as_ref().unwrap()
}

#[test]
fn the_chosen_pixels_are_there_until_the_file_is() {
    let mut fixture = chosen();

    assert_eq!(fixture.desktop.state.work, Work::Saving);
    assert!(landing(&fixture).picture().is_some());
    assert!(!landing(&fixture).has_arrived());

    let (_, upload) = saved(&fixture);

    fixture.finish_job(upload);
    assert!(landing(&fixture).has_arrived());
    fixture.wait_for_preview();
    assert!(fixture.desktop.state.latest.preview.picture().is_some());
    // The capture keeps its place on the bench, but nothing is held twice.
    assert!(landing(&fixture).picture().is_none());
    assert_ne!(fixture.desktop.take_retired_images().len(), 0);
}

#[test]
fn the_whole_screen_is_there_before_the_window_comes_back() {
    let mut fixture = Fixture::new();

    fixture.desktop.window_shown();
    fixture.desktop.capture_screen();
    let effects = fixture.effects();
    let Ok([Effect::CaptureScreen(capture)]) = <[Effect; 1]>::try_from(effects) else {
        panic!("expected only a capture of the screen");
    };
    let body = png(32, 24, [82, 224, 191, 255]);
    let payload = UploadPayload::from_bytes(body, "screen.png".into(), "image/png".into());

    fixture
        .desktop
        .expect_landing(Cut::whole(&payload).unwrap());
    assert_eq!(landing(&fixture).picture().unwrap().natural, (32, 24));

    fixture
        .desktop
        .screen_captured(*capture, Ok((payload, None)));
    assert_eq!(fixture.desktop.state.work, Work::Saving);
    assert!(landing(&fixture).picture().is_some());

    let (_, upload) = saved(&fixture);

    fixture.finish_job(upload);
    assert!(landing(&fixture).has_arrived());
}

#[test]
fn a_screen_that_cannot_be_decoded_is_shown_by_its_file() {
    let payload = UploadPayload::from_bytes(vec![1], "screen.png".into(), "image/png".into());

    assert!(Cut::whole(&payload).is_none());
}

/// A region was recorded that is known by its chosen pixels, and its video is saved.
fn recorded(size: Option<(u32, u32)>) -> (Fixture, PathBuf) {
    let mut fixture = chosen();
    let path = fixture.directory.path().join("recording.mp4");
    let started = Instant::now()
        .checked_sub(Duration::from_millis(7600))
        .unwrap();

    std::fs::write(&path, [0; 64]).unwrap();
    fixture.desktop.measure_landing(size);
    fixture.desktop.state.work = Work::Recording(RecordingWork {
        started,
        limit: Duration::from_secs(60),
        size,
        uploads: false,
    });
    fixture.desktop.finish_recording();
    fixture.finish_job(processed(HistoryEntry::local(
        "recording.mp4".to_owned(),
        64,
        &path,
    )));

    (fixture, path)
}

#[test]
fn a_video_is_shown_by_what_was_chosen_for_it() {
    // A video has an even number of pixels in both directions, whatever was chosen.
    let (mut fixture, path) = recorded(Some((30, 24)));

    fixture.wait_for_preview();
    assert!(matches!(
        fixture.desktop.state.latest.preview,
        Preview::Unsupported(_)
    ));
    assert!(landing(&fixture).is_exact());
    assert_eq!(landing(&fixture).picture().unwrap().natural, (30, 24));

    // Its upload is about the same recording.
    let seconds = |fixture: &Fixture| {
        fixture
            .desktop
            .state
            .latest
            .playtime
            .map(|time| time.as_secs())
    };

    assert_eq!(seconds(&fixture), Some(7));
    fixture.finish_job(processed(HistoryEntry {
        link: "https://files.example/recording.mp4".to_owned(),
        ..HistoryEntry::local("recording.mp4".to_owned(), 64, &path)
    }));
    assert_eq!(seconds(&fixture), Some(7));

    let (_, other) = saved(&fixture);

    fixture.finish_job(other);
    assert_eq!(seconds(&fixture), None);
}

#[test]
fn a_picture_without_the_size_of_the_video_does_not_stay() {
    let (mut fixture, _) = recorded(None);

    assert!(!landing(&fixture).is_exact());
    fixture.wait_for_preview();
    assert!(landing(&fixture).picture().is_none());
}

#[test]
fn an_upload_of_the_same_file_keeps_its_place_on_the_bench() {
    let mut fixture = chosen();
    let (path, upload) = saved(&fixture);
    let link = HistoryEntry {
        link: "https://files.example/capture.png".to_owned(),
        ..HistoryEntry::local("capture.png".to_owned(), 1, &path)
    };

    fixture.finish_job(upload);
    let serial = landing(&fixture).serial();

    fixture.finish_job(processed(link));
    assert_eq!(landing(&fixture).serial(), serial);

    // Another file is another capture.
    let other = fixture.directory.path().join("other.png");

    std::fs::write(&other, png(1, 1, [0, 0, 0, 255])).unwrap();
    fixture.finish_job(processed(HistoryEntry::local(
        "other.png".to_owned(),
        1,
        &other,
    )));
    assert!(fixture.desktop.state.landing.is_none());
}

/// The same file after its upload.
fn published(path: &Path) -> HistoryEntry {
    HistoryEntry {
        link: "https://files.example/capture.png".to_owned(),
        ..HistoryEntry::local("capture.png".to_owned(), 1, path)
    }
}

#[test]
fn a_region_becomes_the_result_as_soon_as_its_file_is_saved() {
    for is_answered_early in [false, true] {
        let mut fixture = chosen_for_upload(true);
        let (path, saved) = saved(&fixture);
        let serial = landing(&fixture).serial();

        fixture.begin_sending("capture.png", Some(saved.entry));
        assert!(fixture.desktop.state.latest.is_source);
        assert!(fixture.desktop.state.work.is_uploading());
        assert!(landing(&fixture).has_arrived());
        // Nobody has read the file yet, so the chosen pixels are still needed.
        assert!(fixture.desktop.state.latest.preview.is_loading());
        assert!(landing(&fixture).picture().is_some());

        if !is_answered_early {
            fixture.wait_for_preview();
            assert!(landing(&fixture).picture().is_none());
        }

        fixture.finish_job(processed(published(&path)));
        assert_eq!(landing(&fixture).serial(), serial);
        assert!(landing(&fixture).has_arrived());
        fixture.wait_for_preview();
        assert_eq!(landing(&fixture).serial(), serial);
        assert!(landing(&fixture).picture().is_none());
    }
}

#[test]
fn a_region_keeps_its_place_when_its_upload_ends_without_a_link() {
    for stage in [FailureStage::Upload, FailureStage::UploadCancelled] {
        let mut fixture = chosen_for_upload(true);
        let (_, saved) = saved(&fixture);
        let serial = landing(&fixture).serial();

        fixture.begin_sending("capture.png", Some(saved.entry.clone()));
        fixture.wait_for_preview();
        fixture.finish_job(ProcessedUpload {
            upload_failure: Some(Failure::new(stage, "the host does not answer")),
            ..saved
        });

        assert_eq!(landing(&fixture).serial(), serial);
        fixture.wait_for_preview();
        assert!(fixture.desktop.state.latest.preview.picture().is_some());
    }
}

#[test]
fn a_region_without_a_local_copy_is_shown_by_its_chosen_pixels() {
    let mut fixture = chosen_for_upload(false);

    fixture.begin_sending("capture.png", None);
    assert!(!landing(&fixture).has_arrived());
    fixture.finish_job(processed(HistoryEntry {
        local_path: String::new(),
        ..published(Path::new("capture.png"))
    }));
    assert!(landing(&fixture).has_arrived());
    assert!(landing(&fixture).picture().is_some());

    // Another capture releases them, also in the memory of the graphics card.
    drop(fixture.desktop.take_retired_images());
    let (_, other) = saved(&fixture);

    fixture.finish_job(other);
    assert!(fixture.desktop.state.landing.is_none());
    assert_ne!(fixture.desktop.take_retired_images().len(), 0);
}

#[test]
fn a_region_that_was_neither_saved_nor_uploaded_is_gone() {
    let mut fixture = chosen_for_upload(false);

    fixture.begin_sending("capture.png", None);
    fixture.fail_job(FailureStage::Upload, "the host does not answer");
    assert!(fixture.desktop.state.landing.is_none());
    assert!(fixture.desktop.state.latest.receipt.is_empty());
}

#[test]
fn a_fast_file_does_not_take_the_way_from_the_screen() {
    let mut fixture = chosen();
    let (_, upload) = saved(&fixture);

    fixture.finish_job(upload);
    fixture.wait_for_preview();
    // The window may come back later than the picture was read.
    assert!(landing(&fixture).picture().is_none());
    assert!(landing(&fixture).origin().is_some());

    // Whatever is on the bench in between, the same picture does not come a second time.
    fixture.desktop.capture_screen();
    assert!(landing(&fixture).origin().is_none());
}

#[test]
fn a_region_on_its_way_outlives_the_result_before_it() {
    let mut fixture = Fixture::new();

    fixture.desktop.window_shown();
    let (path, upload) = saved(&fixture);

    fixture.finish_job(upload);
    fixture.wait_for_preview();
    choose(&mut fixture);
    fixture.desktop.local_file_removed(&path);
    assert!(matches!(
        fixture.desktop.state.latest.preview,
        Preview::Empty
    ));
    assert!(landing(&fixture).picture().is_some());
    assert!(landing(&fixture).origin().is_some());
}

#[test]
fn nothing_stays_of_a_capture_that_failed() {
    let mut fixture = chosen();

    fixture.fail_job(FailureStage::Capture, "the display is gone");
    assert!(fixture.desktop.state.landing.is_none());
    assert_ne!(fixture.desktop.take_retired_images().len(), 0);
}

#[test]
fn a_failed_region_leaves_the_result_before_it_alone() {
    let mut fixture = chosen();
    let (_, upload) = saved(&fixture);

    fixture.finish_job(upload);
    choose(&mut fixture);
    assert!(!landing(&fixture).has_arrived());
    fixture.fail_job(FailureStage::Capture, "the display is gone");
    assert!(fixture.desktop.state.landing.is_none());
    assert!(!fixture.desktop.state.latest.receipt.is_empty());
}

#[test]
fn a_closed_window_holds_no_pixels() {
    let mut fixture = chosen();

    fixture.desktop.window_closed();
    assert!(fixture.desktop.state.landing.is_none());
}
