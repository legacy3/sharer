//! Places for everything that lies on the picture without being part of it.
//!
//! The size stands still while the hand draws, and the loupe stays outside of the frame.
//! Nothing covers anything else.

use gpui_kit::{Bounds, Pixels, Point, Size, point, px};

/// Between the pixel under the pointer and the loupe, with room for its shadow.
const REACH: Pixels = px(28.);
/// Between things that do not belong together.
const GAP: Pixels = px(8.);
/// Room that the loupe must have on its usual side before it returns.
const ROOM: Pixels = px(64.);
/// Whatever lies on the picture makes room when the pointer comes this close.
pub(super) const PERSONAL_SPACE: Pixels = px(48.);

/// Where the size of a frame is written, and how its flag is attached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Flag {
    pub area: Bounds<Pixels>,
    pub side: Side,
}

/// The side of the frame at which a flag is attached.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Side {
    Above,
    Below,
    /// Nothing is attached, because there is no room outside.
    Loose,
}

/// A place for the size of an offered window: below it, if possible.
///
/// Inside of the window it steps aside when the pointer comes close.
pub(super) fn flag_of_window(
    frame: Bounds<Pixels>,
    flag: Size<Pixels>,
    screen: Bounds<Pixels>,
    pointer: Option<Point<Pixels>>,
    taken: Option<Bounds<Pixels>>,
) -> Flag {
    let places = [
        (Side::Below, point(frame.left(), frame.bottom())),
        (Side::Above, point(frame.left(), frame.top() - flag.height)),
    ];
    let visible = frame.intersect(&screen);
    let left = point(visible.left() + GAP, visible.bottom() - GAP - flag.height);
    let is_in_the_way = |pointer| {
        Bounds::new(left, flag)
            .dilate(PERSONAL_SPACE)
            .contains(&pointer)
    };
    let inside = if pointer.is_some_and(is_in_the_way) {
        point(visible.right() - GAP - flag.width, left.y)
    } else {
        left
    };

    first_free(&places, inside, flag, screen, |area| {
        taken.is_none_or(|taken| !taken.intersects(&area))
    })
}

/// A place for the size of a frame that is being drawn.
///
/// It belongs to the corner where the drag began, which does not move under the hand.
pub(super) fn flag_of_drag(
    frame: Bounds<Pixels>,
    direction: Point<i32>,
    flag: Size<Pixels>,
    screen: Bounds<Pixels>,
) -> Flag {
    let (above, below) = (frame.top() - flag.height, frame.bottom());
    let (left, right) = (frame.left() - GAP - flag.width, frame.right() + GAP);
    let (x, beside, beyond) = if direction.x < 0 {
        (frame.right() - flag.width, right, left)
    } else {
        (frame.left(), left, right)
    };
    let (near, far, level) = if direction.y < 0 {
        (
            (Side::Below, point(x, below)),
            (Side::Above, point(x, above)),
            frame.bottom() - flag.height,
        )
    } else {
        (
            (Side::Above, point(x, above)),
            (Side::Below, point(x, below)),
            frame.top(),
        )
    };
    // A frame from edge to edge leaves room only at its sides.
    let lowest = (screen.bottom() - GAP - flag.height).max(screen.top() + GAP);
    let level = level.clamp(screen.top() + GAP, lowest);
    let places = [
        near,
        (Side::Loose, point(beside, level)),
        far,
        (Side::Loose, point(beyond, level)),
    ];
    let visible = frame.intersect(&screen);
    let inside = point(
        if direction.x < 0 {
            visible.right() - GAP - flag.width
        } else {
            visible.left() + GAP
        },
        if direction.y < 0 {
            visible.bottom() - GAP - flag.height
        } else {
            visible.top() + GAP
        },
    );

    // Rounding may let a flag touch the frame that it is attached to.
    let core = frame.inset(px(1.));

    first_free(&places, inside, flag, screen, |area| {
        !area.intersects(&core)
    })
}

fn first_free(
    places: &[(Side, Point<Pixels>)],
    inside: Point<Pixels>,
    flag: Size<Pixels>,
    screen: Bounds<Pixels>,
    is_free: impl Fn(Bounds<Pixels>) -> bool,
) -> Flag {
    let on_screen = |side: Side, origin: Point<Pixels>| {
        // At the edge of the display it stays in line with the frame that it is attached to.
        let gap = if side == Side::Loose { GAP } else { px(0.) };
        let limit = (screen.right() - gap - flag.width).max(screen.left());
        let x = origin.x.clamp(screen.left(), limit);

        Flag {
            area: Bounds::new(point(x, origin.y), flag),
            side,
        }
    };

    places
        .iter()
        .map(|(side, origin)| on_screen(*side, *origin))
        .find(|flag| {
            flag.area.top() >= screen.top()
                && flag.area.bottom() <= screen.bottom()
                && is_free(flag.area)
        })
        .unwrap_or_else(|| on_screen(Side::Loose, inside))
}

/// On which side of the pointer the loupe stands: one or minus one per axis.
///
/// It avoids the pixels inside of a frame, and otherwise it keeps its side.
/// Between two drags it returns to the lower right, where most drags need no other side.
pub(super) fn side_of_loupe(
    pointer: Point<Pixels>,
    current: Point<i32>,
    drag: Option<Point<i32>>,
    loupe: Size<Pixels>,
    screen: Bounds<Pixels>,
    flag: Option<Bounds<Pixels>>,
) -> Point<i32> {
    let is_free_in = |screen: Bounds<Pixels>, side: &Point<i32>| {
        let area = loupe_area(pointer, *side, loupe);

        area.is_contained_within(&screen)
            && flag.is_none_or(|flag| !flag.dilate(GAP).intersects(&area))
    };
    let is_free = |side: &Point<i32>| is_free_in(screen, side);
    let usual = point(1, 1);
    let covers_frame =
        |side: &Point<i32>| drag.is_some_and(|open| side.x == -open.x && side.y == -open.y);

    if drag.is_none() && is_free_in(screen.inset(ROOM), &usual) {
        return usual;
    }

    if is_free(&current) && !covers_frame(&current) {
        return current;
    }

    let first = drag.unwrap_or(usual);
    let sides = [
        first,
        point(first.x, -first.y),
        point(-first.x, first.y),
        point(-first.x, -first.y),
    ];

    sides.into_iter().find(is_free).unwrap_or(current)
}

pub(super) fn loupe_area(
    pointer: Point<Pixels>,
    side: Point<i32>,
    loupe: Size<Pixels>,
) -> Bounds<Pixels> {
    let along = |pointer: Pixels, side: i32, length: Pixels| {
        if side < 0 {
            pointer - REACH - length
        } else {
            pointer + REACH
        }
    };

    Bounds::new(
        point(
            along(pointer.x, side.x, loupe.width),
            along(pointer.y, side.y, loupe.height),
        ),
        loupe,
    )
}

/// A place outside of the frame, when there is none beside the pointer.
///
/// This happens in the corners of a display. The nearest place wins.
pub(super) fn dock_of_loupe(
    pointer: Point<Pixels>,
    frame: Bounds<Pixels>,
    loupe: Size<Pixels>,
    screen: Bounds<Pixels>,
    flag: Option<Bounds<Pixels>>,
) -> Option<Bounds<Pixels>> {
    let centered = Bounds::centered_at(pointer, loupe);
    let level = on_display(centered, screen.inset(GAP)).origin;
    // The nearest free place touches the clearance of the frame, or the one of the flag.
    let columns = |clearance: Bounds<Pixels>| [clearance.left() - loupe.width, clearance.right()];
    let rows = |clearance: Bounds<Pixels>| [clearance.top() - loupe.height, clearance.bottom()];
    let far = |place: &Bounds<Pixels>| (place.center() - pointer).magnitude();
    let nearest = |distance: Pixels| {
        let clearances = [
            Some(frame.dilate(distance)),
            flag.map(|flag| flag.dilate(GAP)),
        ];
        // Places that only touch have no pixel in common, but rounding may say otherwise.
        let is_free = |place: &Bounds<Pixels>| {
            clearances
                .iter()
                .flatten()
                .all(|clearance| !clearance.inset(px(0.5)).intersects(place))
        };
        let lefts = clearances.into_iter().flatten().flat_map(columns);

        lefts
            .chain([level.x])
            .flat_map(|left| {
                let tops = clearances.into_iter().flatten().flat_map(rows);

                tops.chain([level.y]).map(move |top| point(left, top))
            })
            .map(|origin| Bounds::new(origin, loupe))
            .filter(|place| place.is_contained_within(&screen) && is_free(place))
            .min_by(|one, other| far(one).total_cmp(&far(other)))
    };

    // A shadow on the frame is better than a hidden pixel.
    nearest(REACH).or_else(|| nearest(GAP))
}

/// The same area, moved as far as necessary to lie on the display.
pub(super) fn on_display(area: Bounds<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let farthest = screen.bottom_right() - point(area.size.width, area.size.height);

    Bounds::new(area.origin.min(&farthest).max(&screen.origin), area.size)
}
