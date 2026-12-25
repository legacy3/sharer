//! The chosen rectangle is exactly what lies under the frame.

use gpui_kit::{Bounds, Pixels, Point, Size, point, px, size};
use image::RgbaImage;
use sharer::capture::{CapturedScreen, NormalizedRegion};

use crate::ui::{
    number::{float, whole},
    selection::aim::{Aim, Grid},
};

const SCALES: [f32; 5] = [1., 1.25, 1.5, 1.75, 2.];
/// Common displays, and one whose window is not a whole number of units.
const DISPLAYS: [(u16, u16); 5] = [
    (1366, 768),
    (1920, 1200),
    (2560, 1440),
    (3440, 1440),
    (3840, 2160),
];

fn grid((width, height): (u16, u16), scale: f32) -> Grid {
    let view = size(px(float(width) / scale), px(float(height) / scale));

    Grid::new((width.into(), height.into()), view)
}

/// Where the platform reports the pointer on a pixel of the display.
fn on_pixel(x: i32, y: i32, scale: f32) -> Point<Pixels> {
    point(px(float(x) / scale), px(float(y) / scale))
}

fn pixels(x: i32, y: i32, width: i32, height: i32) -> Bounds<i32> {
    Bounds::new(point(x, y), size(width, height))
}

/// Drag from one pixel to another one, and ask for the frame.
fn drag(grid: &Grid, scale: f32, from: (i32, i32), to: (i32, i32)) -> Option<Bounds<i32>> {
    let mut aim = Aim::default();

    aim.press(on_pixel(from.0, from.1, scale), grid);
    aim.follow(on_pixel(to.0, to.1, scale), grid);
    aim.frame()
}

/// The rectangle of the desktop that a capture takes for these pixels.
fn captured(screen: &CapturedScreen, grid: &Grid, frame: Bounds<i32>) -> [i32; 4] {
    let region = screen
        .desktop_region(NormalizedRegion::new(grid.shares(frame)))
        .unwrap();

    [
        region.x(),
        region.y(),
        region.width().cast_signed(),
        region.height().cast_signed(),
    ]
}

#[test]
fn every_pixel_is_found_and_drawn_at_every_scale() {
    for display in DISPLAYS {
        for scale in SCALES {
            let grid = grid(display, scale);

            for x in 0..i32::from(display.0) {
                assert_eq!(
                    grid.pixel(on_pixel(x, 0, scale)),
                    point(x, 0),
                    "{display:?} at {scale}"
                );

                let edge = f32::from(grid.area(pixels(x, 0, 1, 1)).left()) * scale;

                assert!((edge - float(x)).abs() < 0.01, "{x} is drawn at {edge}");
            }

            for y in 0..i32::from(display.1) {
                assert_eq!(grid.pixel(on_pixel(0, y, scale)), point(0, y));
            }
        }
    }
}

#[test]
fn the_capture_is_what_lies_under_the_frame() {
    for (display, origin) in DISPLAYS
        .into_iter()
        .zip([(0, 0), (-1920, 120), (2560, -300)])
    {
        let screen = CapturedScreen::from_preview(
            RgbaImage::new(display.0.into(), display.1.into()),
            origin,
        );
        let (width, height) = (i32::from(display.0), i32::from(display.1));

        for scale in SCALES {
            let grid = grid(display, scale);

            for x in 0..width - 9 {
                let y = x % (height - 9);

                for (right, bottom) in [
                    (x + 9, y),
                    (x, y + 9),
                    (width - 1, height - 1),
                    ((x + 57).min(width - 1), (y + 41).min(height - 1)),
                ] {
                    let frame = drag(&grid, scale, (x, y), (right, bottom)).unwrap();

                    assert_eq!(frame, pixels(x, y, right - x + 1, bottom - y + 1));
                    assert_eq!(
                        captured(&screen, &grid, frame),
                        [
                            origin.0 + x,
                            origin.1 + y,
                            frame.size.width,
                            frame.size.height,
                        ],
                    );
                }
            }
        }
    }
}

#[test]
fn a_window_keeps_its_pixels_on_the_way_through_shares() {
    for display in DISPLAYS {
        let grid = grid(display, 1.);

        for x in 0..i32::from(display.0) - 40 {
            let area = pixels(x, x % 300, 40, 33);
            let share = |count: i32, of: u16| float(count) / float(of);
            let shares = [
                share(area.origin.x, display.0),
                share(area.origin.y, display.1),
                share(area.size.width, display.0),
                share(area.size.height, display.1),
            ];

            assert_eq!(grid.pixels(shares), area);
        }
    }
}

#[test]
fn a_frame_is_the_same_in_every_direction() {
    let grid = grid((1920, 1200), 1.5);
    let expected = Some(pixels(100, 50, 301, 201));

    for (from, to, direction) in [
        ((100, 50), (400, 250), point(1, 1)),
        ((400, 250), (100, 50), point(-1, -1)),
        ((400, 50), (100, 250), point(-1, 1)),
        ((100, 250), (400, 50), point(1, -1)),
    ] {
        let mut aim = Aim::default();

        aim.press(on_pixel(from.0, from.1, 1.5), &grid);
        aim.follow(on_pixel(to.0, to.1, 1.5), &grid);

        assert_eq!(aim.frame(), expected);
        assert_eq!(aim.direction(), Some(direction));
    }
}

#[test]
fn a_slipped_click_is_not_a_frame() {
    for scale in SCALES {
        let grid = grid((1920, 1200), scale);
        let slip = whole((4. * scale).floor());
        let to = |x: i32, y: i32| drag(&grid, scale, (100, 100), (100 + x, 100 + y));

        assert_eq!(to(0, 0), None);
        assert_eq!(to(slip, 0), None);
        assert_eq!(to(0, -slip), None);
        assert!(to(slip + 1, 0).is_some());
        assert!(to(-slip, slip).is_some());
    }
}

/// Toolbars, separators, and single lines of text are thin.
#[test]
fn a_line_is_a_frame_as_well() {
    let grid = grid((1920, 1200), 1.);

    for (to, expected) in [
        ((900, 100), pixels(100, 100, 801, 1)),
        ((900, 101), pixels(100, 100, 801, 2)),
        ((100, 700), pixels(100, 100, 1, 601)),
        ((20, 99), pixels(20, 99, 81, 2)),
    ] {
        assert_eq!(drag(&grid, 1., (100, 100), to), Some(expected));
    }
}

/// A hand does not move along a perfect line, and the frame must not blink.
#[test]
fn a_drag_stays_a_drag_while_the_hand_wobbles() {
    let grid = grid((1920, 1200), 1.);
    let mut aim = Aim::default();

    aim.press(on_pixel(100, 100, 1.), &grid);

    for (step, wobble) in [0, 1, 2, 1, 0, -1, -2, 0, 3, 0].into_iter().enumerate() {
        let x = 110 + i32::try_from(step).unwrap() * 20;

        aim.follow(on_pixel(x, 100 + wobble, 1.), &grid);

        let frame = aim.frame().unwrap();

        assert_eq!(frame.size, size(x - 99, wobble.abs() + 1));
        assert!(!aim.is_taken_back(&grid));
    }

    // Back at the start it is still no click, but nothing to capture either.
    aim.follow(on_pixel(102, 101, 1.), &grid);
    assert!(aim.frame().is_some());
    assert!(aim.is_taken_back(&grid));

    // Keys place single pixels, so they mean a small frame.
    aim.step(point(1, 0), &grid);
    assert_eq!(aim.frame(), Some(pixels(100, 100, 4, 2)));
    assert!(!aim.is_taken_back(&grid));
}

#[test]
fn keys_draw_a_frame_without_a_button() {
    let grid = grid((1920, 1200), 1.);
    let mut aim = Aim::default();

    aim.set_corner(&grid);
    assert!(aim.is_begun());
    assert!(!aim.is_pressed());
    assert_eq!(aim.frame(), Some(pixels(960, 600, 1, 1)));
    assert!(aim.is_taken_back(&grid), "one pixel is only a beginning");

    aim.step(point(1, 0), &grid);
    assert_eq!(aim.frame(), Some(pixels(960, 600, 2, 1)));
    assert!(!aim.is_taken_back(&grid));

    // The mouse may go on, and its button does not begin another frame.
    aim.follow(on_pixel(1100, 700, 1.), &grid);
    assert_eq!(aim.frame(), Some(pixels(960, 600, 141, 101)));
    aim.press(on_pixel(1100, 700, 1.), &grid);
    aim.follow(on_pixel(1200, 800, 1.), &grid);
    assert_eq!(aim.frame(), Some(pixels(960, 600, 241, 201)));
    assert!(aim.is_pressed());
}

#[test]
fn a_drag_ends_at_the_edge_of_the_display() {
    let grid = grid((1920, 1200), 2.);

    assert_eq!(
        drag(&grid, 2., (1000, 1000), (5000, 1100)),
        Some(pixels(1000, 1000, 920, 101))
    );
    assert_eq!(
        drag(&grid, 2., (1000, 1000), (-300, -20)),
        Some(pixels(0, 0, 1001, 1001))
    );
}

#[test]
fn arrow_keys_move_single_pixels_until_the_hand_moves() {
    let grid = grid((1920, 1200), 2.);
    let mut aim = Aim::default();

    aim.follow(on_pixel(300, 200, 2.), &grid);
    aim.step(point(1, 0), &grid);
    aim.step(point(0, -10), &grid);
    assert_eq!(aim.point(), Some(point(301, 190)));

    // The mouse shivers, and the pixel stays.
    aim.follow(on_pixel(304, 202, 2.), &grid);
    assert_eq!(aim.point(), Some(point(301, 190)));

    aim.press(on_pixel(304, 202, 2.), &grid);
    aim.step(point(20, 20), &grid);
    assert_eq!(aim.frame(), Some(pixels(301, 190, 21, 21)));

    aim.follow(on_pixel(400, 300, 2.), &grid);
    assert_eq!(aim.frame(), Some(pixels(301, 190, 100, 111)));
}

#[test]
fn arrow_keys_begin_in_the_middle_and_stop_at_the_edge() {
    let grid = grid((1920, 1200), 1.);
    let mut aim = Aim::default();

    aim.step(point(0, 0), &grid);
    assert_eq!(aim.point(), Some(point(960, 600)));

    aim.step(point(-5000, 5000), &grid);
    assert_eq!(aim.point(), Some(point(0, 1199)));
}

#[test]
fn a_carried_frame_keeps_its_size() {
    let grid = grid((1920, 1200), 1.);
    let mut aim = Aim::default();

    aim.press(on_pixel(100, 100, 1.), &grid);
    aim.follow(on_pixel(300, 200, 1.), &grid);
    aim.carry(&grid);
    aim.follow(on_pixel(350, 260, 1.), &grid);
    assert_eq!(aim.frame(), Some(pixels(150, 160, 201, 101)));

    // It stops at the edge, and comes back with the hand.
    aim.follow(on_pixel(-500, 260, 1.), &grid);
    assert_eq!(aim.frame(), Some(pixels(0, 160, 201, 101)));
    aim.follow(on_pixel(350, 260, 1.), &grid);
    aim.step(point(1, 0), &grid);
    assert_eq!(aim.frame(), Some(pixels(151, 160, 201, 101)));

    // The hand draws again from where the corner is now.
    aim.put_down(&grid);
    aim.follow(on_pixel(351, 260, 1.), &grid);
    assert_eq!(aim.frame(), Some(pixels(151, 160, 201, 101)));
    aim.follow(on_pixel(400, 300, 1.), &grid);
    assert_eq!(aim.frame(), Some(pixels(151, 160, 250, 141)));
}

#[test]
fn a_window_of_an_odd_size_still_shows_every_pixel() {
    // Some compositors round the size of a window.
    let grid = Grid::new((2880, 1800), Size::new(px(1646.), px(1029.)));

    for x in 0..2880 {
        let middle = grid.area(pixels(x, 0, 1, 1)).center();

        assert_eq!(grid.pixel(middle).x, x);
        assert_eq!(whole(grid.middle(point(x, 0))[0] * 2880. - 0.5), x);
    }
}
