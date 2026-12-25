//! Everything between the frozen picture and the plates that lie on it.

use gpui_kit::{Bounds, Hsla, Pixels, Point, Window, black, fill, point, px};

use crate::ui::widgets::{
    crosshair::device_pixel,
    paint::{around, rect, whole_line},
};

const CORNER: Pixels = px(16.);
/// Height of the extents at the edges of the display.
const EXTENT: Pixels = px(4.);

/// A part of the picture that stands out: at one, it stays as it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Light {
    pub area: Bounds<Pixels>,
    pub strength: f32,
}

/// Let everything step back except for the areas in the light.
///
/// The display is divided at the edges of all areas, so that no part is darkened twice.
pub(super) fn shade(screen: Bounds<Pixels>, lights: &[Light], strength: f32, window: &mut Window) {
    let cuts = |edges: &dyn Fn(Bounds<Pixels>) -> [Pixels; 2]| {
        let [first, last] = edges(screen);
        let mut cuts = lights
            .iter()
            .flat_map(|light| edges(light.area))
            .filter(|cut| *cut > first && *cut < last)
            .chain([first, last])
            .collect::<Vec<_>>();

        cuts.sort_by(|one, other| f32::from(*one).total_cmp(&f32::from(*other)));
        cuts.dedup();
        cuts
    };
    let columns = cuts(&|area| [area.left(), area.right()]);
    let rows = cuts(&|area| [area.top(), area.bottom()]);

    for row in rows.windows(2) {
        for column in columns.windows(2) {
            let (&[left, right], &[top, bottom]) = (column, row) else {
                continue;
            };
            let part = Bounds::from_corners(point(left, top), point(right, bottom));
            let light = lights
                .iter()
                .filter(|light| light.area.contains(&part.center()))
                .map(|light| light.strength)
                .fold(0., f32::max);

            window.paint_quad(fill(part, black().opacity(strength * (1. - light))));
        }
    }
}

/// How wide the line of a frame is in this window.
pub(super) fn line(window: &Window) -> Pixels {
    line_width(px(1.5), window)
}

/// A frame around captured pixels, without covering one of them.
///
/// `flagged` is the corner at which a flag is attached: `(right, bottom)`.
pub(super) fn frame(
    inside: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    flagged: Option<(bool, bool)>,
    color: Hsla,
    window: &mut Window,
) {
    outline(inside, screen, color, window);
    corners(
        in_sight(inside, screen, window),
        flagged,
        line(window) + line_width(px(2.), window),
        color,
        window,
    );
}

/// The line around everything that would be captured.
pub(super) fn outline(
    area: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let line = line(window);
    let inside = in_sight(area, screen, window);

    ring(inside, line, color, window);
    ring(
        inside.dilate(line),
        device_pixel(window),
        black().opacity(0.35 * color.a),
        window,
    );
}

/// The inner edge of a line around this area.
///
/// Beyond the edge of the display nothing can be seen.
/// There the line lies on the outermost pixels, because a missing side would say less.
pub(super) fn in_sight(
    area: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    window: &Window,
) -> Bounds<Pixels> {
    let sight = screen.inset(line(window));
    let nearest = |corner: Point<Pixels>| corner.clamp(&sight.origin, &sight.bottom_right());

    // A frame may be thinner than its line, so each corner finds its own place.
    Bounds::from_corners(nearest(area.origin), nearest(area.bottom_right()))
}

/// Where the frame begins and ends, at the edges of the display.
///
/// They give way when the frame comes close, so that they never lie on captured pixels.
pub(super) fn extents(
    frame: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    // From fully visible to gone while the frame approaches.
    let room = |distance: Pixels| ((distance - EXTENT * 2.) / px(24.)).clamp(0., 1.);
    let (above, below) = (
        room(frame.top() - screen.top()),
        room(screen.bottom() - frame.bottom()),
    );
    let (before, after) = (
        room(frame.left() - screen.left()),
        room(screen.right() - frame.right()),
    );
    let across = rect(frame.left(), screen.top(), frame.size.width, EXTENT);
    let down = rect(screen.left(), frame.top(), EXTENT, frame.size.height);
    let far = point(
        screen.right() - EXTENT - screen.left(),
        screen.bottom() - EXTENT - screen.top(),
    );

    for (band, visible) in [
        (across, above),
        (across + point(px(0.), far.y), below.min(1. - above)),
        (down, before),
        (down + point(far.x, px(0.)), after.min(1. - before)),
    ] {
        extent(band, color.opacity(visible), window);
    }
}

fn extent(band: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    if color.a <= 0. {
        return;
    }

    let line = line_width(px(1.), window);
    let edge = device_pixel(window);

    window.paint_quad(fill(band.dilate(edge), black().opacity(0.3 * color.a)));
    window.paint_quad(fill(band, color.opacity(0.7)));

    // Both ends are marked like the ends of a dimension line.
    let ends = if band.size.width > band.size.height {
        [band.left(), band.right() - line].map(|x| rect(x, band.top(), line, band.size.height))
    } else {
        [band.top(), band.bottom() - line].map(|y| rect(band.left(), y, band.size.width, line))
    };

    for end in ends {
        window.paint_quad(fill(end, color));
    }
}

fn ring(inside: Bounds<Pixels>, width: Pixels, color: Hsla, window: &mut Window) {
    for part in around(inside.dilate(width), inside) {
        window.paint_quad(fill(part, color));
    }
}

/// Stronger corners show that the frame can still grow.
fn corners(
    inside: Bounds<Pixels>,
    flagged: Option<(bool, bool)>,
    width: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    if inside.size.width < CORNER * 2. || inside.size.height < CORNER * 2. {
        return;
    }

    let outside = inside.dilate(width);
    let length = CORNER + width;

    for (x, right) in [(outside.left(), false), (outside.right(), true)] {
        for (y, bottom) in [(outside.top(), false), (outside.bottom(), true)] {
            // The flag is mark enough.
            if flagged == Some((right, bottom)) {
                continue;
            }

            let start = |edge: Pixels, length: Pixels, is_end: bool| {
                if is_end { edge - length } else { edge }
            };

            window.paint_quad(fill(
                rect(
                    start(x, length, right),
                    start(y, width, bottom),
                    length,
                    width,
                ),
                color,
            ));
            window.paint_quad(fill(
                rect(
                    start(x, width, right),
                    start(y, length, bottom),
                    width,
                    length,
                ),
                color,
            ));
        }
    }
}

fn line_width(width: Pixels, window: &Window) -> Pixels {
    whole_line(width, window.scale_factor())
}

/// Move an area to the edges of device pixels.
pub(super) fn snapped(area: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    // Both corners are rounded, so that neighbors never leave a gap between them.
    Bounds::from_corners(
        window.pixel_snap_point(area.origin),
        window.pixel_snap_point(area.bottom_right()),
    )
}
