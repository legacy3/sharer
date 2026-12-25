//! Every duration, easing, and spring of the product.
//!
//! All helpers go through the motion layer of gpui-kit.
//! It takes the end state at once when the system asks for reduced motion.
//! It stops asking for frames as soon as nothing moves any more.

use std::time::{Duration, Instant};

use gpui_kit::{
    App, Context, ElementId, Hsla, Pixels, Rgba, SharedString, Task, Window,
    base::{self, Easing, Presence, PresenceSample, Spring, Transition, TransitionId},
    component::MotionTokens,
};

/// Controls that answer a press, and the desktop that steps back behind the region overlay.
pub(crate) const FAST: Duration = Duration::from_millis(110);
/// Small things that change in place: hints, hover states, single marks.
pub(crate) const QUICK: Duration = Duration::from_millis(170);
/// Areas that open or close, and colors that change their meaning.
pub(crate) const REVEAL: Duration = Duration::from_millis(220);
/// One column pushes another one away.
pub(crate) const PUSH: Duration = Duration::from_millis(340);
/// The finished setup hands the window over to the first page.
pub(crate) const HANDOVER: Duration = Duration::from_millis(520);
/// How long "Copied" stays readable.
pub(crate) const CONFIRM: Duration = Duration::from_millis(1600);
/// The time that is left for a link is read this often. Its words change every minute at most.
pub(crate) const EXPIRY: Duration = Duration::from_secs(15);
/// Writing a capture takes less than this in most cases.
pub(crate) const MOMENT: Duration = Duration::from_millis(250);
/// Most answers come sooner. Until then nothing says that anybody waits.
const PATIENCE: Duration = Duration::from_millis(400);
/// How long a light needs for its way along something that waits.
const ROUND: Duration = Duration::from_millis(1200);
/// A picture travels to another page, or from the screen to the bench.
///
/// It moves like on a spring, so most of the way is done after a third of this time.
const FLIGHT: Duration = Duration::from_millis(414);
/// The rulers take the measure of a new capture, and then set their flags.
const TAKE_MEASURE: Duration = Duration::from_millis(620);

/// Selection marks that glide: page navigation, segments, settings navigation.
const GLIDE: Spring = Spring::new(Duration::from_millis(260))
    .with_damping(0.86)
    .with_epsilon(0.1);
/// Upload progress between two reports.
const FOLLOW: Spring = Spring::new(Duration::from_millis(240)).with_epsilon(0.001);

/// Ask the system again whether things may move.
///
/// Windows and macOS do not say when that changes, and `ShareR` runs for days.
/// Call it before something appears that somebody has not seen for a while.
pub(crate) fn follow_system(cx: &mut App) {
    base::apply_system_reduce_motion(cx);
}

/// The name of something that moves, for example the switch of one row of many.
pub(crate) fn motion_id(channel: &'static str, of: &'static str) -> ElementId {
    ElementId::from((ElementId::from(channel), SharedString::from(of)))
}

/// When a [`Pulse`] redraws.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Beat {
    Every(Duration),
    /// With every whole second that has passed since then, and not in between.
    SecondsSince(Instant),
}

impl Beat {
    /// The time until the next one.
    fn pause(self) -> Duration {
        /// Timers are not exact, and one that is early would show the last second again.
        const LATE: Duration = Duration::from_millis(5);
        const SECOND: Duration = Duration::from_secs(1);

        match self {
            Self::Every(interval) => interval,

            Self::SecondsSince(start) => {
                let passed = Duration::from_nanos(start.elapsed().subsec_nanos().into());

                SECOND.saturating_sub(passed) + LATE
            }
        }
    }
}

/// Redraws a view while something in it follows the time.
///
/// The controller reports nothing while a recording runs, because nothing changes for it.
/// Keep a pulse in the view and set it on every render. Dropping the view stops it.
#[derive(Debug, Default)]
pub(crate) struct Pulse {
    beat: Option<Beat>,
    task: Option<Task<()>>,
}

impl Pulse {
    /// Redraw with this beat from now on, or stop.
    pub(crate) fn set<V>(&mut self, beat: Option<Beat>, cx: &Context<V>)
    where
        V: 'static,
    {
        if self.beat == beat {
            return;
        }

        self.beat = beat;
        self.task = beat.map(|beat| {
            cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor().timer(beat.pause()).await;

                    if view.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
        });
    }
}

/// Keeps a view from naming work that is mostly over before anybody could read it.
///
/// Words and buttons that change twice within a few frames look like a fault.
/// Keep it in the view, and let it follow the work whenever the controller has changed.
#[derive(Debug, Default)]
pub(crate) struct Restraint {
    /// When the running work is worth a word.
    due: Option<Instant>,
    wake: Option<Task<()>>,
}

impl Restraint {
    /// `is_short` tells whether something runs that is mostly over in a moment.
    pub(crate) fn follow<V>(&mut self, is_short: bool, cx: &Context<V>)
    where
        V: 'static,
    {
        if !is_short {
            *self = Self::default();
        } else if self.due.is_none() {
            self.due = Some(cx.background_executor().now() + MOMENT);
            self.wake = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(MOMENT).await;

                // The window may be closed by now.
                let _ = view.update(cx, |_, cx| cx.notify());
            }));
        }
    }

    /// Whether the work has only just begun.
    pub(crate) fn holds(&self, cx: &App) -> bool {
        self.due
            .is_some_and(|due| cx.background_executor().now() < due)
    }
}

/// How far a picture has come on the way to its new place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Flown {
    /// Goes from zero to one, and the place itself may move meanwhile.
    pub share: f32,
    /// What would be added to the share in one beat of the spring.
    pub speed: f32,
}

impl Flown {
    /// So many beats of the spring are left to it.
    const SWINGS: f32 = 6.5;
    /// The last hundredth of the way takes so many beats more, at an even speed.
    ///
    /// The spring alone would creep there, by less than a pixel in a frame.
    /// The intervals between two steps would be uneven, and the picture would seem to tremble.
    const LANDS: f32 = (1. + Self::SWINGS) / Self::SWINGS;

    /// This part of the time is over. The spring does not swing beyond its end.
    pub(crate) fn after(time: f32) -> Self {
        if time >= 1. {
            return Self {
                share: 1.,
                speed: 0.,
            };
        }

        let beats = time * (Self::SWINGS + Self::LANDS);
        let swings = beats.min(Self::SWINGS);
        let landing = 1. - (beats - swings) / Self::LANDS;
        let left = (-swings).exp() * landing;

        Self {
            share: left.mul_add(-(1. + swings), 1.),
            speed: swings * left,
        }
    }
}

/// The way of one picture to its new place, once for every id.
///
/// The first frame still shows the picture where it was.
pub(crate) fn fly(id: impl Into<TransitionId>, window: &mut Window, cx: &mut App) -> Flown {
    let time = Presence::new(id, true)
        .transition(Transition::new(FLIGHT).easing(Easing::Linear))
        .sample(window, cx)
        .progress;

    Flown::after(time)
}

/// Quick start, long settle: everything that enters.
pub(crate) fn enter() -> Easing {
    curve(0.16, 1.0, 0.3, 1.0)
}

/// Even start and end: two things that trade places.
pub(crate) fn exchange() -> Easing {
    curve(0.3, 0.0, 0.1, 1.0)
}

/// Move a selection mark to its new position.
pub(crate) fn glide(
    id: impl Into<TransitionId>,
    to: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    base::spring(id, to, GLIDE, window, cx)
}

/// Smooth the steps in which progress is reported.
pub(crate) fn follow(
    id: impl Into<TransitionId>,
    to: f32,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    base::spring(id, to, FOLLOW, window, cx)
}

/// Zero to one when something appears, back to zero before it is removed.
pub(crate) fn presence(
    id: impl Into<TransitionId>,
    present: bool,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> PresenceSample {
    Presence::new(id, present)
        .transition(Transition::new(duration).easing(enter()))
        .sample(window, cx)
}

/// Measure a new capture from zero to one: first the extents, then the flags.
///
/// The pull is even, so that the eye can follow the measuring edge.
pub(crate) fn take_measure(
    id: impl Into<TransitionId>,
    present: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    Presence::new(id, present)
        .transition(Transition::new(TAKE_MEASURE).easing(curve(0.35, 0.1, 0.25, 1.0)))
        .sample(window, cx)
        .progress
}

/// From zero to one, once for every id.
///
/// For things that take other places, and for marks that fade.
pub(crate) fn pass(
    id: impl Into<TransitionId>,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    Presence::new(id, true)
        .transition(Transition::new(duration).easing(exchange()))
        .sample(window, cx)
        .progress
}

/// Ease a share or an opacity to its new value.
pub(crate) fn ease(
    id: impl Into<TransitionId>,
    to: f32,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    base::transition(
        id,
        to,
        Transition::new(duration).easing(exchange()),
        window,
        cx,
    )
}

/// Which of several things at one place is shown now, and how visible it is.
///
/// The old one leaves before the new one comes, so nobody reads the two on top of each other.
/// Somebody who changes their mind on the way gets back what is still there.
pub(crate) fn swap<T>(id: &'static str, next: T, window: &mut Window, cx: &mut App) -> (T, f32)
where
    T: Clone + PartialEq + 'static,
{
    let half = QUICK / 2;
    let shown = window.use_keyed_state(id, cx, |_, _| next.clone());
    let leaves = *shown.read(cx) != next;
    let share = ease(
        (id, "share"),
        if leaves { 0. } else { 1. },
        half,
        window,
        cx,
    );

    if !leaves || share > 0. {
        return (shown.read(cx).clone(), share);
    }

    shown.update(cx, |shown, _| shown.clone_from(&next));

    (next, ease((id, "share"), 1., half, window, cx))
}

/// The same timing for the components of gpui-kit.
pub(crate) fn tokens() -> MotionTokens {
    let mut tokens = MotionTokens::default();

    tokens.duration_fast = FAST;
    tokens.duration_normal = QUICK;
    tokens.duration_slow = REVEAL;
    tokens.easing_enter = enter();
    tokens.easing_move = exchange();
    tokens.spring_control = GLIDE;
    tokens.spring_move = GLIDE;

    tokens
}

/// Where a light is on something that waits for an answer, from zero to one.
///
/// There is none while the wait is short, and for people who do not want motion.
/// Those need words that change.
pub(crate) fn waiting_light(since: Instant, window: &Window, cx: &App) -> Option<f32> {
    if cx.reduce_motion() {
        return None;
    }

    window.request_animation_frame();

    let running = since.elapsed().checked_sub(PATIENCE)?;

    Some((running.as_secs_f32() / ROUND.as_secs_f32()).fract())
}

/// Mix two colors, for changes from one meaning to another.
pub(crate) fn mix(from: Hsla, to: Hsla, share: f32) -> Hsla {
    let (from, to) = (from.to_rgb(), to.to_rgb());
    let share = share.clamp(0., 1.);
    let between = |from: f32, to: f32| (to - from).mul_add(share, from);

    Rgba {
        r: between(from.r, to.r),
        g: between(from.g, to.g),
        b: between(from.b, to.b),
        a: between(from.a, to.a),
    }
    .into()
}

fn curve(x1: f32, y1: f32, x2: f32, y2: f32) -> Easing {
    Easing::cubic_bezier(x1, y1, x2, y2).unwrap_or(Easing::Linear)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::number::float;

    #[test]
    fn a_flight_does_not_creep_at_its_end() {
        const FRAME: f32 = 1. / 60.;

        // From a row of the history to the bench, and across a large window.
        for way in [300., 600., 1500.] {
            let place =
                |frame| way * Flown::after(float(frame) * FRAME / FLIGHT.as_secs_f32()).share;
            let steps = (0..60_u16)
                .map(|frame| place(frame + 1) - place(frame))
                .take_while(|step| *step > 0.)
                .collect::<Vec<_>>();
            let creeping = steps.iter().skip(1).filter(|step| **step < 0.75).count();

            assert!(creeping <= 1, "{way}: {steps:?}");
            // It does not stop with a jolt either.
            assert!(steps[steps.len() - 2] < way / 100., "{way}: {steps:?}");
            assert_eq!(steps.iter().sum::<f32>().round(), way);
        }
    }
}
