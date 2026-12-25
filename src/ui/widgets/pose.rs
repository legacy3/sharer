//! How a picture lies on the page, and what is seen of it.
//!
//! Thumbnails, benches, and pictures on their way share this.
//! So nothing jumps when one of them takes a picture over from another.

use std::sync::Arc;

use gpui_kit::{App, Bounds, BoxShadow, Corners, Pixels, Point, Window, fill, point, px, size};

use crate::{
    app::picture_file::Picture,
    ui::{
        motion::Flown,
        number::float,
        theme::{Palette as _, sheet_shadow},
    },
};

/// A picture may lose a third of its width to fill the frame.
///
/// A screenshot rarely loses more.
const LEAST_WIDTH_FILLED: f32 = 0.66;
/// A wider picture is shown as a whole, like that of a button.
///
/// Its middle alone would be a piece of a word.
/// It is reduced until it covers only this share of the height.
const LEAST_HEIGHT: f32 = 0.33;
/// A banner would become a thin line, so half of its width is enough.
const LEAST_WIDTH: f32 = 0.5;

/// The place of a picture in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    /// What can be seen.
    pub frame: Bounds<Pixels>,
    /// All of the picture. What lies outside of the frame is cut off.
    pub whole: Bounds<Pixels>,
}

impl Pose {
    /// All of the picture in an area that has its proportions.
    pub(crate) fn bench(picture: &Picture, area: Bounds<Pixels>) -> Self {
        let pose = Self {
            frame: area,
            whole: area,
        };

        // Of a very tall picture there may be only the top.
        if picture.is_cut {
            pose.of(picture)
        } else {
            pose
        }
    }

    /// The picture in a small frame, so that it can be recognized at a glance.
    ///
    /// It fills the frame where it is large enough, and it is never enlarged.
    /// Too high a picture shows its top, which says more about a page or a window than its middle.
    pub(crate) fn thumbnail((width, height): (u32, u32), frame: Bounds<Pixels>) -> Self {
        let natural = size(px(float(width.max(1))), px(float(height.max(1))));
        let across = frame.size.width / natural.width;
        let down = frame.size.height / natural.height;
        let fills = across >= down * LEAST_WIDTH_FILLED;
        let share = if fills {
            across.max(down)
        } else {
            across.max((down * LEAST_HEIGHT).min(across / LEAST_WIDTH))
        };
        let share = share.min(1.);
        let extent = natural.map(|length| length * share);
        let mut origin = point(
            frame.center().x - extent.width / 2.,
            frame.center().y - extent.height / 2.,
        );

        origin.y = origin.y.max(frame.origin.y);

        let whole = Bounds::new(origin, extent);

        Self {
            frame: frame.intersect(&whole),
            whole,
        }
    }

    /// The same place for another copy, of which more or less was kept.
    pub(crate) fn of(mut self, picture: &Picture) -> Self {
        let (width, height) = picture.kept();

        self.whole.size.height = self.whole.size.width * (float(height) / float(width.max(1)));
        self
    }

    /// The same picture in another place.
    pub(crate) fn moved(mut self, by: Point<Pixels>) -> Self {
        self.frame.origin += by;
        self.whole.origin += by;
        self
    }

    /// A place on the way to another one. A share of zero is this one.
    pub(crate) fn toward(&self, to: &Self, share: f32) -> Self {
        Self {
            frame: between(self.frame, to.frame, share),
            whole: between(self.whole, to.whole, share),
        }
    }

    /// Paint the picture as a sheet of paper.
    ///
    /// A `lift` of zero lies on the page, and one hovers high above it.
    pub(crate) fn paint_sheet(&self, picture: &Picture, lift: f32, window: &mut Window, cx: &App) {
        let t = cx.tk();
        let hovering = t.float_shadow().into_iter().map(|shadow| BoxShadow {
            color: shadow.color.opacity(lift),
            ..shadow
        });
        let shadows = hovering
            .filter(|_| lift > 0.)
            .chain(sheet_shadow())
            .collect::<Vec<_>>();

        window.paint_drop_shadows(self.frame, Corners::default(), &shadows);

        // The rest of a very tall picture comes with the file itself.
        if picture.is_cut {
            window.paint_quad(fill(self.frame, t.bench_raised));
        }

        self.paint(picture, window);
    }

    /// Paint the picture there with as many pixels as can be seen.
    pub(crate) fn paint(&self, picture: &Picture, window: &mut Window) {
        let physical = self.whole.size.width / px(1.) * window.scale_factor();
        let pixels = Arc::clone(picture.for_width(physical));

        // A picture that does not fit into the memory of the graphics card is left out.
        let _ = window.paint_image(self.frame, self.whole, Corners::default(), pixels, 0, false);
    }

    /// Move on by a share of the way between two other places.
    fn along(&self, (from, to): (&Self, &Self), share: f32) -> Self {
        Self {
            frame: beyond(self.frame, (from.frame, to.frame), share),
            whole: beyond(self.whole, (from.whole, to.whole), share),
        }
    }
}

/// A picture under way, which may be sent to another place at any time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Course {
    /// Where the picture is.
    pub at: Pose,
    /// Where its speed alone would take it in one beat of the spring.
    ahead: Pose,
}

impl Course {
    /// A picture that does not move.
    pub(crate) const fn rest(at: Pose) -> Self {
        Self { at, ahead: at }
    }

    /// The same movement in other places.
    pub(crate) fn map(self, change: impl Fn(Pose) -> Pose) -> Self {
        Self {
            at: change(self.at),
            ahead: change(self.ahead),
        }
    }

    /// The course after this part of the way to a place.
    ///
    /// The picture keeps the speed that it begins with, and the spring turns it around.
    pub(crate) fn toward(&self, to: &Pose, Flown { share, speed }: Flown) -> Self {
        let (way, swing) = ((&self.at, to), (&self.at, &self.ahead));
        let at = self.at.toward(to, share).along(swing, speed);
        let swing_left = speed.mul_add(-2., 1. - share);

        Self {
            at,
            ahead: at.along(way, speed).along(swing, swing_left),
        }
    }
}

fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, share: f32) -> Bounds<Pixels> {
    beyond(from, (from, to), share)
}

/// Move bounds by a share of the way between two others.
fn beyond(
    start: Bounds<Pixels>,
    (from, to): (Bounds<Pixels>, Bounds<Pixels>),
    share: f32,
) -> Bounds<Pixels> {
    let add = |start: Pixels, from: Pixels, to: Pixels| start + (to - from) * share;

    Bounds::new(
        point(
            add(start.origin.x, from.origin.x, to.origin.x),
            add(start.origin.y, from.origin.y, to.origin.y),
        ),
        size(
            add(start.size.width, from.size.width, to.size.width),
            add(start.size.height, from.size.height, to.size.height),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Bounds<Pixels> {
        Bounds::new(point(px(10.), px(20.)), size(px(56.), px(38.)))
    }

    #[test]
    fn a_picture_fills_a_small_frame() {
        let pose = Pose::thumbnail((1920, 1080), frame());

        assert_eq!(pose.frame, frame());
        assert!(pose.whole.size.width > px(56.));
        assert_eq!(pose.whole.center(), frame().center());
    }

    #[test]
    fn a_tall_picture_shows_its_top() {
        let pose = Pose::thumbnail((100, 400), frame());

        assert_eq!(pose.frame, frame());
        assert_eq!(pose.whole.origin, frame().origin);
        assert_eq!(pose.whole.size, size(px(56.), px(224.)));
    }

    #[test]
    fn a_small_picture_is_not_enlarged() {
        let pose = Pose::thumbnail((16, 16), frame());

        assert_eq!(pose.frame.size, size(px(16.), px(16.)));
        assert_eq!(pose.frame, pose.whole);
        assert_eq!(pose.frame.center(), frame().center());
    }

    #[test]
    fn a_wide_picture_is_not_cut_to_a_piece_of_a_word() {
        let pose = Pose::thumbnail((180, 64), frame());

        assert!((pose.whole.size.width - px(56.)).abs() < px(0.01));
        assert!((pose.whole.size.height - px(20.)).abs() < px(0.1));
        assert_eq!(pose.whole.center(), frame().center());
    }

    #[test]
    fn half_of_a_very_wide_picture_can_be_seen() {
        let pose = Pose::thumbnail((2000, 100), frame());

        assert_eq!(pose.whole.size.width, px(112.));
        assert_eq!(pose.frame.size.width, px(56.));
        assert!(pose.frame.size.height < px(6.));
    }

    #[test]
    fn a_picture_whose_end_was_left_out_begins_at_the_top_of_the_bench() {
        let mut picture = Picture::sample(100, 1000);

        picture.is_cut = true;

        let area = Bounds::new(point(px(5.), px(5.)), size(px(40.), px(400.)));
        let pose = Pose::bench(&picture, area);

        assert_eq!(pose.frame, area);
        assert_eq!(pose.whole.origin, area.origin);
        assert_eq!(pose.whole.size, size(px(40.), px(80.)));
    }

    /// Where the left edge is after a part of the time on the way to a place.
    fn left_after(time: f32, from: Course, to: Pose) -> f32 {
        from.toward(&to, Flown::after(time)).at.frame.left() / px(1.)
    }

    #[test]
    fn a_picture_that_turns_around_keeps_its_speed() {
        const MOMENT: f32 = 0.001;

        let place = |left| {
            let frame = Bounds::new(point(px(left), px(20.)), size(px(56.), px(38.)));

            Pose {
                frame,
                whole: frame,
            }
        };
        let (start, end) = (place(0.), place(1000.));
        let way = Course::rest(start);
        let turned = way.toward(&end, Flown::after(0.2));
        let here = left_after(0., turned, start);
        let before = here - left_after(0.2 - MOMENT, way, end);
        let after = left_after(MOMENT, turned, start) - here;

        assert!(before > 1., "{before}");
        assert!((after - before).abs() < before * 0.05, "{before}, {after}");

        // It swings a little further, and comes back without passing a place.
        let farthest = left_after(0.065, turned, start);

        assert!(here < farthest && farthest < 1000., "{here}, {farthest}");
        assert!(left_after(0.4, turned, start) < here);
        assert!(left_after(0.9, turned, start) > 0.);
        assert_eq!(turned.toward(&start, Flown::after(1.)), Course::rest(start));

        // The speed is also right for one that turns around twice.
        let twice = turned.toward(&start, Flown::after(0.13));
        let here = left_after(0., twice, end);
        let before = here - left_after(0.13 - MOMENT, turned, start);
        let after = left_after(MOMENT, twice, end) - here;

        assert!(before < -1., "{before}");
        assert!((after - before).abs() < 0.3, "{before}, {after}");
    }

    #[test]
    fn the_way_begins_and_ends_exactly_at_its_places() {
        let from = Pose::thumbnail((100, 400), frame());
        let to = Pose::bench(
            &Picture::sample(100, 400),
            Bounds::new(point(px(100.), px(80.)), size(px(100.), px(400.))),
        );

        assert_eq!(from.toward(&to, 0.), from);
        assert_eq!(from.toward(&to, 1.), to);
    }
}
