use image::{Rgba, RgbaImage};

use super::{
    RegionPixels, red_first,
    scrgb::{HalfFloats, Range},
};
use crate::capture::{CaptureColorMode, CapturedScreen, DesktopBounds, Lines, NormalizedRegion};

const ALL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A color that names its place. None of them is so bright that a file would change it.
fn place(x: u32, y: u32) -> [u8; 3] {
    [x * 3, y * 5, 77].map(|color| u8::try_from(color).unwrap())
}

fn linear(color: u8) -> f32 {
    let share = f32::from(color) / 255.0;

    if share <= 0.040_45 {
        share / 12.92
    } else {
        ((share + 0.055) / 1.055).powf(2.4)
    }
}

/// What the overlay does with a picture: blue comes first.
fn shown(picture: RgbaImage) -> Vec<u8> {
    let mut bytes = picture.into_raw();

    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }

    bytes
}

fn cut(mut screen: CapturedScreen, region: [f32; 4], mode: CaptureColorMode) -> RegionPixels {
    let part = screen.part(NormalizedRegion::new(region)).unwrap();
    let light = screen.take_light();

    RegionPixels::cut(part, &shown(screen.take_preview()), light, mode).unwrap()
}

/// An HDR display of 64 x 32 pixels where only the last pixel is brighter than white.
fn hdr_display() -> CapturedScreen {
    CapturedScreen::from_light((64, 32), (-64, 7), 1.0, |x, y| {
        if (x, y) == (63, 31) {
            [5.0; 3]
        } else {
            place(x, y).map(linear)
        }
    })
}

fn sdr_display() -> CapturedScreen {
    let picture = RgbaImage::from_fn(64, 32, |x, y| {
        let [red, green, blue] = place(x, y);

        Rgba([red, green, blue, 255])
    });

    CapturedScreen::from_preview(picture, (300, -20))
}

#[test]
fn a_region_is_cut_from_the_frozen_frame() {
    // Left, top, width and height in pixels.
    for region in [[0, 0, 64, 31], [0, 0, 1, 1], [62, 31, 1, 1], [5, 9, 40, 3]] {
        let share =
            |pixels: u32, all: u8| f32::from(u8::try_from(pixels).unwrap()) / f32::from(all);
        let [left, top, width, height] = region;
        let selected = [
            share(left, 64),
            share(top, 32),
            share(width, 64),
            share(height, 32),
        ];
        let window = "A window of the same size";

        for screen in [
            sdr_display(),
            hdr_display(),
            sdr_display().with_window(window, selected),
            hdr_display().with_window(window, selected),
        ] {
            let pixels = cut(screen, selected, CaptureColorMode::Automatic);

            assert_eq!(pixels.picture().dimensions(), (width, height));

            for (x, y, pixel) in pixels.picture().enumerate_pixels() {
                let [red, green, blue] = place(left + x, top + y);

                assert_eq!(pixel.0, [red, green, blue, 255], "{region:?} at {x}, {y}");
            }
        }
    }
}

#[test]
fn a_picture_with_more_pixels_than_its_display_is_cut_at_the_same_place() {
    let picture = RgbaImage::from_fn(64, 32, |x, y| {
        Rgba([place(x, y)[0], place(x, y)[1], 0, 255])
    });
    let bounds = DesktopBounds {
        x: 10,
        y: 20,
        width: 32,
        height: 16,
    };
    let screen = CapturedScreen::new(picture, None, bounds, Vec::new());
    let pixels = cut(screen, [0.25, 0.5, 0.5, 0.25], CaptureColorMode::Automatic);

    assert_eq!(pixels.picture().dimensions(), (32, 8));
    assert_eq!(pixels.picture().get_pixel(0, 0).0, [48, 80, 0, 255]);
    assert_eq!(pixels.picture().get_pixel(31, 7).0, [141, 115, 0, 255]);
}

#[test]
fn a_part_of_another_display_is_refused() {
    let part = sdr_display().part(NormalizedRegion::new(ALL)).unwrap();
    let mut other = CapturedScreen::from_light((32, 64), (0, 0), 1.0, |_, _| [5.0; 3]);
    let mode = CaptureColorMode::Automatic;

    assert!(RegionPixels::cut(part, &[0; 4 * 64 * 31], None, mode).is_err());
    assert!(RegionPixels::cut(part, &[], other.take_light(), mode).is_err());
}

#[test]
fn ordinary_windows_beside_a_video_stay_exact() {
    // A gray ramp up to white at 200 nits, and beside it a video with 1000 nits.
    let display = || {
        CapturedScreen::from_light((64, 32), (0, 0), 2.5, |x, y| {
            if x < 32 {
                [linear(u8::try_from(y * 8).unwrap()) * 2.5, 2.5, 2.5]
            } else {
                [12.5; 3]
            }
        })
    };
    let overlay = display().take_preview();
    let window = cut(display(), [0.0, 0.0, 0.5, 1.0], CaptureColorMode::Automatic);
    let both = cut(display(), ALL, CaptureColorMode::Automatic);

    for (x, y, pixel) in window.picture().enumerate_pixels() {
        assert_eq!(pixel.0, [u8::try_from(y * 8).unwrap(), 255, 255, 255]);
        assert_eq!(pixel, overlay.get_pixel(x, y));
    }

    assert_eq!(overlay.get_pixel(63, 0).0, [255; 4]);
    // White makes room for the video, and the gray does not.
    assert!(both.picture().get_pixel(0, 0)[1].abs_diff(244) <= 1);
    assert_eq!(both.picture().get_pixel(63, 0).0, [255; 4]);
}

#[test]
fn a_picture_with_gaps_between_its_lines_is_copied_without_them() {
    // Two lines of two pixels with four bytes behind them. The last gap may be missing.
    let bytes = [
        [1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9],
        [7, 8, 9, 7, 10, 11, 12, 255, 9, 9, 9, 9],
    ]
    .concat();
    let lines = |bytes, height| Lines {
        width: 2,
        height,
        bytes,
        stride: 12,
    };
    let picture = red_first(lines(&bytes[..20], 2)).unwrap();

    assert_eq!(
        picture.into_raw(),
        [3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
    );
    assert!(red_first(lines(&bytes[..19], 2)).is_err());
    assert!(red_first(lines(&bytes, 3)).is_err());
}

#[test]
fn light_reaches_the_encoder_bit_for_bit() {
    let pixels = cut(
        hdr_display(),
        [0.5, 0.5, 0.5, 0.5],
        CaptureColorMode::Automatic,
    );
    let light = pixels.light.unwrap().light;
    let source = HalfFloats::from_fn(32, 16, |x, y| {
        if (x, y) == (31, 15) {
            [5.0; 3]
        } else {
            place(x + 32, y + 16).map(linear)
        }
    });

    assert_eq!((light.width, light.height), (32, 16));
    assert!(light.bytes == source.bytes);
    // The rest of the display does not stay in memory.
    assert_eq!(light.bytes.capacity(), 32 * 16 * 8);
}

#[test]
fn a_region_is_hdr_above_80_nits_or_a_darker_white() {
    for (white, light, is_hdr) in [
        (2.5, 0.9, false),
        (2.5, 1.0, false),
        (2.5, 1.1, true),
        // An ordinary window, whose white has 200 nits here.
        (2.5, 2.5, true),
        (2.5, 5.0, true),
        (0.5, 0.5, false),
        (0.5, 0.6, true),
    ] {
        let display =
            || CapturedScreen::from_light((8, 8), (0, 0), white, |_, _| [0.4, light, 0.4]);
        // The light that a brighter region beside it would keep.
        let region = |mode| {
            let light = HalfFloats::from_fn(8, 8, |_, _| [0.4, light, 0.4]);

            RegionPixels::develop(light, Range::from_white(white), mode)
        };

        assert_eq!(
            display().take_light().is_some(),
            is_hdr,
            "{light} of {white}"
        );
        assert_eq!(region(CaptureColorMode::Automatic).light.is_some(), is_hdr);
        assert!(region(CaptureColorMode::Sdr).light.is_none());
    }
}

#[test]
fn a_picture_is_exact_until_something_is_brighter_than_white() {
    // White at 200 nits, and a program that rounds it up by a hair.
    for (brightest, expected) in [(2.5, 255), (2.52, 255), (2.55, 253)] {
        for mode in [CaptureColorMode::Automatic, CaptureColorMode::Sdr] {
            let light = HalfFloats::from_fn(2, 1, |x, _| [[2.5, brightest][x as usize]; 3]);
            let pixels = RegionPixels::develop(light, Range::from_white(2.5), mode);

            assert_eq!(pixels.picture().get_pixel(0, 0)[0], expected, "{brightest}");
            assert_eq!(pixels.picture().get_pixel(1, 0)[0], 255);
        }
    }
}

#[test]
fn a_region_that_hdr_cannot_hold_is_still_saved() {
    let screen = CapturedScreen::from_light((64, 32), (0, 0), 2.5, |x, _| {
        [if x < 2 { 5.0 } else { 0.5 }; 3]
    });
    let region = [0.0, 0.0, 5.0 / 64.0, 5.0 / 32.0];
    let pixels = cut(screen, region, CaptureColorMode::Automatic);
    let picture = pixels.picture().clone();
    let (payload, remark) = pixels.encode("region").unwrap();
    let file = image::load_from_memory(payload.bytes().unwrap()).unwrap();

    assert_eq!(picture.dimensions(), (5, 5));
    assert_eq!(payload.filename, "region.png");
    assert!(file.into_rgba8() == picture);
    assert_eq!(
        remark.unwrap(),
        "The screenshot was saved without HDR: HDR needs between 8 and 8192 pixels on each side"
    );
}

#[test]
fn only_hdr_displays_in_automatic_mode_make_hdr_files() {
    let bright = |mode| {
        let light = HalfFloats::from_fn(17, 9, |_, _| [5.0; 3]);

        RegionPixels::develop(light, Range::from_white(2.5), mode)
    };

    for pixels in [
        RegionPixels::plain(RgbaImage::new(17, 9)),
        bright(CaptureColorMode::Sdr),
    ] {
        let (payload, remark) = pixels.encode("capture").unwrap();
        let file = image::load_from_memory(payload.bytes().unwrap()).unwrap();

        assert_eq!(payload.filename, "capture.png");
        assert_eq!(payload.mime, "image/png");
        assert_eq!((file.width(), file.height()), (17, 9));
        assert_eq!(remark, None);
    }

    let (payload, remark) = bright(CaptureColorMode::Automatic)
        .encode("capture")
        .unwrap();

    if cfg!(windows) {
        assert_eq!(payload.filename, "capture-hdr.jpg");
        assert_eq!(payload.mime, "image/jpeg");
        assert_eq!(remark, None);
    } else {
        assert_eq!(payload.filename, "capture.png");
        assert_eq!(
            remark.unwrap(),
            "The screenshot was saved without HDR: ShareR only writes HDR files on Windows"
        );
    }
}
