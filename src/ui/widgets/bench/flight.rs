//! The way of a picture to the bench.
//!
//! A picture that moves keeps the eye, and one that is replaced loses it.
//! A chosen region comes from its place on the screen, a record from the page that showed it.
//! Both lie above the whole window until they have landed.
//! Nothing waits for them: everything on the page can be used meanwhile.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    App, Bounds, ContentMask, Decorations, Pixels, Point, Window, base::TransitionId, point, px,
    size,
};

use crate::{
    app::picture_file::Picture,
    ui::{
        motion::{self, Flown},
        widgets::pose::{Course, Pose},
    },
};

/// The rest of the way is hardly visible, so the rulers may begin.
const NEARLY_THERE: f32 = 0.97;

/// A picture, where the window showed it last, and how it moved there.
#[derive(Clone, Debug)]
pub(crate) struct Arrival {
    pub picture: Picture,
    pub from: Course,
}

/// The way of the picture that lies on the bench next.
#[derive(Clone, Debug)]
pub(super) struct Flight {
    from: Course,
    /// How high the picture hovers at the start. Zero lies on a page.
    lift: f32,
    phase: Phase,
    /// Written while painting: where the picture was in the last frame.
    painted: Rc<Cell<Option<Course>>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    /// The window is not on the screen yet.
    Waiting,
    UnderWay,
    Landed,
}

impl Flight {
    /// A region of the screen. It waits there until somebody can see the window.
    pub(super) fn from_screen(place: Bounds<Pixels>) -> Self {
        let from = Pose {
            frame: place,
            whole: place,
        };

        Self::new(Course::rest(from), 1., Phase::Waiting)
    }

    /// A picture that another page has shown a moment ago.
    pub(super) fn from_page(from: Course) -> Self {
        Self::new(from, 0., Phase::UnderWay)
    }

    fn new(from: Course, lift: f32, phase: Phase) -> Self {
        Self {
            from,
            lift,
            phase,
            painted: Rc::default(),
        }
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.phase == Phase::Waiting
    }

    /// Set off with the next frame. It does nothing to a picture that is already moving.
    pub(super) const fn set_off(&mut self) {
        if matches!(self.phase, Phase::Waiting) {
            self.phase = Phase::UnderWay;
        }
    }

    /// Put the picture into its place at once.
    pub(super) fn land(&mut self) {
        self.phase = Phase::Landed;
        self.painted.set(None);
    }

    /// Move on. Call it once in every frame.
    ///
    /// Returns how much of the way is done, or `None` as soon as the picture has landed.
    pub(super) fn advance(
        &mut self,
        id: impl Into<TransitionId>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Flown> {
        if cx.reduce_motion() {
            self.land();
        }

        let flown = match self.phase {
            Phase::Waiting => Flown::default(),
            Phase::UnderWay => motion::fly(id, window, cx),
            Phase::Landed => return None,
        };

        if flown.share >= 1. {
            self.land();

            return None;
        }

        Some(flown)
    }

    /// The picture as it was in the last frame, while it is on its way.
    pub(super) fn painted(&self) -> Option<Course> {
        self.painted.get()
    }

    /// Paint the picture above everything else, on its way to `area`.
    ///
    /// Its file may be decoded on the way. The better picture then goes on where the other was.
    pub(super) fn paint(
        &self,
        picture: &Picture,
        area: Bounds<Pixels>,
        flown: Flown,
        window: &mut Window,
        cx: &App,
    ) {
        let surface = surface(window);
        let course = self.course(picture, area, flown, surface);
        let mask = Some(ContentMask { bounds: surface });

        window.with_content_mask(mask, |window| {
            course
                .at
                .paint_sheet(picture, self.lift * (1. - flown.share), window, cx);
        });
        self.painted.set(Some(course));
    }

    fn course(
        &self,
        picture: &Picture,
        area: Bounds<Pixels>,
        flown: Flown,
        surface: Bounds<Pixels>,
    ) -> Course {
        let by = approach(self.from.at, surface);

        self.from
            .map(|pose| pose.moved(by).of(picture))
            .toward(&Pose::bench(picture, area), flown)
    }
}

/// Whether the rulers can take the measure of a picture that is this far.
pub(super) fn is_in_reach(flown: Option<Flown>) -> bool {
    flown.is_none_or(|flown| flown.share >= NEARLY_THERE)
}

/// A far region begins at the edge of the window, or it would travel unseen.
///
/// Returns how far it has to be moved for that.
fn approach(from: Pose, surface: Bounds<Pixels>) -> Point<Pixels> {
    let Bounds { origin, size } = from.frame;
    let near = Point {
        x: origin.x.clamp(surface.left() - size.width, surface.right()),
        y: origin
            .y
            .clamp(surface.top() - size.height, surface.bottom()),
    };

    near - origin
}

/// The part of the window that is not a transparent margin for its shadow.
fn surface(window: &Window) -> Bounds<Pixels> {
    let whole = Bounds::new(Point::default(), window.viewport_size());

    match (window.window_decorations(), window.client_inset()) {
        (Decorations::Client { tiling }, Some(margin)) => {
            let side = |is_tiled: bool| if is_tiled { px(0.) } else { margin };
            let (left, top) = (side(tiling.left), side(tiling.top));

            Bounds::new(
                point(left, top),
                size(
                    whole.size.width - left - side(tiling.right),
                    whole.size.height - top - side(tiling.bottom),
                ),
            )
        }

        _ => whole,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn a_picture_starts_where_it_was_and_ends_on_the_bench() {
        let window = area(0., 0., 1000., 680.);
        let from = area(-120., 40., 400., 300.);
        let bench = area(300., 200., 200., 150.);
        let picture = Picture::sample(400, 300);
        let flight = Flight::from_screen(from);
        let place = |share| {
            let flown = Flown { share, speed: 0. };

            flight.course(&picture, bench, flown, window).at.frame
        };

        assert_eq!(place(0.), from);
        assert_eq!(place(0.5), area(90., 120., 300., 225.));
        assert_eq!(place(1.), bench);
    }

    #[test]
    fn a_far_region_starts_at_the_edge_of_the_window() {
        let window = area(0., 0., 1000., 680.);
        let bench = area(300., 200., 200., 150.);
        let picture = Picture::sample(400, 300);
        let start = |from| {
            let pose = Flight::from_screen(from)
                .course(&picture, bench, Flown::default(), window)
                .at;

            assert_eq!(pose.frame, pose.whole);

            pose.frame
        };

        assert_eq!(
            start(area(-2500., 40., 400., 300.)),
            area(-400., 40., 400., 300.)
        );
        assert_eq!(
            start(area(200., 1900., 400., 300.)),
            area(200., 680., 400., 300.)
        );
    }

    #[test]
    fn the_whole_picture_goes_on_where_its_top_was() {
        let window = area(0., 0., 1000., 680.);
        let bench = area(300., 20., 50., 500.);
        let whole = Picture::sample(100, 1000);
        let mut top = whole.clone();

        top.is_cut = true;

        let from = Pose::thumbnail(top.kept(), area(20., 90., 56., 38.));
        let flight = Flight::from_page(Course::rest(from));
        let halfway = Flown {
            share: 0.5,
            speed: 0.,
        };
        let before = flight.course(&top, bench, halfway, window).at;
        let after = flight.course(&whole, bench, halfway, window).at;

        assert_eq!(after.frame, before.frame);
        assert_eq!(after.whole.origin, before.whole.origin);
        assert_eq!(after.whole.size.width, before.whole.size.width);
        assert_eq!(after.whole.size.height, before.whole.size.height * 5.);
    }
}
