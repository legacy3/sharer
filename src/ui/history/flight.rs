//! Pictures that travel when the page arranges them anew.
//!
//! The eye keeps a picture that moves, and loses one that is replaced.
//! Nothing waits for a picture on its way: every control works from the first frame.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use gpui_kit::{
    App, Bounds, ContentMask, ElementId, IntoElement, ParentElement as _, Pixels, Styled as _,
    Window, canvas, div,
};

use super::record::Record;
use crate::{
    app::picture_file::Picture,
    ui::{
        motion::{self, Flown},
        widgets::{
            bench::Arrival,
            pose::{Course, Pose},
        },
    },
};

/// Where a picture can stand on this page.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Spot {
    /// Large beside the list.
    Readout,
    /// In a row or on a shelf.
    Small,
}

type Places = Rc<RefCell<BTreeMap<(i64, Spot), Bounds<Pixels>>>>;

/// How the pictures get to their new places.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Cause {
    /// From row to shelf or back, within the list.
    #[default]
    Rearranged,
    /// From the bench of the Capture page.
    Returned,
}

/// One picture on its way.
#[derive(Clone, Debug)]
struct Flight {
    picture: Picture,
    from: Course,
}

/// Knows where the pictures are, and paints those that are on their way.
#[derive(Debug, Default)]
pub(super) struct Flights {
    /// Written while the page is laid out: the places of the last frame.
    places: Places,
    /// The pictures on their way as they were painted last.
    painted: Rc<RefCell<BTreeMap<i64, Course>>>,
    moving: BTreeMap<i64, Flight>,
    cause: Cause,
    /// The record whose picture is also shown large beside the list.
    large: Option<i64>,
    /// Counts the flights, so that each has its own animation.
    serial: u64,
    flown: Flown,
}

impl Flights {
    /// Whether another part of the page has to leave this place empty.
    pub(super) fn is_away(&self, entry_id: i64, spot: Spot) -> bool {
        self.moving.contains_key(&entry_id) && self.target(entry_id) == spot
    }

    /// How far a new arrangement has come. The words of the list appear with it.
    pub(super) fn arranged(&self) -> f32 {
        if self.moving.is_empty() || self.cause == Cause::Returned {
            1.
        } else {
            self.flown.share
        }
    }

    /// Lies over a picture and tells where that is.
    pub(super) fn place(&self, entry_id: i64, spot: Spot) -> impl IntoElement + use<> {
        let places = Rc::clone(&self.places);

        canvas(
            move |bounds, _, _| {
                places.borrow_mut().insert((entry_id, spot), bounds);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// Where this picture can be seen best, also while it is on its way.
    pub(super) fn largest(&self, entry_id: i64, picture: &Picture) -> Option<Course> {
        let places = self.places.borrow();

        [Spot::Readout, Spot::Small].into_iter().find_map(|spot| {
            if self.is_away(entry_id, spot) {
                return self.last_course(entry_id);
            }

            places
                .get(&(entry_id, spot))
                .filter(|place| !place.is_empty())
                .map(|place| Course::rest(pose_in(picture, *place, spot)))
        })
    }

    /// The page is laid out anew. Every picture tells its place again.
    pub(super) fn forget_places(&self) {
        self.places.borrow_mut().clear();
    }

    /// Move the small pictures from where they are now to where they will be.
    pub(super) fn rearrange(&mut self, records: &[Record], cx: &App) {
        let places = self.places.borrow();
        let moving = records
            .iter()
            .filter_map(|record| {
                let picture = record.picture.clone()?;
                // One that is still on its way turns around where it is.
                let from = self.last_course(record.id).or_else(|| {
                    let place = places.get(&(record.id, Spot::Small))?;

                    Some(Course::rest(Pose::thumbnail(picture.kept(), *place)))
                })?;

                Some((record.id, Flight { picture, from }))
            })
            .collect::<BTreeMap<_, _>>();

        drop(places);
        self.start(moving, Cause::Rearranged, cx);
    }

    /// Take the picture that another page showed last.
    pub(super) fn receive(&mut self, entry_id: i64, arrival: Arrival, cx: &App) {
        let Arrival { picture, from } = arrival;

        self.start(
            BTreeMap::from([(entry_id, Flight { picture, from })]),
            Cause::Returned,
            cx,
        );
    }

    /// Put every picture into its place at once.
    pub(super) fn land(&mut self) {
        self.moving.clear();
        self.painted.borrow_mut().clear();
    }

    /// Go on for one frame. Nothing moves before the records are there.
    ///
    /// `large` is the record whose picture is shown beside the list as well.
    pub(super) fn advance(
        &mut self,
        large: Option<i64>,
        is_ready: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.large = large;

        if self.moving.is_empty() || !is_ready {
            return;
        }

        let id = ElementId::NamedInteger("history-flight".into(), self.serial);

        self.flown = match self.cause {
            Cause::Rearranged => Flown {
                share: motion::pass(id, motion::REVEAL, window, cx),
                speed: 0.,
            },

            Cause::Returned => motion::fly(id, window, cx),
        };

        if self.flown.share >= 1. {
            self.land();
        }
    }

    /// Paint the pictures on their way. Those between rows and shelves stay inside of `list`.
    pub(super) fn layer(&self, list: Bounds<Pixels>) -> Option<impl IntoElement + use<>> {
        /// A picture without a new place is gone after this share of the way.
        const LEAVING: f32 = 0.4;

        if self.moving.is_empty() {
            return None;
        }

        let fading = (1. - self.flown.share / LEAVING).max(0.);

        Some(
            div()
                .absolute()
                .inset_0()
                .child(self.painter(false, list).opacity(fading))
                .child(self.painter(true, list)),
        )
    }

    /// Paints either the pictures that have a new place, or the others where they were.
    fn painter(&self, has_place: bool, list: Bounds<Pixels>) -> gpui_kit::Div {
        let flown = self.flown;
        let is_returning = self.cause == Cause::Returned;
        let mask = (!is_returning).then_some(ContentMask { bounds: list });
        let places = Rc::clone(&self.places);
        let painted = Rc::clone(&self.painted);
        let moving = self
            .moving
            .iter()
            .map(|(id, flight)| (*id, self.target(*id), flight.clone()))
            .collect::<Vec<_>>();
        let paint = move |_, (), window: &mut Window, cx: &mut App| {
            let places = places.borrow();
            let mut painted = painted.borrow_mut();

            window.with_content_mask(mask, |window| {
                for (id, spot, Flight { picture, from }) in &moving {
                    let place = places.get(&(*id, *spot)).filter(|place| !place.is_empty());

                    if place.is_some() != has_place {
                        continue;
                    }

                    let to = place.map(|place| pose_in(picture, *place, *spot));
                    let course = match to {
                        Some(to) if is_returning => from.toward(&to, flown),
                        Some(to) => Course::rest(from.at.toward(&to, flown.share)),
                        None => Course::rest(from.at),
                    };

                    if is_returning {
                        course.at.paint_sheet(picture, 0., window, cx);
                    } else {
                        course.at.paint(picture, window);
                    }

                    painted.insert(*id, course);
                }
            });
        };

        div()
            .absolute()
            .inset_0()
            .child(canvas(|_, _, _| (), paint).size_full())
    }

    /// A picture on its way as it was painted last, or as it begins.
    fn last_course(&self, entry_id: i64) -> Option<Course> {
        self.painted
            .borrow()
            .get(&entry_id)
            .copied()
            .or_else(|| self.moving.get(&entry_id).map(|flight| flight.from))
    }

    /// The place that a picture goes to. The large one beside the list is easier to follow.
    fn target(&self, entry_id: i64) -> Spot {
        if self.cause == Cause::Returned && self.large == Some(entry_id) {
            Spot::Readout
        } else {
            Spot::Small
        }
    }

    fn start(&mut self, moving: BTreeMap<i64, Flight>, cause: Cause, cx: &App) {
        self.land();

        if cx.reduce_motion() {
            return;
        }

        self.moving = moving;
        self.cause = cause;
        self.serial = self.serial.wrapping_add(1);
        self.flown = Flown::default();
    }
}

fn pose_in(picture: &Picture, place: Bounds<Pixels>, spot: Spot) -> Pose {
    match spot {
        Spot::Readout => Pose::bench(picture, place),
        Spot::Small => Pose::thumbnail(picture.kept(), place),
    }
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use gpui_kit::{TestAppContext, point, px, size};

    use super::*;

    fn flight() -> Flight {
        let picture = Picture::sample(640, 400);
        let place = Bounds::new(point(px(0.), px(0.)), size(px(56.), px(38.)));

        Flight {
            from: Course::rest(Pose::thumbnail(picture.kept(), place)),
            picture,
        }
    }

    #[gpui_kit::test]
    fn a_picture_on_its_way_is_painted_only_once(cx: &mut TestAppContext) {
        let mut flights = Flights::default();

        // Between the two views it is seen in the list, and the large one stays.
        cx.update(|cx| {
            cx.set_reduce_motion(false);
            flights.start(BTreeMap::from([(7, flight())]), Cause::Rearranged, cx);
        });
        assert!(flights.is_away(7, Spot::Small));
        assert!(!flights.is_away(7, Spot::Readout));
        assert!(!flights.is_away(8, Spot::Small));

        flights.land();
        assert!(!flights.is_away(7, Spot::Small));

        // From the Capture page it goes to the large one if there is one.
        flights.large = Some(7);
        cx.update(|cx| flights.start(BTreeMap::from([(7, flight())]), Cause::Returned, cx));
        assert!(flights.is_away(7, Spot::Readout));
        assert!(!flights.is_away(7, Spot::Small));
    }

    #[gpui_kit::test]
    fn a_picture_that_turns_around_leaves_from_where_it_is(cx: &mut TestAppContext) {
        let mut flights = Flights::default();
        let Flight { picture, from } = flight();
        let row = Bounds::new(point(px(20.), px(90.)), size(px(56.), px(38.)));
        let half = from.toward(&Pose::thumbnail(picture.kept(), row), Flown::after(0.2));

        flights.places.borrow_mut().insert((7, Spot::Small), row);
        cx.update(|cx| {
            cx.set_reduce_motion(false);
            flights.start(BTreeMap::from([(7, flight())]), Cause::Returned, cx);
        });

        // Its new place is known, and it has not been there yet.
        assert_eq!(flights.largest(7, &picture), Some(from));
        flights.painted.borrow_mut().insert(7, half);
        assert_eq!(flights.largest(7, &picture), Some(half));

        flights.land();
        assert_eq!(
            flights.largest(7, &picture),
            Some(Course::rest(Pose::thumbnail(picture.kept(), row)))
        );
    }
}
