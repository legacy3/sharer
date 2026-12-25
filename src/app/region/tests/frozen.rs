//! What becomes of the pixels of a frozen desktop.

use image::{Rgba, RgbaImage, imageops};
use sharer::config::AppConfig;

use super::*;
use crate::app::job::{JobCallbacks, UploadProgress, process_job_with_history};

/// The middle of a display.
const MIDDLE: [f32; 4] = [0.25, 0.25, 0.5, 0.5];
const SIZE: (u32, u32) = (64, 48);
/// Ordinary windows have 200 nits.
const WHITE: f32 = 2.5;

/// A display where every pixel names its own place, and `mark` the display.
fn display(mark: u8, place: (i32, i32)) -> CapturedScreen {
    let picture = RgbaImage::from_fn(SIZE.0, SIZE.1, |x, y| {
        let [red, green] = [x, y].map(|at| u8::try_from(at * 4).unwrap());

        Rgba([red, green, mark, 255])
    });

    CapturedScreen::from_preview(picture, place)
}

/// An HDR display whose last column shows a light that no ordinary window has.
fn hdr_display(place: (i32, i32)) -> CapturedScreen {
    let share = |at: u32| WHITE * f32::from(u8::try_from(at).unwrap()) / 64.0;

    CapturedScreen::from_light(SIZE, place, WHITE, |x, y| {
        if x == SIZE.0 - 1 {
            [5.0 * WHITE; 3]
        } else {
            [share(x), share(y), WHITE]
        }
    })
}

/// The middle of what the overlay of this display shows.
fn middle(mut screen: CapturedScreen) -> RgbaImage {
    let (width, height) = SIZE;

    imageops::crop_imm(
        &screen.take_preview(),
        width / 4,
        height / 4,
        width / 2,
        height / 2,
    )
    .to_image()
}

/// A user who only saves. The clipboard belongs to whoever runs the tests.
fn fixture(change: impl FnOnce(&mut AppConfig)) -> Fixture {
    Fixture::with_config(|config| {
        config.behavior.copy_image_after_capture = false;
        change(config);
    })
}

/// Ask for a region, as if the window was open.
fn requested(fixture: &mut Fixture) -> Box<RegionRequest> {
    fixture.desktop.window_shown();
    fixture.desktop.capture_region();

    match fixture.effects().pop() {
        Some(Effect::SelectRegion(request)) => request,
        effect => panic!("expected a region selection, found {effect:?}"),
    }
}

/// Let the worker do the next job, and return what it says.
fn work_off(fixture: &Fixture) -> ProcessedUpload {
    process_job_with_history(
        fixture.jobs.try_recv().unwrap(),
        &Arc::new(UploadProgress::new()),
        JobCallbacks {
            refuges: &[],
            persist_history: |_: &mut HistoryEntry, _: Option<&HistoryEntry>| None,
            capture_complete: || {},
            file_ready: |_, _| {},
        },
    )
    .unwrap()
}

fn written(upload: &ProcessedUpload) -> RgbaImage {
    image::open(&upload.entry.local_path).unwrap().into_rgba8()
}

/// Choose `region` of a display and let the worker write the file.
fn saved(
    screen: CapturedScreen,
    region: [f32; 4],
    change: impl FnOnce(&mut AppConfig),
) -> (Fixture, ProcessedUpload) {
    let mut fixture = fixture(change);
    let request = requested(&mut fixture);

    fixture.choose(&request, screen, region);
    let upload = work_off(&fixture);

    (fixture, upload)
}

#[test]
fn the_file_is_the_frozen_region() {
    let mut fixture = fixture(|_| {});

    // The desktop changes with every selection, and the worker comes to both files only later.
    for mark in [1, 2] {
        let request = requested(&mut fixture);

        fixture.choose(&request, display(mark, (0, 0)), MIDDLE);
        fixture.desktop.state.work = Work::Idle;
    }

    for mark in [1, 2] {
        let upload = work_off(&fixture);

        assert_eq!(upload.capture_warnings, Vec::<String>::new());
        assert!(
            written(&upload) == middle(display(mark, (0, 0))),
            "the desktop number {mark}"
        );
    }
}

#[test]
fn a_file_has_the_name_of_the_window_that_was_chosen() {
    for (mode, region, name) in [
        (CaptureNameMode::ActiveWindow, MIDDLE, "Notes.png"),
        (
            CaptureNameMode::ActiveWindow,
            [0.0, 0.0, 0.5, 0.5],
            "capture.png",
        ),
        (CaptureNameMode::Random, MIDDLE, "capture.png"),
    ] {
        let screen = display(1, (0, 0)).with_window("Notes", MIDDLE);
        let (_fixture, upload) = saved(screen, region, |config| config.capture_naming.mode = mode);

        assert_eq!(upload.entry.filename, name);
        assert!(upload.entry.local_path.ends_with(name));
    }
}

#[test]
fn an_sdr_screenshot_of_an_hdr_display_is_a_picture_without_a_remark() {
    for region in [MIDDLE, [0.0, 0.0, 1.0, 1.0]] {
        let (_fixture, upload) = saved(hdr_display((0, 0)), region, |config| {
            config.behavior.force_sdr_captures = true;
        });

        assert_eq!(upload.entry.filename, "capture.png");
        assert_eq!(upload.capture_warnings, Vec::<String>::new());

        // The bright column is not in the middle, so nothing there had to become darker.
        if region == MIDDLE {
            assert!(written(&upload) == middle(hdr_display((0, 0))));
        }
    }
}

/// Only the encoder of Windows writes HDR files.
#[cfg(not(windows))]
#[test]
fn a_region_that_could_not_be_saved_with_its_light_says_so() {
    let (mut fixture, upload) = saved(hdr_display((0, 0)), [0.5, 0.0, 0.5, 1.0], |_| {});
    let remark = "The screenshot was saved without HDR: ShareR only writes HDR files on Windows";

    assert_eq!(upload.entry.filename, "capture.png");
    assert_eq!(upload.capture_warnings, [remark]);
    assert_eq!(written(&upload).dimensions(), (32, 48));

    fixture.finish_job(upload);
    let outcome = &fixture.desktop.state.latest.outcome;

    assert_eq!(outcome.headline, SAVED);
    assert_eq!(outcome.tone, Tone::Caution);
    assert!(outcome.detail.contains(remark), "{}", outcome.detail);
}

#[test]
fn a_whole_screen_without_its_light_is_saved_and_says_so() {
    let mut fixture = fixture(|_| {});
    let remark = "The screenshot was saved without HDR: the file could not be written";
    let picture = sharer::upload::UploadPayload::from_bytes(
        vec![1],
        "capture.png".to_owned(),
        "image/png".to_owned(),
    );

    fixture.desktop.window_shown();
    fixture.desktop.capture_screen();
    let Some(Effect::CaptureScreen(capture)) = fixture.effects().pop() else {
        panic!("a capture needs the screen");
    };

    fixture
        .desktop
        .screen_captured(*capture, Ok((picture, Some(remark.to_owned()))));
    let upload = work_off(&fixture);

    assert_eq!(upload.capture_warnings, [remark]);
    fixture.finish_job(upload);
    let outcome = &fixture.desktop.state.latest.outcome;

    assert_eq!(outcome.headline, SAVED);
    assert_eq!(outcome.tone, Tone::Caution);
    assert!(outcome.detail.contains(remark), "{}", outcome.detail);
}

/// Its picture is only for the window. A display that has gone away is another matter.
#[test]
fn a_recording_begins_without_its_picture() {
    let mut request = requested(&mut fixture(|_| {}));
    let choose = |request: &RegionRequest| {
        request.choose(
            &display(1, (0, 0)),
            NormalizedRegion::new(MIDDLE),
            "capture",
            Some(Err(anyhow::anyhow!("no memory for the picture"))),
        )
    };

    assert!(choose(&request).is_err());
    request.purpose = SelectionPurpose::Recording;
    let choice = choose(&request).unwrap();

    assert!(matches!(choice.target, RegionTarget::Recording(_)));
    assert!(choice.landing.is_none());
}

#[test]
fn the_overlays_get_no_light() {
    let mut fixture = Fixture::new();
    let mut request = requested(&mut fixture);

    for (purpose, is_kept) in [
        (SelectionPurpose::Screenshot, true),
        (SelectionPurpose::Recording, false),
    ] {
        request.purpose = purpose;
        let screens = vec![display(1, (0, 0)), hdr_display((64, 0))];
        let mut sources = request.prepare(screens, "capture".to_owned());
        let lights = sources.lights.iter().map(Option::is_some);

        assert!(lights.eq([false, is_kept]), "{purpose:?}");
        assert_eq!(sources.images.len(), 2);

        for screen in &mut sources.screens {
            assert!(screen.take_light().is_none());
            assert!(screen.take_preview().is_empty());
        }
    }
}

#[cfg(feature = "driver")]
mod selected {
    use futures_util::FutureExt as _;
    use gpui_kit::{DevicePixels, TestAppContext, point, size};
    use sharer::{capture::CaptureColorMode, config::CaptureResolution};

    use super::*;
    use crate::ui::{
        selection::{Destination, Goal},
        words::Ending,
    };

    fn chosen(screen: usize) -> Decision {
        Decision::Chosen {
            screen,
            region: NormalizedRegion::new(MIDDLE),
        }
    }

    /// End a selection on two displays like this, up to the end of the overlays.
    ///
    /// Nothing but the result may still hold the pictures then.
    fn end(
        request: &RegionRequest,
        decision: Decision,
        cx: &mut TestAppContext,
    ) -> Option<Result<CutOut>> {
        let screens = vec![display(1, (0, 0)), hdr_display((64, 100))];
        let RegionSources {
            screens,
            images,
            lights,
            ..
        } = request.prepare(screens, "capture".to_owned());
        let pictures = images.iter().map(Arc::downgrade).collect::<Vec<_>>();
        let goal = Goal {
            purpose: request.purpose,
            resolution: CaptureResolution::Native,
            destination: Destination::Here,
            stop: Ending::Elsewhere("Stop it in ShareR"),
            farewell: None,
        };
        let selection = cx.update(|cx| Selection::new(screens, images, goal, cx));
        let cutting =
            cx.update(|cx| request.cut_out(&selection, decision, lights, Some((-10, 20)), cx));

        // The overlays can be gone before the region is cut out.
        cx.update(|cx| selection.release_pictures(cx));
        cx.run_until_parked();
        let cut_out = cutting.map(|cutting| cutting.now_or_never().unwrap());

        assert!(pictures.iter().all(|picture| picture.upgrade().is_none()));

        cut_out
    }

    #[gpui_kit::test]
    fn the_chosen_display_is_cut(cx: &mut TestAppContext) {
        let request = requested(&mut Fixture::new());

        for (index, corner, expected) in [
            (1, (90, 92), middle(hdr_display((0, 0)))),
            (0, (26, -8), middle(display(1, (0, 0)))),
        ] {
            let CutOut { pixels, landing } = end(&request, chosen(index), cx).unwrap().unwrap();
            let Cut { picture, origin } = landing.unwrap();
            let origin = origin.unwrap();

            assert!(*pixels.picture() == expected, "display {index}");
            assert_eq!(picture.natural, (32, 24));
            assert_eq!(
                origin.origin,
                point(DevicePixels(corner.0), DevicePixels(corner.1))
            );
            assert_eq!(origin.size, size(DevicePixels(32), DevicePixels(24)));
        }
    }

    #[gpui_kit::test]
    fn only_the_light_of_the_chosen_display_is_for_the_file(cx: &mut TestAppContext) {
        let mut request = requested(&mut Fixture::new());

        for (screen, mode, is_hdr) in [
            (1, CaptureColorMode::Automatic, true),
            (1, CaptureColorMode::Sdr, false),
            (0, CaptureColorMode::Automatic, false),
        ] {
            let decision = Decision::Chosen {
                screen,
                // With the bright column of the HDR display.
                region: NormalizedRegion::new([0.5, 0.0, 0.5, 1.0]),
            };

            request.color_mode = mode;
            let CutOut { pixels, .. } = end(&request, decision, cx).unwrap().unwrap();
            let (file, reason) = pixels.encode("capture").unwrap();

            // Without the encoder of Windows, the reason tells that it was needed.
            assert_eq!(
                file.filename == "capture-hdr.jpg" || reason.is_some(),
                is_hdr,
                "display {screen}, {mode:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn only_a_chosen_region_is_cut_out(cx: &mut TestAppContext) {
        let mut request = requested(&mut Fixture::new());

        assert!(end(&request, Decision::Left, cx).is_none());
        assert!(end(&request, Decision::Interrupted, cx).is_none());

        // Nobody sees the picture arrive if there is no window.
        request.restore_window = false;
        let cut_out = end(&request, chosen(0), cx).unwrap().unwrap();

        assert!(cut_out.landing.is_none());

        // A display that is not there costs one capture and nothing else.
        let error = end(&request, chosen(2), cx).unwrap().unwrap_err();

        assert_eq!(error.to_string(), DISPLAY_GONE);
    }

    /// The window shows what is recorded, until there is a file. It may be opened much later.
    #[gpui_kit::test]
    fn a_recording_is_cut_out_with_and_without_a_window(cx: &mut TestAppContext) {
        let mut request = requested(&mut Fixture::new());

        request.purpose = SelectionPurpose::Recording;

        for has_window in [true, false] {
            request.restore_window = has_window;
            let cut_out = end(&request, chosen(0), cx).unwrap().unwrap();

            assert_eq!(cut_out.landing.unwrap().picture.natural, (32, 24));
        }
    }

    /// Otherwise the overlays would stay open, and the window would not come back.
    #[gpui_kit::test]
    fn a_fault_in_the_cut_is_an_answer(cx: &mut TestAppContext) {
        let answer = |work: fn() -> Result<u8>| {
            let task = cx.update(|cx| answered(cx, work));

            cx.run_until_parked();
            task.now_or_never()
                .unwrap()
                .map_err(|error| error.to_string())
        };

        assert_eq!(answer(|| Ok(1)), Ok(1));
        assert_eq!(answer(|| anyhow::bail!("no")), Err("no".to_owned()));
        assert_eq!(
            answer(|| panic!("this is a part of the test")),
            Err(FAULT.to_owned())
        );
    }
}
