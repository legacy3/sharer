//! The crosshair that points at one pixel, and the keys that move it.
//!
//! The overlay draws it all the time.
//! The bench only needs it for the keys, because the mouse has its own cursor.

use gpui_kit::{Bounds, Pixels, Point, Window, black, fill, point, px, size, white};

use super::paint::rect;

/// How far a key goes with Shift.
pub(crate) const LEAP: i32 = 10;
/// The keys that go to the next pixel, and where it is.
pub(crate) const DIRECTIONS: [(&str, Point<i32>); 4] = [
    ("left", Point { x: -1, y: 0 }),
    ("right", Point { x: 1, y: 0 }),
    ("up", Point { x: 0, y: -1 }),
    ("down", Point { x: 0, y: 1 }),
];

/// A shorter way is the slip of a click, or the tremor of a hand.
///
/// Desktops begin a drag at the same distance.
pub(crate) const SLIP: f64 = 4.;
/// The crosshair leaves the pixel under the pointer and the cursor of the system alone.
const CLEARING: Pixels = px(14.);
/// Lines that end at something stop a little before it.
const BREAK: Pixels = px(5.);

/// Whether a hand that was here before has not really moved.
pub(crate) fn is_tremor(from: Point<Pixels>, to: Point<Pixels>) -> bool {
    (to - from).magnitude() <= SLIP
}

/// Lines through the pointer that end at everything that lies on the picture.
///
/// The line is one pixel of the display wide. Its dark sides make it visible on white.
pub(crate) fn crosshair(
    pixel: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    taken: &[Bounds<Pixels>],
    strength: f32,
    window: &mut Window,
) {
    let middle = Bounds::centered_at(pixel.center(), size(CLEARING * 2., CLEARING * 2.));
    let taken = || taken.iter().copied().chain([middle]);
    let side = device_pixel(window);
    let across = rect(
        screen.left(),
        pixel.top(),
        screen.size.width,
        pixel.size.height,
    );
    let down = rect(
        pixel.left(),
        screen.top(),
        pixel.size.width,
        screen.size.height,
    );

    for (line, offset) in [(across, point(px(0.), side)), (down, point(side, px(0.)))] {
        for part in free_parts(line, taken()) {
            for beside in [part - offset, part + offset] {
                window.paint_quad(fill(beside, black().opacity(0.45 * strength)));
            }

            window.paint_quad(fill(part, white().opacity(0.75 * strength)));
        }
    }
}

/// The thinnest line that a window can draw.
pub(crate) fn device_pixel(window: &Window) -> Pixels {
    px(1. / window.scale_factor())
}

/// The parts of a line that nothing lies on. `line` is one pixel wide or high.
fn free_parts(
    line: Bounds<Pixels>,
    taken: impl IntoIterator<Item = Bounds<Pixels>>,
) -> Vec<Bounds<Pixels>> {
    let is_horizontal = line.size.width > line.size.height;
    let mut parts = vec![line];

    for area in taken {
        let area = area.dilate(BREAK);

        parts = parts
            .into_iter()
            .flat_map(|part| {
                if !part.intersects(&area) {
                    return [Some(part), None];
                }

                let (before, after) = if is_horizontal {
                    (
                        rect(
                            part.left(),
                            part.top(),
                            area.left() - part.left(),
                            part.size.height,
                        ),
                        rect(
                            area.right(),
                            part.top(),
                            part.right() - area.right(),
                            part.size.height,
                        ),
                    )
                } else {
                    (
                        rect(
                            part.left(),
                            part.top(),
                            part.size.width,
                            area.top() - part.top(),
                        ),
                        rect(
                            part.left(),
                            area.bottom(),
                            part.size.width,
                            part.bottom() - area.bottom(),
                        ),
                    )
                };

                [before, after].map(|part| (!part.is_empty()).then_some(part))
            })
            .flatten()
            .collect();
    }

    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::number::float;

    fn area(x: i32, y: i32, width: i32, height: i32) -> Bounds<Pixels> {
        rect(
            px(float(x)),
            px(float(y)),
            px(float(width)),
            px(float(height)),
        )
    }

    #[test]
    fn the_crosshair_stops_at_everything_that_lies_on_it() {
        let line = area(0, 300, 1280, 1);
        let parts = free_parts(line, [area(400, 200, 100, 200), area(900, 290, 50, 50)]);

        assert_eq!(
            parts,
            [
                area(0, 300, 395, 1),
                area(505, 300, 390, 1),
                area(955, 300, 325, 1),
            ]
        );

        let line = area(300, 0, 1, 800);

        assert_eq!(free_parts(line, [area(0, 0, 100, 100)]), [line]);
        assert_eq!(
            free_parts(line, [area(200, 700, 200, 100)]),
            [area(300, 0, 1, 695)]
        );
    }
}
