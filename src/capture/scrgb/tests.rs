use half::f16;
use image::{Rgb, RgbImage};

use super::{HalfFloats, Range, Rendition, Shoulder, white};
use crate::capture::CropBounds;

const INFINITE: u16 = 0x7c00;
/// What the encoder gets for black.
const BLACK: u16 = 0x13e;

/// The room for a few highlights.
fn gentle(peak: f32) -> Shoulder {
    Shoulder { knee: 0.8, peak }
}

/// A line of gray pixels.
fn gray(shares: &[f32], white: f32) -> HalfFloats {
    line(
        &shares
            .iter()
            .map(|share| [share * white; 3])
            .collect::<Vec<_>>(),
    )
}

fn line(pixels: &[[f32; 3]]) -> HalfFloats {
    let width = u32::try_from(pixels.len()).unwrap();

    HalfFloats::from_fn(width, 1, |x, _| pixels[x as usize])
}

fn reds(rendition: &Rendition, light: &HalfFloats) -> Vec<u8> {
    rendition
        .draw(light.lines())
        .0
        .pixels()
        .map(|pixel| pixel[0])
        .collect()
}

/// The light of a color, without the rounding of the code under test.
fn linear(color: u8) -> f32 {
    let share = f64::from(color) / 255.0;
    let light = if share <= 0.040_45 {
        share / 12.92
    } else {
        ((share + 0.055) / 1.055).powf(2.4)
    };

    num_traits::ToPrimitive::to_f32(&light).unwrap()
}

#[test]
fn ordinary_colors_come_back_exactly() {
    let colors = (0..=u8::MAX).collect::<Vec<_>>();
    let shares = colors.iter().copied().map(linear).collect::<Vec<_>>();

    for white in [1.0, 2.5, 2.5375, 6.0] {
        let light = gray(&shares, white);

        assert_eq!(reds(&Rendition::exact(white), &light), colors, "{white}");
    }
}

#[test]
fn the_shoulder_has_these_colors() {
    let shares = [0.5, 0.8, 0.9, 1.0, 1.25, 1.5, 2.0, 3.0, 5.0, 10.0];

    for white in [1.0, 2.5, 6.0] {
        let light = gray(&shares, white);
        let exact = [188, 231, 243, 255, 255, 255, 255, 255, 255, 255];

        assert_eq!(reds(&Rendition::exact(white), &light), exact);
        assert_eq!(
            reds(&Rendition::with_shoulder(white, gentle(1.0)), &light),
            exact
        );

        // Some of them lie on the edge between two colors.
        for (peak, expected) in [
            (2.0, &[188, 231, 240, 245, 250, 253, 255][..]),
            (5.0, &[188, 231, 240, 244, 248, 251, 253, 254, 255]),
            (10.0, &[188, 231, 239, 244, 248, 250, 252, 254, 254, 255]),
        ] {
            let colors = reds(&Rendition::with_shoulder(white, gentle(peak)), &light);

            assert_eq!(colors[..2], [188, 231]);
            assert_eq!(colors[expected.len() - 1], 255);
            assert!(
                colors
                    .iter()
                    .zip(expected)
                    .all(|(color, expected)| color.abs_diff(*expected) <= 1),
                "{colors:?} for a peak of {peak}"
            );
        }
    }
}

#[test]
fn brighter_light_is_never_darker_in_the_picture() {
    let every = (0..INFINITE).map(|bits| [f16::from_bits(bits).to_f32(); 3]);
    let every = line(&every.collect::<Vec<_>>());

    for knee in [0.8, 0.5, 0.35] {
        for peak in [1.0, 1.04, 2.0, 10.0, 50.0] {
            let rendition = Rendition::with_shoulder(2.5, Shoulder { knee, peak });

            assert!(reds(&rendition, &every).is_sorted());
        }
    }
}

#[test]
fn faint_light_is_not_black() {
    for white in [2.5, 6.0] {
        // 0.02, 0.05 and 0.1 nits.
        let light = line(&[[0.0; 3], [0.000_25; 3], [0.000_625; 3], [0.001_25; 3]]);
        let colors = reds(&Rendition::exact(white), &light);

        assert_eq!(colors[0], 0);
        assert!(!colors[1..].contains(&0), "{colors:?}");
    }
}

#[test]
fn the_hue_of_a_highlight_stays() {
    let (picture, tally) = Rendition::exact(2.0).draw(line(&[[8.0, 4.0, 2.0]]).lines());

    assert_eq!(picture.into_raw(), [255, 188, 137, 255]);
    assert_eq!(tally.brightest().to_bits(), 8.0_f32.to_bits());
}

#[test]
fn odd_numbers_are_black() {
    let odd = [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        -0.0,
    ];
    let mut light = line(&odd.map(|number| [number, 0.5, number]));

    for rendition in [
        Rendition::exact(1.0),
        Rendition::with_shoulder(1.0, gentle(5.0)),
    ] {
        let (picture, tally) = rendition.draw(light.lines());

        assert_eq!(tally.brightest().to_bits(), 0.5_f32.to_bits());
        assert!(picture.pixels().all(|pixel| pixel.0 == [0, 188, 0, 255]));
    }

    light.prepare_for_encoder(1.0);

    for pixel in light.bytes.as_chunks::<8>().0 {
        let [light, black] = [f16::from_f32(0.5), f16::from_bits(BLACK)].map(f16::to_le_bytes);

        assert_eq!(pixel[..6], [black, light, black].concat());
    }
}

#[test]
fn threads_change_nothing() {
    // Neither the lines nor the pixels can be divided into 8 equal parts.
    let light = HalfFloats::from_fn(13, 7, |x, y| {
        [x, y, x * y].map(|number| f32::from(u8::try_from(number).unwrap()) / 20.0)
    });
    let rendition = Rendition::exact(2.5);
    let alone = rendition.draw_on(1, light.lines());

    assert_eq!(
        alone.1.brightest().to_bits(),
        f16::from_f32(3.6).to_f32().to_bits()
    );

    for threads in [2, 8, 200] {
        assert!(
            rendition.draw_on(threads, light.lines()) == alone,
            "{threads}"
        );
    }

    let nothing = HalfFloats::from_fn(0, 5, |_, _| [1.0; 3]);

    assert!(rendition.draw_on(8, nothing.lines()).0.is_empty());
}

#[test]
fn a_part_replaces_the_whole() {
    let mut light = HalfFloats::from_fn(8, 6, |x, y| {
        [x, y, 1].map(|n| {
            if n == 0 {
                0.0
            } else {
                1.0 / f32::from(u8::try_from(n).unwrap())
            }
        })
    });
    let part = HalfFloats::from_fn(4, 3, |x, y| {
        [x + 2, y + 1, 1].map(|n| 1.0 / f32::from(u8::try_from(n).unwrap()))
    });

    light.cut(CropBounds {
        x: 2,
        y: 1,
        width: 4,
        height: 3,
    });

    assert_eq!((light.width, light.height), (4, 3));
    assert_eq!(light.bytes, part.bytes);
    assert_eq!(light.bytes.capacity(), 4 * 3 * 8);
}

#[test]
fn the_lowest_factor_is_the_one_of_the_darkest_light() {
    let mut light =
        HalfFloats::from_fn(2, 1, |x, _| if x == 0 { [2.5, 5.0, 0.0] } else { [0.0; 3] });
    // White at 200 nits. Black has no factor, and neither has the color of brighter light.
    let picture = |blue: u8| {
        RgbImage::from_fn(2, 1, |x, _| {
            Rgb(if x == 0 { [255, 255, blue] } else { [0; 3] })
        })
    };

    light.prepare_for_encoder(2.5);
    assert!((light.lowest_factor(&picture(0)) - 1.0).abs() < 1e-3);
    // The faintest light is a sixteenth of the first color above black.
    assert!((light.lowest_factor(&picture(1)) * 16.0 - 1.0).abs() < 0.01);
    assert!((light.lowest_factor(&picture(2)) * 32.0 - 1.0).abs() < 0.01);
}

#[test]
fn the_encoder_gets_light_as_a_share_of_white() {
    // The expected bits do not come from this code. White has 200 nits.
    let expected = [
        (0, BLACK),
        (0x3c00, 0x3666),
        (0x4100, 0x3c00),
        (0x4500, 0x4000),
        (0x57d0, 0x5240),
        (0x7bff, 0x7666),
    ];
    let every = (0..=u16::MAX)
        .flat_map(|bits| [bits, 0, 0, 0x3c00])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut light = HalfFloats::new(1 << 16, 1, every).unwrap();

    light.prepare_for_encoder(2.5);
    let bits = light
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|pixel| u16::from_le_bytes([pixel[0], pixel[1]]))
        .collect::<Vec<_>>();

    for (before, after) in expected {
        assert_eq!(bits[before], after, "{before:#x}");
    }

    let odd = &bits[usize::from(INFINITE)..];

    assert!(odd.iter().all(|bits| *bits == BLACK));
    assert_eq!(
        bits.iter().map(|bits| u64::from(*bits)).sum::<u64>(),
        473_174_429
    );
    // Alpha is no light.
    assert_eq!(light.bytes[6..8], 0x3c00_u16.to_le_bytes());
}

/// The room that light needs, with white at 200 nits. Every line has 100 pixels of one light.
fn shoulder(shares: &[f32], range: Range) -> Option<Shoulder> {
    let lines = u32::try_from(shares.len()).unwrap();
    let light = HalfFloats::from_fn(100, lines, |_, y| [shares[y as usize] * range.white; 3]);

    Rendition::exact(range.white)
        .draw(light.lines())
        .1
        .shoulder(range)
}

/// Whether two numbers are the same but for the steps in which bright pixels are counted.
fn is_near(number: f32, expected: f32) -> bool {
    (number / expected - 1.0).abs() < 0.02
}

#[test]
fn more_bright_light_gets_more_colors() {
    let range = Range::from_white(2.5);
    // From a page of text with one icon to a sky that fills everything.
    let scenes = [
        [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 5.0],
        [0.1, 0.1, 0.1, 0.2, 0.2, 0.5, 0.5, 0.5, 1.2, 5.0],
        [0.1, 0.1, 0.2, 0.2, 0.5, 0.8, 1.2, 2.0, 3.0, 5.0],
        [1.1, 1.2, 1.3, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0],
    ]
    .map(|scene| shoulder(&scene, range).unwrap());

    assert!(scenes.iter().all(|scene| is_near(scene.peak, 5.0)));
    assert!(scenes.is_sorted_by(|one, next| one.knee >= next.knee));
    assert!(is_near(scenes[0].knee, 0.8));
    assert!(is_near(scenes[3].knee, 0.35));

    // How many colors the light from one to five times white has.
    let colors = scenes.map(|scene| {
        let colors = reds(
            &Rendition::with_shoulder(2.5, scene),
            &gray(&[1.0, 5.0], 2.5),
        );

        colors[1] - colors[0]
    });

    assert!((10..13).contains(&colors[0]), "{colors:?}");
    assert!((25..40).contains(&colors[3]), "{colors:?}");
}

#[test]
fn a_page_beside_a_bright_picture_stays_white() {
    let half = [1.0, 1.0, 1.0, 1.0, 1.0, 5.0, 5.0, 5.0, 5.0, 5.0];

    assert!(is_near(
        shoulder(&half, Range::from_white(2.5)).unwrap().knee,
        0.8
    ));
}

#[test]
fn a_spark_takes_no_colors_from_the_picture() {
    // One of 10,000 pixels has 50 times the light of white.
    let scene = |usual: f32| {
        let light = HalfFloats::from_fn(100, 100, |x, y| {
            [if (x, y) == (3, 7) { 125.0 } else { usual }; 3]
        });

        Rendition::exact(2.5).draw(light.lines()).1
    };
    let range = Range::from_white(2.5);

    assert!(is_near(scene(7.5).shoulder(range).unwrap().peak, 3.0));
    assert_eq!(scene(1.0).shoulder(range), None);
    // The light is still there, and it makes the file one with HDR.
    assert_eq!(scene(1.0).brightest().to_bits(), 125.0_f32.to_bits());
}

#[test]
fn light_that_the_display_cannot_show_does_not_count() {
    let sky = [1.5, 2.0, 3.0, 20.0];

    // White at 200 nits, on a display that ends at 1000.
    for (brightest_nits, peak) in [(1000.0, 5.0), (0.0, 20.0), (120.0, 20.0), (f32::NAN, 20.0)] {
        let range = Range::reported(Some(2500), brightest_nits);

        assert!(is_near(shoulder(&sky, range).unwrap().peak, peak));
    }
}

#[test]
fn white_follows_windows() {
    let levels = [
        Some(1000),
        Some(2500),
        Some(6000),
        None,
        Some(0),
        Some(u32::MAX),
    ];

    assert_eq!(
        levels.map(|level| (white(level) * 80.0).round().to_bits()),
        [80.0_f32, 200.0, 480.0, 203.0, 203.0, 10_000.0].map(f32::to_bits)
    );
}

#[test]
fn a_buffer_of_another_size_is_no_picture() {
    assert!(HalfFloats::new(2, 2, vec![0; 32]).is_ok());
    assert!(HalfFloats::new(2, 2, vec![0; 31]).is_err());
}
