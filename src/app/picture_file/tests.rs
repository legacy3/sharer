use std::io::Cursor;

use image::{DynamicImage, ImageEncoder as _, Rgb, RgbImage, Rgba, imageops::FilterType};

use super::*;

const SMALL: Bounds = Bounds {
    width: 200,
    height: 100,
};

fn png(image: RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());

    DynamicImage::ImageRgba8(image)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn picture(bytes: &[u8], bounds: Bounds) -> Picture {
    match decode(bytes, bounds).unwrap() {
        Contents::Picture(picture) => picture,
        Contents::Other { .. } | Contents::TooLarge { .. } => panic!("expected a picture"),
    }
}

/// The size of a picture that is known without decoding it.
fn refused_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match decode(bytes, SMALL).unwrap() {
        Contents::TooLarge { natural, .. } => natural,
        Contents::Other { .. } | Contents::Picture(_) => panic!("expected a refusal"),
    }
}

/// The size that the head of a file with these contents tells.
fn measured(bytes: &[u8]) -> Option<(u32, u32)> {
    head(bytes).map(|head| head.extent)
}

fn head(bytes: &[u8]) -> Option<Head> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("measured");

    std::fs::write(&path, bytes).unwrap();
    measure(&path).unwrap()
}

fn width(image: &RenderImage) -> i32 {
    image.size(0).width.0
}

#[test]
fn every_drawn_size_gets_a_level_that_is_at_most_twice_as_large() {
    let picture = picture(
        &png(RgbaImage::from_pixel(800, 400, Rgba([1, 2, 3, 255]))),
        SMALL,
    );

    assert_eq!(picture.size, (200, 100));
    assert_eq!(picture.natural, (800, 400));
    assert!(!picture.is_complete());
    assert_eq!(width(picture.for_width(1000.0)), 200);
    assert_eq!(width(picture.for_width(200.0)), 200);
    assert_eq!(width(picture.for_width(101.0)), 200);
    assert_eq!(width(picture.for_width(100.0)), 100);
    assert_eq!(width(picture.for_width(50.0)), 50);
    assert_eq!(width(picture.for_width(3.0)), 50);
}

#[test]
fn pixels_and_their_file_make_the_same_picture() {
    // Kept as it is, halved, and interpolated.
    for (width, height) in [(200, 100), (400, 180), (530, 210)] {
        let pixels = RgbaImage::from_fn(width, height, |x, y| {
            let line = if (x + y) % 3 == 0 { 255 } else { 40 };

            Rgba([line, u8::try_from(x % 251).unwrap(), 9, 255])
        });
        let chosen = Picture::from_pixels(&pixels, SMALL);
        let read = picture(&png(pixels), SMALL);

        assert_eq!(chosen.natural, (width, height));
        assert_eq!(chosen.size, read.size);
        assert_eq!(chosen.levels.len(), read.levels.len());
        // The file takes the place of its pixels on the bench, and nobody may see it happen.
        assert!(
            chosen
                .levels
                .iter()
                .zip(&read.levels)
                .all(|(chosen, read)| chosen.as_bytes(0) == read.as_bytes(0))
        );
    }
}

#[test]
fn a_smaller_picture_looks_as_if_the_library_had_made_it() {
    // Hard edges, faint shades and transparency, in lines that no thread has to itself.
    let picture = RgbaImage::from_fn(157, 83, |x, y| {
        let shade = u8::try_from((x * 97 + y * 57) % 256).unwrap();

        Rgba([shade, if x % 7 < 2 { 255 } else { 0 }, 3, 255 - shade / 2])
    });

    for (width, height) in [(156, 83), (105, 55), (80, 42), (11, 6), (1, 1)] {
        let expected = imageops::resize(&picture, width, height, FilterType::CatmullRom);
        let small = shrink(&picture, (width, height));

        assert_eq!(small.dimensions(), (width, height));
        assert!(
            small
                .iter()
                .zip(expected.iter())
                .all(|(channel, expected)| channel.abs_diff(*expected) <= 1),
            "{width} x {height}"
        );
    }
}

#[test]
fn a_region_becomes_a_picture_without_a_copy_of_it() {
    // A quarter of a 4K display, in a quarter of the space that the page has for it.
    let pixels = RgbaImage::from_pixel(1920, 1080, Rgba([10, 20, 30, 255]));
    let bounds = Bounds {
        width: 1280,
        height: 720,
    };
    let result = u64::from(bounds.width * bounds.height) * 4;
    let allocations = allocation_counter::measure(|| {
        assert_eq!(Picture::from_pixels(&pixels, bounds).size, (1280, 720));
    });

    // The levels add a third. A copy of the pixels would add more than twice the result.
    assert!(allocations.bytes_max < result * 2, "{allocations:?}");
}

#[test]
fn a_picture_of_a_display_is_shown_in_srgb() {
    use image::ImageEncoder as _;

    let mut bytes = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();

    encoder.set_icc_profile(profile).unwrap();
    encoder
        .write_image(&[234, 51, 35, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    let picture = picture(&bytes, SMALL);
    // The renderer takes blue first.
    let [blue, green, red, alpha] = picture.levels[0].as_bytes(0).unwrap()[..4] else {
        panic!("a pixel has four numbers");
    };

    assert!(
        red >= 253 && green <= 3 && blue <= 3,
        "{red} {green} {blue}"
    );
    assert_eq!(alpha, 255);
}

#[test]
fn small_and_extremely_narrow_pictures_keep_every_pixel() {
    for (width, height) in [(1, 1), (64, 3), (200, 1), (1, 100)] {
        let picture = picture(&png(RgbaImage::new(width, height)), SMALL);

        assert_eq!(picture.size, (width, height));
        assert!(picture.is_complete());
    }
}

#[test]
fn a_decoder_that_panics_costs_one_picture() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("picture.png");

    std::fs::write(&path, png(RgbaImage::new(2, 2))).unwrap();

    let broken = load_with(&path, |_| panic!("a file that the decoder cannot handle"));

    assert!(broken.is_err());
    assert!(load(&path, SMALL).is_ok());
}

#[test]
fn recordings_show_their_first_frame() {
    let first = [10, 200, 30, 255].repeat(48 * 32);
    let second = [240, 20, 30, 255].repeat(48 * 32);
    let mut encoder = webp_animation::Encoder::new((48, 32)).unwrap();

    encoder.add_frame(&first, 0).unwrap();
    encoder.add_frame(&second, 100).unwrap();
    let recording = encoder.finalize(200).unwrap();
    let picture = picture(&recording, SMALL);

    assert_eq!(picture.format, "WebP");
    assert_eq!(picture.natural, (48, 32));
    // The pixels are blue first, and lossy compression moves them a little.
    let pixel = &picture.for_width(48.0).as_bytes(0).unwrap()[..3];

    assert!(
        pixel[1] > 150 && pixel[2] < 80,
        "unexpected color {pixel:?}"
    );
}

#[test]
fn a_file_with_a_gain_map_is_called_hdr() {
    let mut plain = Vec::new();

    image::codecs::jpeg::JpegEncoder::new(&mut plain)
        .encode_image(&RgbImage::from_pixel(40, 20, Rgb([50, 100, 150])))
        .unwrap();
    let part = b"urn:iso:std:iso:ts:21496:-1\0\0\0\0\0";
    let length = u16::try_from(part.len() + 2).unwrap().to_be_bytes();
    let hdr = [&plain[..2], &[0xff, 0xe2], &length, part, &plain[2..]].concat::<u8>();

    for (bytes, format, is_hdr) in [(plain, "JPEG", false), (hdr, "HDR JPEG", true)] {
        let picture = picture(&bytes, SMALL);
        // The name is no help, so that a renamed file is right as well.
        let head = head(&bytes).unwrap();

        assert_eq!((picture.format, picture.is_hdr()), (format, is_hdr));
        assert_eq!((head.format, head.is_hdr()), (format, is_hdr));
        assert_eq!((head.extent, picture.natural), ((40, 20), (40, 20)));
    }
}

#[test]
fn a_video_shows_the_picture_that_it_brings_along() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("recording.mp4");
    let still = DynamicImage::from(RgbImage::from_pixel(400, 200, Rgb([200, 90, 30])));
    let cover = Cover::new(&still, (3840, 1920), Duration::from_secs(7)).unwrap();
    let video = b"\0\0\0\x18ftypisom and the rest of it";
    let mut file = Cursor::new(video.to_vec());

    std::fs::write(&path, video).unwrap();
    assert!(matches!(
        load(&path, SMALL).unwrap(),
        Contents::Other { .. }
    ));
    assert_eq!(measure(&path).unwrap(), None);

    cover::append(&mut file, video.len() as u64, u64::MAX, &cover).unwrap();
    std::fs::write(&path, file.into_inner()).unwrap();
    let turns = Turns::default();
    let head = measure(&path).unwrap().unwrap();

    assert_eq!((head.extent, head.format), ((3840, 1920), "MP4"));

    for contents in [load(&path, SMALL), load_thumbnail(&path, SMALL, &turns)] {
        let Contents::Picture(picture) = contents.unwrap() else {
            panic!("expected a picture");
        };

        assert_eq!((picture.size, picture.natural), ((200, 100), (3840, 1920)));
        assert_eq!(picture.playtime, Some(Duration::from_secs(7)));
        assert_eq!(picture.format, "MP4");
    }
}

#[test]
fn pictures_are_bounded_on_both_sides_and_keep_their_proportions() {
    let wide = picture(
        &png(RgbaImage::from_pixel(1920, 1080, Rgba([2, 4, 6, 255]))),
        SMALL,
    );
    let pixels = wide.for_width(200.0).as_bytes(0).unwrap();

    assert_eq!(wide.size, (178, 100));
    assert_eq!(wide.natural, (1920, 1080));
    assert_eq!(pixels.len(), 178 * 100 * 4);
    // The renderer expects blue first.
    assert_eq!(pixels[..4], [6, 4, 2, 255]);

    let high = picture(&png(RgbaImage::new(400, 1600)), SMALL);

    assert_eq!(high.size, (25, 100));
    assert_eq!(high.natural, (400, 1600));
}

#[test]
fn the_renderer_takes_over_the_pixels_without_copying_them() {
    let pixels = RgbaImage::from_pixel(4, 3, Rgba([40, 180, 200, 255]));
    let buffer = pixels.as_ptr();
    let image = render_image(pixels);

    assert_eq!(image.as_bytes(0).unwrap().as_ptr(), buffer);
}

#[test]
fn jpeg_orientation_is_applied_to_the_bounded_picture_and_original_dimensions() {
    let image = RgbImage::from_pixel(1600, 200, Rgb([50, 100, 150]));

    for orientation in 1_u8..=8 {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new(&mut bytes);
        // Little-endian TIFF with one Orientation SHORT value; 5..8 swap axes.
        let exif = vec![
            0x49,
            0x49,
            0x2a,
            0,
            8,
            0,
            0,
            0,
            1,
            0,
            0x12,
            1,
            3,
            0,
            1,
            0,
            0,
            0,
            orientation,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];

        encoder.set_exif_metadata(exif).unwrap();
        encoder.encode_image(&image).unwrap();
        let picture = picture(&bytes, SMALL);
        let (natural, size) = if orientation >= 5 {
            ((200, 1600), (13, 100))
        } else {
            ((1600, 200), (200, 25))
        };
        let pixels = picture.for_width(200.0).as_bytes(0).unwrap();

        assert_eq!(picture.format, "JPEG");
        assert_eq!(picture.natural, natural, "EXIF orientation {orientation}");
        assert_eq!(picture.size, size, "EXIF orientation {orientation}");
        assert_eq!(
            measured(&bytes),
            Some(natural),
            "EXIF orientation {orientation}"
        );
        assert_eq!(
            u32::try_from(pixels.len()).unwrap(),
            size.0 * size.1 * 4,
            "EXIF orientation {orientation}"
        );
    }
}

#[test]
fn a_file_without_a_picture_has_no_dimensions() {
    assert_eq!(measured(b"only text"), None);
    assert_eq!(measured(b""), None);
}

#[test]
fn huge_pictures_are_refused_by_their_head_which_still_tells_their_size() {
    let long = include_bytes!("fixtures/oversized-width.png");
    let many_pixels = include_bytes!("fixtures/oversized-pixels.png");
    let deep_pixels = include_bytes!("fixtures/oversized-decoded.png");

    assert_eq!(refused_size(long), Some((32_769, 1)));
    assert_eq!(refused_size(many_pixels), Some((16_384, 8192)));
    assert_eq!(refused_size(deep_pixels), Some((4096, 8192)));
    assert_eq!(measured(long), Some((32_769, 1)));
}

#[test]
fn only_the_head_of_a_large_jpeg_is_read() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("large.jpg");
    let mut plain = Vec::new();

    image::codecs::jpeg::JpegEncoder::new(&mut plain)
        .encode_image(&RgbImage::new(4, 3))
        .unwrap();
    // More comments in front of the size than anybody looks through.
    let comment = [&[0xff, 0xfe, 0xff, 0xff], " ".repeat(0xfffd).as_bytes()].concat();
    let distant = [&plain[..2], &comment.repeat(17), &plain[2..]].concat::<u8>();

    for (bytes, extent) in [(plain, Some((4, 3))), (distant, None)] {
        std::fs::write(&path, bytes).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_SOURCE_BYTES + 1)
            .unwrap();
        let allocations = allocation_counter::measure(|| {
            let head = measure(&path).ok().flatten();

            assert_eq!(head.map(|head| head.extent), extent);
            assert!(matches!(
                load(&path, SMALL),
                Ok(Contents::TooLarge { natural, .. }) if natural == extent
            ));
        });

        assert!(
            allocations.bytes_max < 4 * JPEG_HEAD_BYTES,
            "{allocations:?}"
        );
    }
}

#[test]
fn a_capture_of_an_8k_display_has_a_picture() {
    const EIGHT_K: (u32, u32) = (7680, 4320);

    let capture = RgbaImage::from_pixel(EIGHT_K.0, EIGHT_K.1, Rgba([9, 8, 7, 255]));
    let picture = picture(
        &png(capture),
        Bounds {
            width: 2560,
            height: 1600,
        },
    );

    assert_eq!(picture.natural, EIGHT_K);
    assert_eq!(picture.size, (2560, 1440));
}

#[test]
fn unsupported_and_malformed_files_never_produce_fake_pictures() {
    assert!(matches!(
        decode(b"a plain text artifact", SMALL),
        Ok(Contents::Other { file_bytes: 21 })
    ));
    assert!(decode(b"\x89PNG\r\n\x1a\ntruncated", SMALL).is_err());
    assert!(decode(b"\xff\xd8\xff\xe0truncated", SMALL).is_err());
    assert!(decode(b"RIFF\x10\0\0\0WEBPVP8 truncated", SMALL).is_err());
}

#[test]
fn source_size_missing_files_and_directories_are_handled_without_decoding() {
    let directory = tempfile::tempdir().unwrap();
    let file = tempfile::NamedTempFile::new_in(directory.path()).unwrap();

    file.as_file().set_len(MAX_SOURCE_BYTES + 1).unwrap();
    // Nobody has to read a long video only to say that it is none.
    assert!(matches!(
        load(file.path(), SMALL),
        Ok(Contents::Other { file_bytes }) if file_bytes > MAX_SOURCE_BYTES
    ));

    std::fs::write(file.path(), png(RgbaImage::new(4, 3))).unwrap();
    file.as_file().set_len(MAX_SOURCE_BYTES + 1).unwrap();
    assert!(matches!(
        load(file.path(), SMALL),
        Ok(Contents::TooLarge {
            natural: Some((4, 3)),
            ..
        })
    ));
    assert!(load(&directory.path().join("missing.png"), SMALL).is_err());
    assert!(load(directory.path(), SMALL).is_err());
}

#[cfg(unix)]
#[test]
fn symbolic_links_are_not_followed() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("picture.png");
    let link = directory.path().join("capture.png");

    std::fs::write(&target, png(RgbaImage::new(4, 3))).unwrap();
    symlink(&target, &link).unwrap();
    assert!(matches!(load(&target, SMALL), Ok(Contents::Picture(_))));
    assert!(load(&link, SMALL).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn pipes_are_rejected_without_waiting_for_a_writer() {
    let directory = tempfile::tempdir().unwrap();
    let fifo = directory.path().join("capture-pipe.png");

    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )
    .unwrap();
    assert!(load(&fifo, SMALL).is_err());
}

#[test]
fn a_recorded_gif_shows_its_first_frame() {
    let frame = |color| image::Frame::new(RgbaImage::from_pixel(48, 32, Rgba(color)));
    let mut bytes = Vec::new();

    image::codecs::gif::GifEncoder::new(&mut bytes)
        .encode_frames([frame([250, 10, 20, 255]), frame([10, 250, 20, 255])])
        .unwrap();
    let picture = picture(&bytes, SMALL);

    assert_eq!(measured(&bytes), Some((48, 32)));
    assert_eq!(picture.format, "GIF");
    assert_eq!(picture.natural, (48, 32));
    // The pixels are blue first.
    let pixel = &picture.for_width(48.0).as_bytes(0).unwrap()[..3];

    assert!(pixel[2] > 200 && pixel[1] < 60, "unexpected {pixel:?}");
}

#[test]
fn a_thumbnail_of_a_scrolled_page_shows_its_top() {
    let mut page = RgbaImage::from_pixel(100, 9000, Rgba([0, 0, 0, 255]));

    for pixel in page.enumerate_pixels_mut().filter(|(_, y, _)| *y < 200) {
        *pixel.2 = Rgba([10, 20, 30, 255]);
    }

    let bytes = png(page);

    assert_eq!(measured(&bytes), Some((100, 9000)));
    let turns = Turns::default();
    let Ok(Contents::Picture(thumbnail)) = decode_part(&bytes, SMALL, Part::Top(&turns)) else {
        panic!("a long picture has a thumbnail");
    };

    assert!(thumbnail.is_cut);
    assert!(!thumbnail.is_complete());
    assert_eq!(thumbnail.natural, (100, 9000));
    assert_eq!(thumbnail.size, (50, 100));
    let last = thumbnail.for_width(50.0).as_bytes(0).unwrap();

    assert_eq!(last[last.len() - 4..], [30, 20, 10, 255]);

    let whole = picture(&bytes, SMALL);

    assert!(!whole.is_cut);
    assert_eq!(whole.size.1, 100);
}
