//! Lets a list glide when the wheel of a mouse turns by a notch.
//!
//! gpui moves it by the whole notch in one frame, and the eye loses its place.
//! A touchpad reports small steps on its own, and they stay as they are.
//!
//! gpui still does the scrolling itself. This only shows the way there:
//! what gpui has added to the offset becomes the target, and the offset follows it.

use std::time::Instant;

use gpui_kit::DispatchPhase;
use gpui_kit::{
    App, ElementId, Entity, HitboxBehavior, IntoElement, Pixels, RenderOnce, ScrollDelta,
    ScrollEvent, ScrollHandle, Styled as _, Window, canvas, point, px,
};

/// Strength of the spring. One notch is over after about 180 ms.
const PULL: f32 = 36.;
/// Nobody sees a shorter way, so it is over then.
const NEAR: f32 = 0.5;
/// The same for the speed, in pixels per second.
const SLOW: f32 = 30.;

/// A list on its way to where the wheel has sent it.
#[derive(Debug, Default)]
pub(crate) struct Glide {
    /// Where the list was before the wheel turned. The next frame takes that.
    turned: Option<Pixels>,
    course: Option<Course>,
}

/// All lengths are in pixels. Up is positive, as in the offset.
#[derive(Clone, Copy, Debug)]
struct Course {
    at: f32,
    target: f32,
    /// It outlives a notch, so that several of them become one movement.
    speed: f32,
    since: Instant,
}

impl Course {
    /// Go on until `now`, like a spring that does not swing back.
    fn advance(mut self, now: Instant) -> Self {
        let time = now.saturating_duration_since(self.since).as_secs_f32();
        let way = self.at - self.target;
        let drift = PULL.mul_add(way, self.speed);
        let share = (-PULL * time).exp();

        self.at = drift.mul_add(time, way).mul_add(share, self.target);
        self.speed = (-PULL * drift).mul_add(time, self.speed) * share;
        self.since = now;

        self
    }

    const fn is_over(&self) -> bool {
        (self.at - self.target).abs() < NEAR && self.speed.abs() < SLOW
    }
}

impl Glide {
    /// The wheel is about to move the list by a whole notch.
    fn turn(&mut self, offset: Pixels, now: Instant) {
        if self.turned.is_some() {
            return;
        }

        self.turned = Some(offset);

        // The time until the next frame belongs to the way.
        if self.course.is_none() {
            let at = offset / px(1.);

            self.course = Some(Course {
                at,
                target: at,
                speed: 0.,
                since: now,
            });
        }
    }

    /// Where the list has to be now. Nothing if it is there, or if somebody else has moved it.
    fn follow(&mut self, offset: Pixels, lowest: Pixels, now: Instant) -> Option<Pixels> {
        let mut course = self.course?;
        let is_moved = |expected: Pixels| (offset - expected).abs() > px(1.);

        if let Some(before) = self.turned.take() {
            let target = course.target + (offset - before) / px(1.);

            course.target = target.clamp(lowest / px(1.), 0.);
        } else if is_moved(px(course.at)) {
            // The scroll bar, a key, or the page itself. All of them know where to go.
            self.course = None;

            return None;
        }

        let course = course.advance(now);
        let is_over = course.is_over();
        let at = if is_over { course.target } else { course.at };

        self.course = (!is_over).then_some(course);

        Some(px(at))
    }
}

/// The glide of a list with this `id`, one frame further.
///
/// Call it before anything reads the offset of `scroll` in a frame.
pub(crate) fn advance(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Glide> {
    let glide = window.use_keyed_state(id, cx, |_, _| Glide::default());
    let now = cx.background_executor().now();
    let lowest = -scroll.max_offset().y;
    let (at, is_moving) = glide.update(cx, |glide, _| {
        let at = glide.follow(scroll.offset().y, lowest, now);

        (at, glide.course.is_some())
    });

    if let Some(at) = at {
        scroll.set_offset(point(scroll.offset().x, at));
    }

    if is_moving {
        window.request_animation_frame();
    }

    glide
}

/// Watches the wheel over a list. It lies over the list and takes nothing away from it.
pub(crate) fn watch(glide: Entity<Glide>, scroll: ScrollHandle) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                let is_here =
                    phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window);

                if is_here && is_notch(event) && !cx.reduce_motion() {
                    let now = cx.background_executor().now();

                    glide.update(cx, |glide, _| glide.turn(scroll.offset().y, now));
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Both of the above for a list whose content does not depend on its offset.
#[derive(IntoElement)]
pub(crate) struct Wheel {
    pub id: ElementId,
    pub scroll: ScrollHandle,
}

impl RenderOnce for Wheel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let glide = advance(self.id, &self.scroll, window, cx);

        watch(glide, self.scroll)
    }
}

/// Whether a wheel has turned by a notch, and not two fingers a little.
///
/// Windows reports a touchpad like a wheel, but in parts of a line.
fn is_notch(event: &ScrollEvent) -> bool {
    match event.delta {
        ScrollDelta::Lines(lines) => !cfg!(target_os = "windows") || lines.y.fract() == 0.,
        ScrollDelta::Pixels(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const LOWEST: Pixels = px(-1000.);
    const FRAME: Duration = Duration::from_millis(16);

    /// Turn the wheel, and return the places of the list in the frames after it.
    fn play(glide: &mut Glide, from: Pixels, notch: Pixels, now: &mut Instant) -> Vec<Pixels> {
        let mut places = Vec::new();
        let mut at = from;

        glide.turn(at, *now);
        at += notch;

        while glide.course.is_some() {
            *now += FRAME;
            at = glide.follow(at, LOWEST, *now).unwrap();
            places.push(at);
            assert!(places.len() < 60, "it never ends: {places:?}");
        }

        places
    }

    #[test]
    fn a_notch_is_a_short_way_that_ends_where_it_should() {
        let mut now = Instant::now();
        let places = play(&mut Glide::default(), px(-100.), px(-60.), &mut now);

        assert!((8..16).contains(&places.len()), "{places:?}");
        assert!(places.is_sorted_by(|one, next| next <= one), "{places:?}");
        assert!(places[0] < px(-103.), "it begins at once: {places:?}");
        assert_eq!(places.last(), Some(&px(-160.)));
    }

    #[test]
    fn notches_add_up_and_stop_at_the_end() {
        let mut now = Instant::now();
        let mut glide = Glide::default();

        // Two of them in one frame, and one a little later.
        glide.turn(px(0.), now);
        glide.turn(px(-60.), now);
        now += FRAME;

        let first = glide.follow(px(-120.), LOWEST, now).unwrap();

        assert!(first < px(-10.) && first > px(-60.), "{first:?}");
        assert_eq!(
            play(&mut glide, first, px(-60.), &mut now).last(),
            Some(&px(-180.))
        );

        let places = play(&mut glide, px(-980.), px(-60.), &mut now);

        assert_eq!(places.last(), Some(&LOWEST));
    }

    #[test]
    fn whoever_takes_the_scroll_bar_goes_first() {
        let mut now = Instant::now();
        let mut glide = Glide::default();

        glide.turn(px(0.), now);
        now += FRAME;
        assert!(glide.follow(px(-60.), LOWEST, now).is_some());
        assert_eq!(glide.follow(px(-400.), LOWEST, now + FRAME), None);
        assert!(glide.course.is_none());
    }
}
