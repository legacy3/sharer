//! Rows that open and close with their height, and rows that change it.
//!
//! `MotionReveal` of the kit learns the height of its content only while it is drawn.
//! What is open when a section appears would be missing in the first frame, and jump in.
//! Here an open area is laid out like anything else, and only a moving one is cut off.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui_kit::{
    AnyElement, App, ElementId, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString,
    Styled as _, Window, base::TransitionId, canvas, component::v_flex, div,
    prelude::FluentBuilder as _, px,
};

use crate::ui::motion::{self, motion_id};

/// Room at the sides for focus rings, shadows, and the marks of changed rows.
///
/// An area that is cut off is this much wider than its content.
const SIDES: Pixels = px(16.);

/// Shows a share of its content, beginning at the top.
#[derive(IntoElement)]
pub(super) struct Unfold {
    id: ElementId,
    share: f32,
    content: AnyElement,
}

impl Unfold {
    pub(super) fn new(id: impl Into<ElementId>, share: f32, content: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            share,
            content: content.into_any_element(),
        }
    }
}

impl RenderOnce for Unfold {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let height = window
            .use_keyed_state(self.id, cx, |_, _| Rc::new(Cell::new(px(0.))))
            .read(cx)
            .clone();
        let known = height.get();
        let measure = canvas(
            move |bounds, window, _| {
                // What has just appeared can take its place only when its height is known.
                if height.replace(bounds.size.height) != bounds.size.height {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        );

        v_flex()
            .flex_none()
            .mx(-SIDES)
            .items_stretch()
            .when(self.share < 1., |area| {
                area.h(known * self.share.max(0.)).overflow_hidden()
            })
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .px(SIDES)
                    .opacity(self.share.clamp(0., 1.))
                    .child(self.content)
                    .child(measure.absolute().inset_0()),
            )
    }
}

impl std::fmt::Debug for Unfold {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Unfold")
            .field("id", &self.id)
            .field("share", &self.share)
            .finish_non_exhaustive()
    }
}

/// How far something has opened, and where it is going.
#[derive(Clone, Copy, Debug)]
pub(super) struct Opening {
    pub is_open: bool,
    /// From zero to one.
    pub share: f32,
}

impl Opening {
    /// What is open from the beginning does not move.
    pub(super) fn new(
        id: impl Into<TransitionId>,
        is_open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let share = if is_open { 1. } else { 0. };

        Self {
            is_open,
            share: motion::ease(id, share, motion::REVEAL, window, cx),
        }
    }

    /// Whether anything has to be built.
    ///
    /// That is the case from the first frame, because the focus can already be led there.
    pub(super) fn is_there(self) -> bool {
        self.is_open || self.share > 0.
    }

    /// The same for whatever leaves its place to this.
    pub(super) fn other(self) -> Self {
        Self {
            is_open: !self.is_open,
            share: 1. - self.share,
        }
    }
}

/// Open or close an area. Nothing is built while it is closed.
pub(super) fn unfold<E>(
    id: &'static str,
    is_open: bool,
    window: &mut Window,
    cx: &mut App,
    content: impl FnOnce(&mut Window, &mut App) -> E,
) -> Option<Unfold>
where
    E: IntoElement,
{
    let opening = Opening::new(motion_id("height", id), is_open, window, cx);

    opening
        .is_there()
        .then(|| Unfold::new(id, opening.share, content(window, cx)))
}

/// Two arrangements of the same settings that trade places.
#[derive(IntoElement)]
pub(super) struct Alternatives {
    id: &'static str,
    full_opens: Opening,
    parts: [Option<Unfold>; 2],
}

impl Alternatives {
    /// `full_opens` tells how much of the arrangement with everything is there.
    pub(super) const fn new(id: &'static str, full_opens: Opening) -> Self {
        Self {
            id,
            full_opens,
            parts: [None, None],
        }
    }

    /// What is there while the other one is not. It is only built when it is seen.
    pub(super) fn short<E>(mut self, content: impl FnOnce() -> E) -> Self
    where
        E: IntoElement,
    {
        self.parts[0] = self.part("short", self.full_opens.other(), content);
        self
    }

    /// The same for the arrangement with everything.
    pub(super) fn full<E>(mut self, content: impl FnOnce() -> E) -> Self
    where
        E: IntoElement,
    {
        self.parts[1] = self.part("full", self.full_opens, content);
        self
    }

    fn part<E>(
        &self,
        channel: &'static str,
        opening: Opening,
        content: impl FnOnce() -> E,
    ) -> Option<Unfold>
    where
        E: IntoElement,
    {
        opening
            .is_there()
            .then(|| Unfold::new(motion_id(channel, self.id), opening.share, content()))
    }
}

impl RenderOnce for Alternatives {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        v_flex()
            .w_full()
            .items_stretch()
            .children(self.parts.into_iter().flatten())
    }
}

impl std::fmt::Debug for Alternatives {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Alternatives")
            .field("id", &self.id)
            .field("full_opens", &self.full_opens)
            .finish_non_exhaustive()
    }
}

/// The last words that were there, for as long as their area takes to close.
pub(super) fn lasting<T>(
    id: impl Into<ElementId>,
    words: Option<T>,
    window: &mut Window,
    cx: &mut App,
) -> T
where
    T: Clone + Default + 'static,
{
    let last = window
        .use_keyed_state(id, cx, |_, _| Rc::new(RefCell::<T>::default()))
        .read(cx)
        .clone();
    let mut last = last.borrow_mut();

    if let Some(words) = words {
        *last = words;
    }

    last.clone()
}

/// What is known about the height of a [`Steady`] element.
#[derive(Debug, Default)]
struct Height {
    words: SharedString,
    /// Of the content, as it was laid out last.
    natural: Pixels,
    /// With what the last frame was drawn.
    shown: Pixels,
    /// Where the current movement began.
    from: Option<Pixels>,
    /// Counts the changes, because each one is a movement of its own.
    change: usize,
}

/// Glides to its new height when `words` change, instead of pushing everything below at once.
///
/// It keeps its natural height at any other time, also while the window is resized.
#[derive(IntoElement)]
pub(super) struct Steady {
    id: &'static str,
    words: SharedString,
    content: AnyElement,
}

impl Steady {
    pub(super) fn new(
        id: &'static str,
        words: impl Into<SharedString>,
        content: impl IntoElement,
    ) -> Self {
        Self {
            id,
            words: words.into(),
            content: content.into_any_element(),
        }
    }
}

impl Height {
    /// Notice other words, and tell where the movement began that is under way.
    fn follow(&mut self, words: SharedString) -> Option<Pixels> {
        if self.words != words {
            self.words = words;
            self.from = Some(self.shown);
            self.change += 1;
        }

        self.from
    }

    /// The height at this share of the way, or none at its end.
    fn at(&mut self, from: Pixels, share: f32) -> Option<Pixels> {
        if share >= 1. {
            self.from = None;

            return None;
        }

        self.shown = from + (self.natural - from) * share;

        Some(self.shown)
    }
}

impl RenderOnce for Steady {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let words = self.words.clone();
        let state = window
            .use_keyed_state(self.id, cx, |_, _| {
                Rc::new(RefCell::new(Height {
                    words,
                    ..Height::default()
                }))
            })
            .read(cx)
            .clone();
        let from = state.borrow_mut().follow(self.words);
        let shown = from.and_then(|from| {
            let id = ElementId::from((self.id, state.borrow().change));
            let share = motion::pass(id, motion::REVEAL, window, cx);

            state.borrow_mut().at(from, share)
        });
        let measure = canvas(
            move |bounds, _, _| {
                let mut height = state.borrow_mut();

                height.natural = bounds.size.height;

                if height.from.is_none() {
                    height.shown = height.natural;
                }
            },
            |_, (), _, _| {},
        );

        v_flex()
            .flex_none()
            .mx(-SIDES)
            .items_stretch()
            .when_some(shown, |area, height| area.h(height).overflow_hidden())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .px(SIDES)
                    .child(self.content)
                    .child(measure.absolute().inset_0()),
            )
    }
}

impl std::fmt::Debug for Steady {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Steady")
            .field("id", &self.id)
            .field("words", &self.words)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_height_glides_from_where_it_is_and_rests_at_its_natural_one() {
        let mut height = Height {
            words: "one line".into(),
            natural: px(20.),
            shown: px(20.),
            ..Height::default()
        };

        assert_eq!(height.follow("one line".into()), None);
        assert_eq!(height.follow("two lines".into()), Some(px(20.)));

        height.natural = px(40.);
        assert_eq!(height.at(px(20.), 0.5), Some(px(30.)));

        // Other words on the way begin where the last ones had come to.
        assert_eq!(height.follow("one line".into()), Some(px(30.)));
        assert_eq!(height.change, 2);
        assert_eq!(height.at(px(30.), 1.), None);
        assert_eq!(height.follow("one line".into()), None);
    }
}
