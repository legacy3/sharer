use half::f16;
use num_traits::ToPrimitive as _;
use ultrahdr::{CompressedImage, Decoder, sys};

use crate::{
    capture::{
        CaptureColorMode,
        frozen::RegionPixels,
        scrgb::{HalfFloats, Range},
    },
    upload::UploadPayload,
};

/// White of ordinary windows at 200 nits, in shares of 80.
const WHITE: f32 = 2.5;

/// An Ultra HDR file of columns with these shares of 80 nits, which is white.
fn file(width: u32, height: u32, value: impl Fn(u32) -> f32) -> Vec<u8> {
    let light = HalfFloats::from_fn(width, height, |x, _| [value(x); 3]);

    encode_from(light, 1.0)
}

fn encode_from(light: HalfFloats, white: f32) -> Vec<u8> {
    encode_with(light, Range::from_white(white))
}

/// The file of a region that needs HDR.
fn encode_with(light: HalfFloats, range: Range) -> Vec<u8> {
    let pixels = RegionPixels::develop(light, range, CaptureColorMode::Automatic);
    let (file, remark) = pixels.encode("region").unwrap();

    assert_eq!((file.filename.as_str(), remark), ("region-hdr.jpg", None));
    file.bytes().unwrap().to_vec()
}

fn compressed_image(encoded: &mut [u8]) -> CompressedImage<'_> {
    CompressedImage::from_bytes(
        encoded,
        sys::uhdr_color_gamut::UHDR_CG_UNSPECIFIED,
        sys::uhdr_color_transfer::UHDR_CT_UNSPECIFIED,
        sys::uhdr_color_range::UHDR_CR_UNSPECIFIED,
    )
}

/// What a display shows that can be brighter than all of the file, in shares of its white.
///
/// The pixels lie line by line.
fn shares(encoded: &mut [u8]) -> Vec<[f32; 3]> {
    shares_on(encoded, f32::MAX)
}

/// The same on a display whose brightest light is `boost` times its white.
fn shares_on(encoded: &mut [u8], boost: f32) -> Vec<[f32; 3]> {
    let mut compressed = compressed_image(encoded);
    let mut decoder = Decoder::new().unwrap();

    decoder.set_image(&mut compressed).unwrap();
    decoder.set_out_max_display_boost(boost).unwrap();
    let view = decoder
        .decode_packed_view(
            sys::uhdr_img_fmt::UHDR_IMG_FMT_64bppRGBAHalfFloat,
            sys::uhdr_color_transfer::UHDR_CT_LINEAR,
        )
        .unwrap();

    (0..view.height() as usize)
        .flat_map(|y| view.row(y).unwrap().as_chunks::<8>().0)
        .map(|&[r0, r1, g0, g1, b0, b1, _, _]| {
            [[r0, r1], [g0, g1], [b0, b1]].map(|half| f16::from_le_bytes(half).to_f32())
        })
        .collect()
}

/// What somebody without HDR sees.
fn colors(encoded: &mut [u8]) -> Vec<[u8; 3]> {
    let mut compressed = compressed_image(encoded);
    let mut decoder = Decoder::new().unwrap();

    decoder.set_image(&mut compressed).unwrap();
    decoder.set_out_max_display_boost(1.0).unwrap();
    let view = decoder
        .decode_packed_view(
            sys::uhdr_img_fmt::UHDR_IMG_FMT_32bppRGBA8888,
            sys::uhdr_color_transfer::UHDR_CT_SRGB,
        )
        .unwrap();

    (0..view.height() as usize)
        .flat_map(|y| view.row(y).unwrap().as_chunks::<4>().0)
        .map(|&[red, green, blue, _]| [red, green, blue])
        .collect()
}

/// Size and share of colors of every JPEG in a file.
fn frames(bytes: &[u8]) -> Vec<((u16, u16), [u8; 3])> {
    bytes
        .windows(19)
        .filter(|window| window[..5] == [0xff, 0xc0, 0x00, 0x11, 0x08])
        .map(|window| {
            let size = (
                u16::from_be_bytes([window[7], window[8]]),
                u16::from_be_bytes([window[5], window[6]]),
            );

            (size, [window[11], window[14], window[17]])
        })
        .collect()
}

/// What a decoder multiplies the numbers of every JPEG with. The more, the coarser.
fn steps(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .windows(5 + 64)
        .filter(|window| window[..4] == [0xff, 0xdb, 0x00, 0x43])
        .map(|window| &window[5..])
        .collect()
}

#[test]
fn light_and_color_come_back() {
    // Gray, white, and three highlights with up to 2000 nits.
    let columns = [
        [0.2; 3],
        [1.0; 3],
        [10.0, 5.0, 2.0],
        [1.0, 5.0, 0.4],
        [5.0; 3],
    ];
    let light = HalfFloats::from_fn(80, 16, |x, _| {
        columns[x as usize / 16].map(|share| share * WHITE)
    });
    let mut encoded = encode_from(light, WHITE);
    let row = &shares(&mut encoded)[8 * 80..][..80];

    for (index, column) in columns.iter().enumerate() {
        let seen = row[index * 16 + 8];

        for (share, expected) in seen.iter().zip(column) {
            assert!(
                (share / expected - 1.0).abs() < 0.03,
                "{expected} of white in column {index} became {share}"
            );
        }
    }

    let mut compressed = compressed_image(&mut encoded);
    let mut decoder = Decoder::new().unwrap();

    decoder.set_image(&mut compressed).unwrap();
    let peak = decoder
        .gainmap_metadata()
        .unwrap()
        .unwrap()
        .target_display_peak_nits();

    // Ten times white, and the encoder calls white 203 nits.
    assert!((peak / 2030.0 - 1.0).abs() < 0.02, "the peak is {peak}");
}

#[test]
fn dark_colors_come_back() {
    /// The channels of this place in nits, with some grain.
    fn faint(x: u32, y: u32) -> [f32; 3] {
        let grain = 0.8 + 0.1 * f32::from(u8::try_from((x * 7 + y * 5) % 5).unwrap());

        [0.3, 0.2, 0.1].map(|nits| nits * grain)
    }

    // The brighter white is, the fewer colors are left for dark light. Windows ends at 480 nits.
    for white in [1.0, WHITE, 6.0] {
        let light = HalfFloats::from_fn(64, 64, |x, y| {
            // A lamp, which is what makes the file one with HDR.
            if x < 8 && y < 8 {
                [12.5; 3]
            } else {
                faint(x, y).map(|nits| nits / 80.0)
            }
        });
        let seen = shares(&mut encode_from(light, white));
        let mut off = Vec::new();

        for y in 0..64 {
            // The lamp shines a little into the blocks beside it.
            for x in 16..64 {
                let expected = faint(x, y).map(|nits| nits / 80.0 / white);
                let channels = seen[(y * 64 + x) as usize].iter().zip(expected);

                off.extend(channels.map(|(share, expected)| (share / expected - 1.0).abs()));
            }
        }

        off.sort_by(f32::total_cmp);
        let usual = off[off.len() / 2];
        let most = off[off.len() * 95 / 100];

        assert!(
            usual < 0.02 && most < 0.1,
            "with white at {white}, light is off by {usual}, and by {most} in places"
        );
    }
}

#[test]
fn a_dark_color_keeps_its_weak_channels() {
    // Shares of the darkest gray that is not black.
    const COLORS: [[f32; 3]; 5] = [
        [3.0, 2.0, 1.0],
        [2.0, 2.0, 1.0],
        [1.0, 3.0, 1.0],
        [1.0, 4.0, 4.0],
        [1.0, 1.0, 1.0],
    ];

    for white in [1.0, WHITE, 6.0] {
        let light = HalfFloats::from_fn(96, 16, |x, _| {
            COLORS.get(x as usize / 16).map_or([12.5; 3], |color| {
                color.map(|share| share * white / 255.0 / 12.92)
            })
        });
        let seen = colors(&mut encode_from(light, white));

        for (index, color) in COLORS.iter().enumerate() {
            // Most viewers round to 8 bits. Nothing brings back the light of a channel that is 0 then.
            let seen = seen[8 * 96 + index * 16 + 8];

            assert!(
                !seen.contains(&0),
                "with white at {white}, {color:?} became {seen:?}"
            );
        }
    }
}

#[test]
fn both_pictures_have_every_pixel_in_the_best_quality() {
    let mut encoded = file(32, 16, |x| if x % 2 == 0 { 0.0 } else { 2.0 });

    assert_eq!(frames(&encoded), [((32, 16), [0x11; 3]); 2]);
    assert_eq!(steps(&encoded).len(), 4);
    assert!(steps(&encoded).concat().iter().all(|step| *step == 1));

    let contrast = colors(&mut encoded)[8 * 32..][..32]
        .windows(2)
        .map(|pair| pair[1][0].abs_diff(pair[0][0]))
        .min()
        .unwrap();

    assert!(contrast > 180, "minimum one-pixel contrast was {contrast}");
}

#[test]
fn ultra_hdr_contains_only_structural_metadata() {
    let encoded = file(16, 16, |_| 5.0);

    assert!(!encoded.windows(6).any(|window| window == b"Exif\0\0"));
    assert!(encoded.windows(3).any(|window| window == b"xmp"));
    // The colors are those of sRGB, and the file says so.
    assert!(encoded.windows(12).any(|window| window == b"ICC_PROFILE\0"));
    assert!(
        !encoded
            .windows("private-window-title".len())
            .any(|window| window == b"private-window-title")
    );
}

#[test]
fn a_file_can_be_uploaded_by_somebody_who_removes_metadata() {
    let encoded = file(16, 16, |_| 5.0);
    let mut payload =
        UploadPayload::from_bytes(encoded.clone(), "hdr.jpg".into(), "image/jpeg".into());

    payload.remove_exif().unwrap();
    assert!(payload.bytes().unwrap() == encoded, "the file has changed");
}

#[test]
fn a_dark_display_makes_a_readable_file() {
    // White at 80 nits, and the brightest light at 160.
    let mut encoded = file(16, 16, |x| if x < 8 { 1.0 } else { 2.0 });
    let highlight = shares(&mut encoded)[8 * 16 + 15][0];

    assert!(
        (highlight - 2.0).abs() < 0.1,
        "twice white became {highlight}"
    );
}

#[test]
fn a_file_is_as_bright_as_the_desktop_that_shows_it() {
    // Gray and white of a window, and a highlight of 1000 nits, on a display that ends there.
    for white_nits in [100.0, 160.0, 200.0, 280.0, 480.0] {
        let columns = [0.216 * white_nits, white_nits, 1000.0];
        let light = HalfFloats::from_fn(96, 16, |x, _| [columns[x as usize / 32] / 80.0; 3]);
        let mut encoded = encode_from(light, white_nits / 80.0);
        let seen = shares_on(&mut encoded, 1000.0 / white_nits);

        for (index, nits) in columns.iter().enumerate() {
            let [seen, ..] = seen[8 * 96 + index * 32 + 16].map(|share| share * white_nits);

            assert!(
                (seen / nits - 1.0).abs() < 0.03,
                "with white at {white_nits}, {nits} nits became {seen}"
            );
        }
    }
}

#[test]
fn a_spark_does_not_dim_the_sky() {
    /// A display that ends at 1000 nits, with white at 200.
    const BOOST: f32 = 5.0;

    let columns = [3.0_f32, 2.0, 1.0, 0.25];
    let scene = |sparks: u32| {
        HalfFloats::from_fn(160, 100, |x, y| {
            let light = columns[x as usize / 40] * WHITE;

            [if y == 50 && x < sparks { 125.0 } else { light }; 3]
        })
    };
    let known = Range::reported(Some(2500), 1000.0);

    // One spark can be ignored. More of them count, unless the display says that it cannot show them.
    for (sparks, range) in [(0, known), (1, Range::from_white(WHITE)), (40, known)] {
        let seen = shares_on(&mut encode_with(scene(sparks), range), BOOST);

        for (index, expected) in columns.iter().enumerate() {
            let [share, ..] = seen[10 * 160 + index * 40 + 20];

            assert!(
                (share / expected - 1.0).abs() < 0.03,
                "with {sparks} sparks, {expected} of white became {share}"
            );
        }

        // A display without an end shows them.
        if sparks > 1 {
            let [spark, ..] = shares(&mut encode_with(scene(sparks), range))[50 * 160 + 20];

            assert!(spark > 20.0, "a spark became {spark}");
        }
    }
}

#[test]
fn a_smooth_sky_above_a_dark_ground_keeps_its_steps() {
    const WIDTH: u32 = 320;
    const HORIZON: u32 = 120;

    let number = |integer: u32| integer.to_f32().unwrap();
    let scene = |x: u32, y: u32| {
        let warmth = number(y) / number(HORIZON);
        let height = warmth.mul_add(0.8, number(x) / 1600.0);
        let light = 1.2 * WHITE * 3.75_f32.powf(height);

        if y < HORIZON {
            [0.55, 0.75, 1.0].map(|share| light * warmth.mul_add(0.9 - share, share))
        } else {
            // The rounding of the picture makes these colors far too bright.
            let grain = number((x * 73 + y * 193) % 97) / 97.0;

            [0.02, 0.012, 0.006].map(|share| share * grain)
        }
    };
    let light = HalfFloats::from_fn(WIDTH, HORIZON + 40, scene);
    let seen = shares(&mut encode_with(light, Range::from_white(WHITE)));
    let errors = (0..HORIZON).flat_map(|y| {
        let line = &seen[(y * WIDTH) as usize..][..WIDTH as usize];

        (0..WIDTH).zip(line).map(move |(x, seen)| {
            // Green carries most of what somebody sees.
            let [_, expected, _] = scene(x, y).map(|light| light / WHITE);

            (seen[1] / expected - 1.0).abs()
        })
    });
    let mean = errors.sum::<f32>() / number(WIDTH * HORIZON);

    assert!(mean < 0.006, "the sky is off by {mean} in the mean");
}

#[test]
fn an_sdr_viewer_sees_ordinary_windows() {
    // A gray window with the color 128, and beside it 1000 nits.
    let gray = 0.215_86 * WHITE;
    let light = HalfFloats::from_fn(32, 16, |x, _| [if x < 16 { gray } else { 12.5 }; 3]);
    let [color, ..] = colors(&mut encode_from(light, WHITE))[8 * 32 + 4];

    assert!(color.abs_diff(128) <= 2, "the window has the color {color}");
}
