//! The answers that the first step offers: large cards, and rows for the hosts.
//!
//! What belongs to an answer lies on the same surface, which shows hover and focus for all of it.

use gpui_kit::{
    App, Div, ElementId, FocusHandle, InteractiveElement as _, ParentElement as _, Pixels,
    SharedString, Stateful, Styled, Window,
    component::{
        Sizable as _, ThemeStyled,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems, transparent_black,
};

use crate::ui::{
    assets::Lucide,
    motion,
    theme::{Palette as _, TypeRoles as _, layout, radius},
    widgets::{
        Named,
        actions::icon,
        focus::is_ringed,
        in_view::shown_as_a_whole,
        radio::{self, Choice, MARK},
    },
};

/// Margin inside of cards and rows, so that their marks stand below each other.
pub(super) const INSET: Pixels = px(14.);
/// Distance of the circle in front of an answer to the words.
pub(super) const GAP: Pixels = px(10.);
/// The outline of every surface.
pub(super) const LINE: Pixels = px(1.);

/// One answer with its consequence.
pub(super) struct Card {
    pub id: &'static str,
    pub title: &'static str,
    pub detail: SharedString,
    pub is_chosen: bool,
    /// Its place among the answers, from zero.
    pub place: usize,
}

impl Card {
    /// The part that can be pressed. Put it on the [`surface`] that goes with it.
    pub(super) fn answer(
        self,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
        choose: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Named {
        let t = cx.tk();
        let share = chosen(self.id, self.is_chosen, window, cx);
        let label = format!("{}. {}", self.title, self.detail);
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .items_stretch()
            .child(div().t_section().child(self.title))
            .child(
                div()
                    .mt(px(1.))
                    .t_small()
                    .text_color(t.ink_2)
                    .child(self.detail),
            );

        let choice = Choice {
            id: self.id.into(),
            label: label.into(),
            is_chosen: self.is_chosen,
            place: self.place,
        };

        // One of the two is always chosen, and the focus goes with the choice.
        answer(choice, focus, self.is_chosen, choose)
            .p(INSET)
            .py(px(11.))
            .child(mark(share, cx))
            .child(words)
    }
}

/// The part of an answer that can be pressed, still without its words.
pub(super) fn answer(
    choice: Choice,
    focus: &FocusHandle,
    is_reached: bool,
    choose: impl Fn(&mut Window, &mut App) + 'static,
) -> Named {
    let is_chosen = choice.is_chosen;

    radio::option(div(), choice, focus, is_reached, choose)
        .flex()
        .items_start()
        .w_full()
        .gap(GAP)
        .when(!is_chosen, Styled::cursor_pointer)
}

/// What an answer lies on, together with everything that it opens.
pub(super) fn surface(
    id: impl Into<ElementId>,
    focus: &FocusHandle,
    is_chosen: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let t = cx.tk();
    let has_ring = is_ringed(focus, window);

    shown_as_a_whole(v_flex())
        .id(id)
        .relative()
        .items_stretch()
        .rounded(radius::CONTROL)
        .border_1()
        .border_color(transparent_black())
        .when(!is_chosen, |surface| {
            surface.hover(move |surface| surface.bg(t.wash))
        })
        .when(has_ring, |surface| surface.focus_ring_style(window, cx))
}

/// How much of an answer is chosen, while the choice moves to another one.
pub(super) fn chosen(id: &'static str, is_chosen: bool, window: &mut Window, cx: &mut App) -> f32 {
    let share = if is_chosen { 1. } else { 0. };

    motion::ease((id, "chosen"), share, motion::QUICK, window, cx)
}

/// The circle in front of an answer, on its first line.
pub(super) fn mark(share: f32, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .h(rems(1.25))
        .child(radio::mark(share, cx))
}

/// Opens more answers. Its icon stands below the marks, and its words below the others.
pub(super) fn more(id: &'static str, label: &'static str) -> Button {
    let face = h_flex()
        .size_full()
        .gap(GAP)
        .child(
            h_flex()
                .flex_none()
                .w(MARK)
                .justify_center()
                .child(icon(Lucide::ChevronDown)),
        )
        .child(div().t_body().child(label));

    Button::new(id)
        .ghost()
        .small()
        .h(rems(1.75))
        .ml(LINE + INSET - layout::OUTSET)
        .px(layout::OUTSET)
        .accessibility_label(label)
        .child(face)
}
