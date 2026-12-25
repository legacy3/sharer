//! Nothing hides a pixel that can be captured, and nothing hides anything else.

use gpui_kit::{Bounds, Pixels, Point, Size, point, px, size};

use crate::ui::{
    number::float,
    selection::layout::{
        Side, dock_of_loupe, flag_of_drag, flag_of_window, loupe_area, side_of_loupe,
    },
    widgets::{loupe::Measures, paint::rect},
};

/// The line around a frame. The real places are worked out from its outer edge.
const LINE: Pixels = px(2.);

fn extent() -> Size<Pixels> {
    Measures::new(1.).size()
}

fn screen() -> Bounds<Pixels> {
    rect(px(0.), px(0.), px(1280.), px(800.))
}

fn area(x: i32, y: i32, width: i32, height: i32) -> Bounds<Pixels> {
    rect(
        px(float(x)),
        px(float(y)),
        px(float(width)),
        px(float(height)),
    )
}

/// Every drag between points that are spread over the display.
fn drags() -> impl Iterator<Item = (Bounds<Pixels>, Point<Pixels>, Point<i32>)> {
    let spread = || {
        (0..=16).flat_map(|x| (0..=10).map(move |y| point(px(float(x * 80)), px(float(y * 80)))))
    };

    spread().flat_map(move |anchor| {
        spread()
            .filter(move |hand| anchor.x != hand.x && anchor.y != hand.y)
            .map(move |hand| {
                let frame = Bounds::from_corners(anchor.min(&hand), anchor.max(&hand));
                let sign = |from: Pixels, to: Pixels| if to < from { -1 } else { 1 };

                (
                    frame,
                    hand,
                    point(sign(anchor.x, hand.x), sign(anchor.y, hand.y)),
                )
            })
    })
}

#[test]
fn the_size_of_a_drag_stays_outside_of_the_frame() {
    for flag in [size(px(96.), px(25.)), size(px(260.), px(25.))] {
        for (frame, _, direction) in drags() {
            let placed = flag_of_drag(frame.dilate(LINE), direction, flag, screen());
            let beside = flag.width + px(16.);
            let above = flag.height + LINE;
            let is_full = frame.top() < above
                && screen().bottom() - frame.bottom() < above
                && frame.left() < beside
                && screen().right() - frame.right() < beside;

            assert!(
                // The lower and the right edge are not part of an area.
                placed.area.is_contained_within(&screen().dilate(px(1.))),
                "{placed:?} for {frame:?}"
            );
            assert!(
                is_full || !placed.area.intersects(&frame),
                "{placed:?} covers {frame:?}"
            );
        }
    }
}

/// Then the size lies on the picture, with the same distance to both edges.
#[test]
fn the_size_of_the_whole_display_stands_in_its_corner() {
    let flag = size(px(96.), px(25.));
    let whole = screen().dilate(LINE);

    for (direction, corner) in [
        (point(1, 1), point(px(8.), px(8.))),
        (point(-1, 1), point(px(1176.), px(8.))),
        (point(1, -1), point(px(8.), px(767.))),
        (point(-1, -1), point(px(1176.), px(767.))),
    ] {
        let placed = flag_of_drag(whole, direction, flag, screen());

        assert_eq!((placed.side, placed.area.origin), (Side::Loose, corner));
    }

    let offered = flag_of_window(whole, flag, screen(), None, None);

    assert_eq!(offered.side, Side::Loose);
    assert_eq!(offered.area.origin, point(px(8.), px(767.)));

    // It makes room for the pointer and its loupe.
    let corner = Some(point(px(0.), px(799.)));
    let offered = flag_of_window(whole, flag, screen(), corner, None);

    assert_eq!(offered.area.right(), px(1272.));
}

#[test]
fn the_size_stands_still_while_the_hand_draws() {
    let flag = size(px(96.), px(25.));
    let place = |right: i32, bottom: i32| {
        flag_of_drag(
            area(300, 200, right - 300, bottom - 200),
            point(1, 1),
            flag,
            screen(),
        )
    };
    let first = place(320, 210);

    assert_eq!(first.side, Side::Above);
    assert_eq!(first, place(900, 700));
    assert_eq!(first, place(1270, 790));
}

/// A frame reaches beyond the display with its line, and its size ends where the display ends.
#[test]
fn the_size_ends_in_line_with_a_frame_at_the_edge() {
    let flag = size(px(96.), px(25.));
    let place = |frame: Bounds<Pixels>, direction: Point<i32>| {
        flag_of_drag(frame.dilate(LINE), direction, flag, screen())
    };
    let left = place(area(0, 200, 400, 300), point(1, 1));
    let right = place(area(880, 200, 400, 300), point(-1, 1));

    assert_eq!((left.side, left.area.left()), (Side::Above, px(0.)));
    assert_eq!((right.side, right.area.right()), (Side::Above, px(1280.)));
}

#[test]
fn the_loupe_stays_outside_of_the_frame() {
    for (frame, hand, direction) in drags() {
        let side = side_of_loupe(hand, point(1, 1), Some(direction), extent(), screen(), None);
        let loupe = loupe_area(hand, side, extent());
        let has_room = [direction.x, -direction.x].into_iter().any(|x| {
            [direction.y, -direction.y].into_iter().any(|y| {
                (x, y) != (-direction.x, -direction.y)
                    && loupe_area(hand, point(x, y), extent()).is_contained_within(&screen())
            })
        });

        if has_room {
            assert!(!loupe.intersects(&frame), "{loupe:?} covers {frame:?}");
        } else if let Some(dock) = dock_of_loupe(hand, frame, extent(), screen(), None) {
            assert!(!dock.intersects(&frame), "{dock:?} covers {frame:?}");
            assert!(dock.is_contained_within(&screen()), "{hand:?}");
        } else {
            // Only a frame that fills most of the display leaves no place at all.
            assert!(
                frame.size.width > px(980.) && frame.size.height > px(380.),
                "{frame:?} has room beside it"
            );
        }

        assert!(loupe.is_contained_within(&screen()), "{hand:?}");
    }
}

/// The size stands at the frame too, and then the nearest place may already be taken.
#[test]
fn the_loupe_finds_a_place_beside_the_frame_and_its_size() {
    for flag in [size(px(96.), px(25.)), size(px(260.), px(25.))] {
        for (frame, hand, direction) in drags() {
            let flag = flag_of_drag(frame.dilate(LINE), direction, flag, screen()).area;

            if let Some(dock) = dock_of_loupe(hand, frame, extent(), screen(), Some(flag)) {
                assert!(!dock.intersects(&frame), "{dock:?} covers {frame:?}");
                assert!(!dock.intersects(&flag), "{dock:?} covers {flag:?}");
                assert!(dock.is_contained_within(&screen()), "{dock:?}");
            } else {
                // Beside it, or above and below it, where the size may stand as well.
                assert!(
                    frame.size.width > px(980.) && frame.size.height > px(320.),
                    "{frame:?} has room beside it"
                );
            }
        }
    }

    // A small frame at an edge, with a size that is much wider than itself.
    let small = area(19, 159, 45, 96);
    let wide = area(0, 257, 184, 25);
    let dock = dock_of_loupe(small.origin, small, extent(), screen(), Some(wide));

    assert!(dock.is_some_and(|dock| !dock.intersects(&small) && !dock.intersects(&wide)));
}

#[test]
fn the_loupe_keeps_its_side_as_long_as_it_can() {
    let side = |x: i32, y: i32, current: Point<i32>| {
        side_of_loupe(
            point(px(float(x)), px(float(y))),
            current,
            None,
            extent(),
            screen(),
            None,
        )
    };
    let edge = side(1200, 400, point(1, 1));

    assert_eq!(side(600, 400, point(1, 1)), point(1, 1));
    assert_eq!(edge, point(-1, 1));
    // It does not jump back as soon as there is room again, but a little later.
    assert_eq!(side(1100, 400, edge), edge);
    assert_eq!(side(1000, 400, edge), point(1, 1));
    assert_eq!(side(40, 780, edge), point(1, -1));
}

#[test]
fn the_name_of_a_window_finds_a_place_beside_everything_else() {
    let flag = size(px(260.), px(25.));
    let hint = area(500, 660, 280, 44);
    let place = |frame: Bounds<Pixels>| flag_of_window(frame, flag, screen(), None, Some(hint));

    assert_eq!(place(area(100, 100, 600, 400)).side, Side::Below);
    // The instruction is below this window.
    assert_eq!(place(area(400, 100, 600, 550)).side, Side::Above);
    // This window reaches to the lower edge.
    assert_eq!(place(area(100, 100, 600, 700)).side, Side::Above);

    let maximized = place(screen());

    assert_eq!(maximized.side, Side::Loose);
    assert!(maximized.area.is_contained_within(&screen()));

    // A window at the right edge does not push its name off the display.
    let narrow = place(area(1200, 100, 80, 300));

    assert_eq!((narrow.side, narrow.area.right()), (Side::Below, px(1280.)));
}
