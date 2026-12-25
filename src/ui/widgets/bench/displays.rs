//! The displays of this computer, drawn to scale while nothing was captured yet.

use gpui_kit::{
    App, BorderStyle, Bounds, Corners, Pixels, Point, Size, Window, fill, point, px, quad, size,
};
use sharer::capture::DesktopLayout;

use crate::ui::{
    number::{float, whole},
    theme::Tokens,
    widgets::{
        paint::{Mark, frame, rect, shape, text},
        place::Place,
    },
    words,
};

/// Width of the measured display in the largest window.
const WIDEST: f32 = 1200.;
/// The share of a large bench that the measured display takes. The rest is air.
const AMPLE: f32 = 0.8;
/// How high the title of a window is, as a share of the display.
const TITLE: f32 = 0.035;
const CORNER: Pixels = px(3.);
/// Smaller windows would only be dots.
const LEAST_WINDOW: Pixels = px(8.);
/// Where the frame of a region is drawn, as shares of the display.
const REGION: Bounds<f32> = Bounds {
    origin: Point { x: 0.16, y: 0.2 },
    size: Size {
        width: 0.68,
        height: 0.6,
    },
};

/// What a key would take, drawn before anything is taken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Aim {
    /// The whole display in use.
    Screen,
    /// A frame that the hand would draw.
    Region,
}

/// How much of an aim is drawn, and in the color of which place.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sketch {
    pub aim: Aim,
    pub goes_to: Place,
    pub share: f32,
}

/// One display in the coordinates of the desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Display {
    place: Bounds<Pixels>,
    /// Physical pixels, where the platform tells them.
    pixels: Option<Size<f32>>,
    is_in_use: bool,
}

/// All displays, and the windows on the one in use.
///
/// Empty where the platform keeps the displays to itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Displays {
    all: Vec<Display>,
    /// Windows as shares of the display in use. The topmost is first.
    windows: Vec<Bounds<f32>>,
}

impl Displays {
    /// The arrangement as `layout` knows it, or else as the platform tells it.
    pub(super) fn read(layout: &DesktopLayout, window: &Window, cx: &App) -> Self {
        let mut all = layout
            .displays
            .iter()
            .map(|display| {
                let [left, top, width, height] = display.place.map(px);
                let (across, down) = display.pixels;

                Display {
                    place: rect(left, top, width, height),
                    pixels: Some(size(float(across), float(down))),
                    is_in_use: display.is_in_use,
                }
            })
            .collect::<Vec<_>>();

        if all.is_empty() {
            all = of_platform(window, cx);
        }

        all.retain(|display| {
            display.place.size.width > px(1.) && display.place.size.height > px(1.)
        });

        if !all.iter().any(|display| display.is_in_use)
            && let Some(first) = all.first_mut()
        {
            first.is_in_use = true;
        }

        let windows = layout
            .windows
            .iter()
            .map(|&[left, top, width, height]| Bounds::new(point(left, top), size(width, height)))
            .collect();

        Self { all, windows }
    }

    /// Physical pixels of the display that the rulers measure.
    pub(super) fn pixels(&self) -> Option<Size<f32>> {
        self.in_use()?.pixels
    }

    /// Arrange the displays inside `room`, centered, or nowhere if there are none.
    ///
    /// The display in use leaves some air around it, unless `least` has no place on it then.
    pub(super) fn arrange(&self, room: Bounds<Pixels>, least: Size<Pixels>) -> Option<Arrangement> {
        let all = self
            .all
            .iter()
            .map(|display| display.place)
            .reduce(|all, place| all.union(&place))?;
        let in_use = self.in_use()?;
        let own = in_use.place.size;
        let ample = (room.size.width / own.width).min(room.size.height / own.height) * AMPLE;
        let needed = (least.width / own.width).max(least.height / own.height);
        let unit = (room.size.width / all.size.width)
            .min(room.size.height / all.size.height)
            .min(ample.max(needed))
            .min(px(WIDEST) / own.width);
        let extent = all.size.map(|length| length * unit);
        let origin = point(
            room.left() + (room.size.width - extent.width) / 2.,
            room.top() + (room.size.height - extent.height) / 2.,
        );
        let shown = |place: Bounds<Pixels>| {
            Bounds::new(
                Point {
                    x: origin.x + (place.origin.x - all.origin.x) * unit,
                    y: origin.y + (place.origin.y - all.origin.y) * unit,
                },
                place.size.map(|length| length * unit),
            )
        };

        let place_in_use = shown(in_use.place);

        Some(Arrangement {
            in_use: place_in_use,
            pixels: in_use.pixels,
            windows: self
                .windows
                .iter()
                .map(|window| part_of(place_in_use, *window))
                .collect(),
            others: self
                .all
                .iter()
                .filter(|display| !display.is_in_use)
                .map(|display| (shown(display.place), display.pixels))
                .collect(),
        })
    }

    fn in_use(&self) -> Option<&Display> {
        self.all.iter().find(|display| display.is_in_use)
    }
}

/// Displays with their places on the bench.
#[derive(Clone, Debug)]
pub(super) struct Arrangement {
    pub in_use: Bounds<Pixels>,
    pub pixels: Option<Size<f32>>,
    /// Windows on the display in use. The topmost is first.
    windows: Vec<Bounds<Pixels>>,
    others: Vec<(Bounds<Pixels>, Option<Size<f32>>)>,
}

impl Arrangement {
    /// The room that all displays take together.
    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        self.others
            .iter()
            .fold(self.in_use, |all, (place, _)| all.union(place))
    }

    /// The frame that stands for a chosen region. Words on the display have to fit into it.
    pub(super) fn region(&self) -> Bounds<Pixels> {
        part_of(self.in_use, REGION)
    }

    /// Paint the outlines, and what a key would take of the display in use.
    pub(super) fn paint(
        &self,
        sketch: Option<Sketch>,
        t: &Tokens,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (place, pixels) in &self.others {
            paint_outline(*place, t, window);
            paint_size(*place, *pixels, t, window, cx);
        }

        paint_outline(self.in_use, t, window);
        self.paint_windows(t, window);

        if let Some(sketch) = sketch.filter(|sketch| sketch.share > 0.) {
            self.paint_sketch(sketch, t, window);
        }
    }

    /// What a click on the overlay would find. A window hides what lies below it.
    ///
    /// They are surfaces without lines, so that words can stand on them.
    fn paint_windows(&self, t: &Tokens, window: &mut Window) {
        // The line of the display itself stays whole.
        let inside = window.pixel_snap_bounds(self.in_use).dilate(px(-1.));
        let title = window.pixel_snap((inside.size.height * TITLE).max(px(5.)));
        let [surface, bar] = t.drawn_window();

        for place in self.windows.iter().rev() {
            let place = window.pixel_snap_bounds(*place).intersect(&inside);

            if place.size.width < LEAST_WINDOW || place.size.height < LEAST_WINDOW {
                continue;
            }

            // A gap in the color of the display keeps overlapping windows apart.
            let seen = place.dilate(px(-1.));
            let title = title.min(seen.size.height / 3.);
            let top = Corners {
                top_left: CORNER,
                top_right: CORNER,
                ..Corners::default()
            };

            window.paint_quad(fill(place, t.bench_raised).corner_radii(CORNER + px(1.)));
            window.paint_quad(fill(seen, surface).corner_radii(CORNER));
            window.paint_quad(
                fill(rect(seen.left(), seen.top(), seen.size.width, title), bar).corner_radii(top),
            );
        }
    }

    fn paint_sketch(&self, sketch: Sketch, t: &Tokens, window: &mut Window) {
        let Sketch {
            aim,
            goes_to,
            share,
        } = sketch;
        let color = goes_to.frame(t);
        let place = self.in_use;
        let area = match aim {
            Aim::Screen => place,

            // Drawn from its first corner, as the hand would do it.
            Aim::Region => {
                let region = self.region();

                Bounds::new(region.origin, region.size.map(|length| length * share))
            }
        };
        let area = window.pixel_snap_bounds(area);

        if area.size.width < px(2.) || area.size.height < px(2.) {
            return;
        }

        window.paint_quad(fill(area, color.opacity(0.1 * share)));
        frame(area, color.opacity(share), window);
    }
}

/// How large a display has to be for a region with this content.
pub(super) fn around(content: Size<Pixels>) -> Size<Pixels> {
    size(
        content.width / REGION.size.width,
        content.height / REGION.size.height,
    )
}

/// What the toolkit knows about the displays.
fn of_platform(window: &Window, cx: &App) -> Vec<Display> {
    let own = window.display(cx).map(|display| display.id());
    // Whoever presses a key of the bench has the pointer on its display.
    let in_use = own.or_else(|| Some(cx.primary_display()?.id()));
    let scale = window.scale_factor();

    cx.displays()
        .into_iter()
        .map(|display| {
            let place = display.bounds();
            // Only the scale of the display is known on which the window stands.
            let is_known = own == Some(display.id());

            Display {
                place,
                pixels: is_known
                    .then(|| place.size.map(|length| (length / px(1.) * scale).round())),
                is_in_use: in_use == Some(display.id()),
            }
        })
        .collect()
}

/// A part of `place` that is given as shares of it.
fn part_of(place: Bounds<Pixels>, shares: Bounds<f32>) -> Bounds<Pixels> {
    rect(
        place.left() + place.size.width * shares.left(),
        place.top() + place.size.height * shares.top(),
        place.size.width * shares.size.width,
        place.size.height * shares.size.height,
    )
}

fn paint_outline(place: Bounds<Pixels>, t: &Tokens, window: &mut Window) {
    let place = window.pixel_snap_bounds(place);

    window.paint_quad(quad(
        place,
        px(4.),
        t.bench_raised,
        px(1.),
        t.bench_line,
        BorderStyle::Solid,
    ));
}

fn paint_size(
    place: Bounds<Pixels>,
    pixels: Option<Size<f32>>,
    t: &Tokens,
    window: &mut Window,
    cx: &mut App,
) {
    const LINE: Pixels = px(18.);

    let Some(pixels) = pixels else {
        return;
    };
    let mark = Mark {
        size: px(12.),
        weight: gpui_kit::FontWeight::NORMAL,
        color: t.bench_ink_2,
    };
    let extent = words::pixels(whole(pixels.width), whole(pixels.height));
    let line = shape(extent, mark, window);

    if line.width() + px(16.) > place.size.width || LINE > place.size.height {
        return;
    }

    let origin = point(
        place.center().x - line.width() / 2.,
        place.center().y - LINE / 2.,
    );

    text(&line, origin, LINE, window, cx);
}

/// A display of this size at the origin, for places without a platform.
#[cfg(test)]
pub(super) fn one_display(width: u32, height: u32) -> Displays {
    let extent = Size::new(float(width), float(height));

    Displays {
        all: vec![Display {
            place: Bounds::new(point(px(0.), px(0.)), extent.map(px)),
            pixels: Some(extent),
            is_in_use: true,
        }],
        windows: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::size;

    #[test]
    fn a_display_keeps_its_proportions_and_stays_in_its_room() {
        let room = rect(px(100.), px(50.), px(400.), px(400.));
        let displays = one_display(2560, 1600);
        let width_for = |least| {
            let shown = displays.arrange(room, size(least, px(0.))).unwrap().in_use;

            assert_eq!(shown.center(), room.center());
            assert_eq!(shown.size.height, shown.size.width / 1.6);

            shown.size.width
        };

        assert_eq!(width_for(px(200.)), px(320.), "there is air around it");
        assert_eq!(width_for(px(350.)), px(350.), "the words need more");
        assert_eq!(width_for(px(900.)), px(400.), "there is no more");
    }

    #[test]
    fn a_very_large_bench_does_not_fill_with_a_display() {
        let room = rect(px(0.), px(0.), px(3000.), px(2000.));
        let shown = one_display(1920, 1080)
            .arrange(room, Size::default())
            .unwrap();

        assert_eq!(shown.in_use.size.width, px(WIDEST));
    }

    #[test]
    fn windows_lie_on_the_display_in_use_where_they_are_on_the_desktop() {
        let mut displays = one_display(1000, 500);

        displays.windows = vec![Bounds::new(point(0.5, 0.2), size(0.25, 0.4))];

        let room = rect(px(0.), px(0.), px(500.), px(250.));
        let shown = displays.arrange(room, room.size).unwrap();

        assert_eq!(shown.windows, [rect(px(250.), px(50.), px(125.), px(100.))]);
    }

    #[test]
    fn nothing_is_drawn_without_a_list_of_displays() {
        let room = rect(px(0.), px(0.), px(400.), px(400.));

        assert!(Displays::default().arrange(room, room.size).is_none());
    }
}
