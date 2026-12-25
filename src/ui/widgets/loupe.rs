//! The loupe: single pixels with their grid, their position, and their color.
//!
//! The overlay shows it beside the pointer, and the bench beside the picture.
//! Cells are painted from the decoded picture itself, without a copy of it.

use gpui_kit::{
    App, BorderStyle, Bounds, Corners, FontWeight, Hsla, Pixels, Point, RenderImage, Rgba,
    SharedString, Size, Window, black, fill, point, px, quad, size, white,
};

use super::paint::{self, Mark, around, rect, shape, text, whole_line};
use crate::ui::{
    number::{float, whole},
    theme::{Tokens, radius, sheet_shadow},
    words,
};

/// Pixels in a row and in a column. It is odd, so that one is in the middle.
const CELLS: i32 = 13;
const PADDING: Pixels = px(9.);
const LINE: Pixels = px(16.);
const SWATCH: Pixels = px(30.);
/// Positions are exact to a small part of a pixel, but not always from above.
const ROUNDING: f32 = 0.01;

/// The measures of the loupe on one display.
///
/// All of them are whole device pixels, so that every cell and every line is like the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Measures {
    /// One pixel of the picture.
    cell: Pixels,
    /// Lines of the grid, and rings around the middle.
    line: Pixels,
    /// The edge of the frame.
    edge: Pixels,
    /// Height of the lines below the cells.
    facts: Pixels,
}

impl Measures {
    /// The measures at the scale factor of a window.
    pub(crate) fn new(scale: f32) -> Self {
        let device = |length: f32| px((length * scale).round().max(1.) / scale);

        Self {
            cell: device(9.),
            line: device(1.),
            edge: whole_line(px(1.5), scale),
            facts: device(63.),
        }
    }

    /// Space that the loupe needs, with its lines below.
    pub(crate) fn size(&self) -> Size<Pixels> {
        size(self.side(), self.side() + self.facts)
    }

    fn side(&self) -> Pixels {
        self.cell * float(CELLS)
    }

    fn at(&self, origin: Point<Pixels>, column: i32, row: i32) -> Bounds<Pixels> {
        rect(
            origin.x + self.cell * float(column),
            origin.y + self.cell * float(row),
            self.cell,
            self.cell,
        )
    }

    /// A grid in a middle gray can be seen on light and on dark pixels.
    fn paint_grid(&self, origin: Point<Pixels>, t: &Tokens, window: &mut Window) {
        let (side, color) = (self.side(), t.bench_line.opacity(0.55));

        for index in 1..CELLS {
            let offset = self.cell * float(index);

            for line in [
                rect(origin.x + offset, origin.y, self.line, side),
                rect(origin.x, origin.y + offset, side, self.line),
            ] {
                window.paint_quad(fill(line, color));
            }
        }
    }

    /// A dark ring in a light ring can be seen on any color.
    fn paint_middle(&self, origin: Point<Pixels>, window: &mut Window) {
        let mut inside = self.at(origin, CELLS / 2, CELLS / 2);

        for color in [black(), white()] {
            let outside = inside.dilate(self.line);

            for part in around(outside, inside) {
                window.paint_quad(fill(part, color));
            }

            inside = outside;
        }
    }
}

/// What the loupe reads at one moment.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reading {
    /// The pixel in the middle. Nothing while the pointer is beside the picture.
    pub pixel: Option<Point<i32>>,
    /// The pixels that would be captured, and the color of the line around them.
    pub frame: Option<(Bounds<i32>, Hsla)>,
    /// The color that was copied a moment ago.
    pub copied: Option<SharedString>,
}

/// The loupe for one frame.
pub(crate) struct Loupe<'a> {
    pub picture: &'a RenderImage,
    /// Size of the original. A picture that was scaled down has fewer pixels.
    pub extent: Size<i32>,
    pub reading: &'a Reading,
}

impl Loupe<'_> {
    /// Paint the loupe into `area`, which has the size of [`Measures::size`].
    pub(crate) fn paint(
        &self,
        area: Bounds<Pixels>,
        t: &Tokens,
        window: &mut Window,
        cx: &mut App,
    ) {
        let measures = Measures::new(window.scale_factor());
        let area = Bounds::new(window.pixel_snap_point(area.origin), measures.size());
        let corners = Corners::all(radius::FLAG + measures.line);

        // A tight shadow ends before the frame begins.
        window.paint_drop_shadows(area, corners, &sheet_shadow());
        paint::rounded(area.dilate(measures.line), corners, t.bench_line, window);
        paint::rounded(area, corners, t.bench, window);

        let facts = rect(
            area.left(),
            area.top() + measures.side(),
            area.size.width,
            measures.facts,
        );

        if let Some(pixel) = self.reading.pixel {
            self.paint_cells(pixel, &measures, area.origin, t, window);
            measures.paint_grid(area.origin, t, window);
            self.paint_frame(pixel, &measures, area.origin, window);
            measures.paint_middle(area.origin, window);
            self.paint_facts(pixel, facts, t, window, cx);
        } else {
            let field = rect(area.left(), area.top(), measures.side(), measures.side());

            window.paint_quad(fill(field, t.bench_raised));
            measures.paint_grid(area.origin, t, window);

            for (row, hint) in [(0., "Point at a pixel"), (1., "or use the arrows")] {
                let quiet = (FontWeight::NORMAL, t.bench_ink_2);

                fact(facts, row, hint.into(), quiet, window, cx);
            }
        }
    }

    fn paint_cells(
        &self,
        middle: Point<i32>,
        measures: &Measures,
        origin: Point<Pixels>,
        t: &Tokens,
        window: &mut Window,
    ) {
        for row in 0..CELLS {
            for column in 0..CELLS {
                // Beyond the edge of the picture there is nothing.
                let color = color_at(self.picture, self.extent, shown(middle, column, row))
                    .map_or(t.bench_raised, Hsla::from);

                window.paint_quad(fill(measures.at(origin, column, row), color));
            }
        }
    }

    /// Everything outside of the frame steps back, as on the picture.
    fn paint_frame(
        &self,
        middle: Point<i32>,
        measures: &Measures,
        origin: Point<Pixels>,
        window: &mut Window,
    ) {
        let Some((frame, color)) = self.reading.frame else {
            return;
        };
        let field = rect(origin.x, origin.y, measures.side(), measures.side());
        let first = shown(middle, 0, 0);
        let along = |pixel: i32, first: i32| measures.cell * float((pixel - first).clamp(0, CELLS));
        let inside = Bounds::from_corners(
            origin + point(along(frame.left(), first.x), along(frame.top(), first.y)),
            origin
                + point(
                    along(frame.right(), first.x),
                    along(frame.bottom(), first.y),
                ),
        );

        for part in around(field, inside) {
            window.paint_quad(fill(part, black().opacity(0.55)));
        }

        // Only the edges that are in sight, on the outside of the captured pixels.
        let reach = inside.dilate(measures.edge).intersect(&field);

        for part in around(reach, inside) {
            window.paint_quad(fill(part, color));
        }
    }

    fn paint_facts(
        &self,
        pixel: Point<i32>,
        area: Bounds<Pixels>,
        t: &Tokens,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (strong, plain, quiet) = (
            (FontWeight::SEMIBOLD, t.bench_ink),
            (FontWeight::NORMAL, t.bench_ink),
            (FontWeight::NORMAL, t.bench_ink_2),
        );
        let position = format!("{}, {}", pixel.x, pixel.y);

        fact(area, 0., position.into(), strong, window, cx);

        let Some((color, name)) = exact_color(self.picture, self.extent, pixel) else {
            fact(area, 1., "Approximate color".into(), quiet, window, cx);

            return;
        };
        let hint = if self.reading.copied.as_ref() == Some(&name) {
            words::COPIED
        } else {
            "C copies the color"
        };

        fact(area, 1., name, plain, window, cx);
        fact(area, 2., hint.into(), quiet, window, cx);

        let swatch = rect(
            area.right() - PADDING - SWATCH,
            area.top() + PADDING + px(1.),
            SWATCH,
            SWATCH,
        );

        window.paint_quad(quad(
            swatch,
            radius::FLAG,
            color,
            px(1.),
            t.bench_line,
            BorderStyle::Solid,
        ));
    }
}

impl std::fmt::Debug for Loupe<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Loupe")
            .field("extent", &self.extent)
            .field("reading", &self.reading)
            .finish_non_exhaustive()
    }
}

/// One of the three lines below the cells.
fn fact(
    area: Bounds<Pixels>,
    row: f32,
    words: SharedString,
    (weight, color): (FontWeight, Hsla),
    window: &mut Window,
    cx: &mut App,
) {
    let mark = Mark {
        size: px(11.5),
        weight,
        color,
    };
    let origin = point(area.left() + PADDING, area.top() + px(7.) + LINE * row);

    text(&shape(words, mark, window), origin, LINE, window, cx);
}

/// The pixel that a cell shows.
fn shown(middle: Point<i32>, column: i32, row: i32) -> Point<i32> {
    middle + point(column - CELLS / 2, row - CELLS / 2)
}

/// The pixel of a picture under a position, or the nearest one.
///
/// `shown` is where the picture lies, and `extent` how many pixels it has.
pub(crate) fn pixel_at(
    position: Point<Pixels>,
    shown: Bounds<Pixels>,
    extent: Size<i32>,
) -> Point<i32> {
    let along = |distance: Pixels, length: Pixels, count: i32| {
        let pixel = (distance / length.max(px(1.)))
            .mul_add(float(count), ROUNDING)
            .floor();

        whole(pixel.clamp(0., float(count.max(1) - 1)))
    };

    point(
        along(position.x - shown.left(), shown.size.width, extent.width),
        along(position.y - shown.top(), shown.size.height, extent.height),
    )
}

/// Where these pixels lie. It is the way back from [`pixel_at`].
pub(crate) fn area_of(
    pixels: Bounds<i32>,
    shown: Bounds<Pixels>,
    extent: Size<i32>,
) -> Bounds<Pixels> {
    let unit = size(
        shown.size.width / float(extent.width.max(1)),
        shown.size.height / float(extent.height.max(1)),
    );

    rect(
        shown.left() + unit.width * float(pixels.origin.x),
        shown.top() + unit.height * float(pixels.origin.y),
        unit.width * float(pixels.size.width),
        unit.height * float(pixels.size.height),
    )
}

/// The color of a pixel and its name for design tools, for example "#0B7A75".
///
/// Nothing when the picture was scaled down, because its colors are mixed then.
pub(crate) fn exact_color(
    picture: &RenderImage,
    extent: Size<i32>,
    pixel: Point<i32>,
) -> Option<(Hsla, SharedString)> {
    let is_scaled_down = picture.size(0).width.0 < extent.width;
    let color = color_at(picture, extent, pixel).filter(|_| !is_scaled_down)?;

    Some((color.into(), hex(color).into()))
}

fn color_at(picture: &RenderImage, extent: Size<i32>, pixel: Point<i32>) -> Option<Rgba> {
    let natural = picture.size(0);

    if pixel.x < 0 || pixel.y < 0 || pixel.x >= extent.width || pixel.y >= extent.height {
        return None;
    }

    // The middle of the pixel in a picture that may have another size.
    let along = |pixel: i32, extent: i32, count: i32| {
        let share = (float(pixel) + 0.5) / float(extent);

        whole((share * float(count)).floor()).min(count - 1)
    };
    let (column, row) = (
        along(pixel.x, extent.width, natural.width.0),
        along(pixel.y, extent.height, natural.height.0),
    );
    let start = usize::try_from((row * natural.width.0 + column) * 4).ok()?;
    let bytes = picture.as_bytes(0)?.get(start..start + 3)?;
    let channel = |index: usize| bytes.get(index).map(|value| f32::from(*value) / 255.);

    // The renderer keeps blue first.
    Some(Rgba {
        r: channel(2)?,
        g: channel(1)?,
        b: channel(0)?,
        a: 1.,
    })
}

fn hex(color: Rgba) -> String {
    // The channel in the highest byte, the opacity in the lowest.
    format!("#{:06X}", u32::from(color) >> 8)
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgb;

    use super::*;

    #[test]
    fn a_color_keeps_its_leading_zeros() {
        assert_eq!(hex(rgb(0x000B_7A75)), "#0B7A75");
        assert_eq!(hex(rgb(0)), "#000000");
    }

    #[test]
    fn the_pointer_never_leaves_the_picture() {
        let shown = rect(px(100.), px(50.), px(200.), px(100.));
        let at = |x: f32, y: f32| pixel_at(point(px(x), px(y)), shown, size(400, 200));

        assert_eq!(at(100., 50.), point(0, 0));
        assert_eq!(at(200., 100.), point(200, 100));
        assert_eq!(at(300., 150.), point(399, 199));
    }

    #[test]
    fn the_middle_of_a_pixel_leads_back_to_it() {
        let shown = rect(px(100.), px(50.), px(150.), px(75.));
        let extent = size(400, 200);

        for pixel in [point(0, 0), point(1, 7), point(255, 123), point(399, 199)] {
            let area = area_of(Bounds::new(pixel, size(1, 1)), shown, extent);

            assert_eq!(pixel_at(area.center(), shown, extent), pixel);
        }
    }

    /// Otherwise cells and lines would have different widths.
    #[test]
    fn everything_consists_of_whole_device_pixels() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let measures = Measures::new(scale);

            for length in [
                measures.cell,
                measures.line,
                measures.edge,
                measures.facts,
                measures.size().width,
                measures.size().height,
            ] {
                let device = f32::from(length) * scale;

                assert!(device >= 1.);
                assert!(
                    (device - device.round()).abs() < 0.01,
                    "{device} at {scale}"
                );
            }

            assert!(measures.line < measures.edge || scale < 1.25);
            assert!((f32::from(measures.cell) - 9.).abs() < 0.5);
        }
    }
}
