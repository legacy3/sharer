//! Moves the page by itself: to a setting, or as far as a key asks.
//!
//! The way is short enough to follow with the eyes, and there at once with reduced motion.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, Bounds, Div, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, ScrollHandle, Styled as _, Window, canvas, div, point, prelude::FluentBuilder as _, px,
};

use super::general::Errand;
use crate::ui::{changes::Setting, widgets::scroll::after_key};

/// Distance to the edges of the column, so that the neighbors are visible too.
const MARGIN: Pixels = px(28.);
/// The same for a row that is only kept from being covered.
const KEPT_MARGIN: Pixels = px(8.);
/// Every span of this length takes the same share of the way that is left.
const PACE: f32 = 0.07;
/// The first step, and every step after a pause, is as long as one frame.
const FRAME: Duration = Duration::from_millis(16);

/// Where "Show" and "Change" lead, and what has to stay visible. The page keeps one of it.
#[derive(Clone, Debug)]
pub(super) struct Scroller {
    target: Option<Target>,
    /// What the user has just changed, or what has just unfolded.
    ///
    /// It can lie below the lower edge, or the rising save bar would cover it.
    kept: Option<Target>,
    /// Stands before the target, so that Tab goes on to its control.
    pub focus: FocusHandle,
    /// The column with the current section.
    scroll: ScrollHandle,
    movement: Rc<Cell<Movement>>,
    /// Nobody can follow the way with the eyes, because another section has just appeared.
    is_leap: bool,
    /// When the last step was made.
    stepped: Rc<Cell<Option<Instant>>>,
}

/// Something that the column can scroll to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Target {
    Setting(Setting),
    /// The question that comes before the setup.
    Question(Errand),
    /// What an own server gets and answers.
    ServerExample,
}

/// Why the column scrolls by itself. The rows around may still open or close meanwhile.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Movement {
    /// Scrolling belongs to the user.
    #[default]
    None,
    ToTarget,
    /// Only out from under the save bar.
    Keep,
    /// To this offset, for a key.
    ToOffset(Pixels),
}

impl From<Setting> for Target {
    fn from(setting: Setting) -> Self {
        Self::Setting(setting)
    }
}

impl Scroller {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            target: None,
            kept: None,
            focus,
            scroll: ScrollHandle::new(),
            movement: Rc::default(),
            is_leap: false,
            stepped: Rc::default(),
        }
    }

    /// The same for the rows of one column.
    pub(super) fn within(&self, scroll: &ScrollHandle) -> Self {
        Self {
            scroll: scroll.clone(),
            ..self.clone()
        }
    }

    /// `is_leap` is for a setting of another section than the one that is shown.
    pub(super) fn lead_to(&mut self, setting: Setting, is_leap: bool) {
        self.target = Some(setting.into());
        self.is_leap = is_leap;
        self.start(Movement::ToTarget);
    }

    /// Bring something into view that is there already, or that opens at this moment.
    pub(super) fn keep(&mut self, place: impl Into<Target>) {
        self.kept = Some(place.into());
        self.is_leap = false;
        self.start(Movement::Keep);
    }

    /// Leave the scrolling to the user again.
    pub(super) fn arrive(&self) {
        self.movement.set(Movement::None);
    }

    /// Scroll as far as a key asks for. Other keys are left to somebody else.
    pub(super) fn follow_key(&mut self, key: &str, scroll: &ScrollHandle) -> bool {
        // Held keys go on from where the last one leads.
        let start = match self.movement.get() {
            Movement::ToOffset(offset) => offset,
            _ => scroll.offset().y,
        };
        let Some(offset) = after_key(key, start, scroll) else {
            return false;
        };

        self.is_leap = false;
        self.start(Movement::ToOffset(offset));

        true
    }

    /// Make anything a place to lead to. Rows of the form are places without it.
    pub(super) fn place(&self, place: impl Into<Target>, content: impl IntoElement) -> Div {
        div()
            .relative()
            .w_full()
            .children(self.watch(place))
            .child(content)
    }

    /// Lies under a setting, scrolls until it is visible, and can have the focus.
    ///
    /// The parent has to be `relative`. Each place may have only one of them.
    pub(super) fn watch<P>(&self, place: P) -> Option<impl IntoElement + use<P>>
    where
        P: Into<Target>,
    {
        let place = Some(place.into());
        let is_target = self.target == place;
        let is_kept = self.kept == place;

        if !is_target && !is_kept {
            return None;
        }

        let landing = self.clone();
        let place = canvas(
            move |row, window, cx| {
                let way = match landing.movement.get() {
                    Movement::ToTarget if is_target => way_to(row, true, &landing.scroll),
                    Movement::Keep if is_kept => way_to(row, false, &landing.scroll),
                    _ => return,
                };

                landing.step(way, window, cx);
            },
            |_, (), _, _| {},
        );

        Some(
            div()
                .absolute()
                .inset_0()
                .when(is_target, |area| area.track_focus(&self.focus))
                .child(place.size_full()),
        )
    }

    /// Has to be drawn with the column, so that keys can move it.
    pub(super) fn pull(&self) -> impl IntoElement + use<> {
        let landing = self.clone();

        canvas(
            move |_, window, cx| {
                if let Movement::ToOffset(offset) = landing.movement.get() {
                    let way = offset - landing.scroll.offset().y;

                    if !landing.step(way, window, cx) {
                        landing.arrive();
                    }
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_0()
    }

    fn start(&self, movement: Movement) {
        self.movement.set(movement);
        self.stepped.set(None);
    }

    /// Go one frame further, and tell whether the column has moved.
    fn step(&self, way: Pixels, window: &Window, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let time = self
            .stepped
            .replace(Some(now))
            .map_or(FRAME, |last| now.saturating_duration_since(last))
            .min(FRAME * 3);
        let share = 1. - (-time.as_secs_f32() / PACE).exp();
        let offset = self.scroll.offset();
        let goal = (offset.y + way).clamp(-self.scroll.max_offset().y, px(0.));
        let rest = goal - offset.y;

        if rest.abs() <= px(0.5) {
            return false;
        }

        let next = if self.is_leap || cx.reduce_motion() || rest.abs() < px(1.5) {
            goal
        } else {
            offset.y + rest * share
        };

        self.scroll.set_offset(point(offset.x, next));
        window.request_animation_frame();

        true
    }
}

/// How far the content has to move until a row is visible with its margin.
fn way_to(row: Bounds<Pixels>, is_target: bool, scroll: &ScrollHandle) -> Pixels {
    let area = scroll.bounds();
    let margin = if is_target { MARGIN } else { KEPT_MARGIN };
    let hidden = row.bottom() + margin - area.bottom();
    // A row that is higher than the column shows its beginning.
    let room = row.top() - margin - area.top();

    if room < px(0.) && is_target {
        -room
    } else {
        -hidden.min(room).max(px(0.))
    }
}
