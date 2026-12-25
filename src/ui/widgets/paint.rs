//! Small helpers for elements that paint themselves, such as the ruler.

use gpui_kit::{
    App, BorderStyle, Bounds, Corners, Font, FontStyle, FontWeight, Hsla, Pixels, Point,
    ShapedLine, SharedString, TextAlign, TextRun, Window, fill, outline, point, px, quad, size,
    transparent_black,
};

use crate::ui::theme;

/// How a painted word looks. `size` is absolute: marks on a ruler do not grow with text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    pub size: Pixels,
    pub weight: FontWeight,
    pub color: Hsla,
}

/// Measure a word before it is painted with [`text`].
pub(crate) fn shape(words: impl Into<SharedString>, mark: Mark, window: &Window) -> ShapedLine {
    let words: SharedString = words.into();
    let run = TextRun {
        len: words.len(),
        font: Font {
            family: theme::SANS.into(),
            features: theme::tabular(),
            fallbacks: None,
            weight: mark.weight,
            style: FontStyle::Normal,
        },
        color: mark.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };

    window
        .text_system()
        .shape_line(words, mark.size, &[run], None)
}

/// Paint a word that starts at `origin`, centered in a line of this height.
pub(crate) fn text(
    line: &ShapedLine,
    origin: Point<Pixels>,
    height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    // A glyph that cannot be drawn is no reason to lose the rest of the frame.
    let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
}

/// A rectangle from its corner and its extent.
pub(crate) fn rect(x: Pixels, y: Pixels, width: Pixels, height: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(x, y), size(width, height))
}

/// A filled rectangle with its own radius on every corner.
pub(crate) fn rounded(
    area: Bounds<Pixels>,
    corners: Corners<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    window.paint_quad(quad(
        area,
        corners,
        color,
        px(0.),
        transparent_black(),
        BorderStyle::default(),
    ));
}

/// A vertical line, one logical pixel wide, that starts on a device pixel.
pub(crate) fn vline(x: Pixels, y: Pixels, height: Pixels, color: Hsla, window: &mut Window) {
    let x = window.pixel_snap(x);

    window.paint_quad(fill(rect(x, y, px(1.), height), color));
}

/// A horizontal line, one logical pixel high, that starts on a device pixel.
pub(crate) fn hline(x: Pixels, y: Pixels, width: Pixels, color: Hsla, window: &mut Window) {
    let y = window.pixel_snap(y);

    window.paint_quad(fill(rect(x, y, width, px(1.)), color));
}

/// The four parts of an area around another one that lies in it.
pub(crate) fn around(area: Bounds<Pixels>, inside: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    [
        Bounds::from_corners(area.origin, point(area.right(), inside.top())),
        Bounds::from_corners(point(area.left(), inside.bottom()), area.bottom_right()),
        Bounds::from_corners(point(area.left(), inside.top()), inside.bottom_left()),
        Bounds::from_corners(inside.top_right(), point(area.right(), inside.bottom())),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect()
}

/// This width in whole pixels of the display, rather too wide than too narrow.
pub(crate) fn whole_line(width: Pixels, scale: f32) -> Pixels {
    px((f32::from(width) * scale - 0.01).ceil().max(1.) / scale)
}

/// The frame of a selected region: a line with stronger corners.
pub(crate) fn frame(area: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    window.paint_quad(outline(area, color, BorderStyle::Solid));

    if area.size.width > px(40.) && area.size.height > px(40.) {
        crop_marks(area.dilate(px(1.)), color, window);
    }
}

/// Four corner marks for the place of something that is not there yet.
pub(crate) fn crop_marks(area: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    const LENGTH: Pixels = px(14.);
    const WIDTH: Pixels = px(1.5);

    let area = window.pixel_snap_bounds(area);
    let (left, right) = (area.left(), area.right() - LENGTH);
    let (top, bottom) = (area.top(), area.bottom() - LENGTH);

    for x in [left, right] {
        for y in [area.top(), area.bottom() - WIDTH] {
            window.paint_quad(fill(rect(x, y, LENGTH, WIDTH), color));
        }
    }

    for y in [top, bottom] {
        for x in [area.left(), area.right() - WIDTH] {
            window.paint_quad(fill(rect(x, y, WIDTH, LENGTH), color));
        }
    }
}
