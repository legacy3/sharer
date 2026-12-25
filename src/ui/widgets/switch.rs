//! Yes or no, beside the name of a setting.
//!
//! It looks and moves like the switch of the kit, which cannot be described.
//! A screen reader has to say its name and its state first, and what follows from it after that.

use std::rc::Rc;

use gpui_kit::{
    App, ElementId, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
    base::Switch as Bare,
    component::{ActiveTheme as _, ThemeStyled as _, h_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};

use super::{focus::is_ringed, setting::Control};
use crate::ui::motion;

const LENGTH: Pixels = px(36.);
const THUMB: Pixels = px(16.);
/// Around the thumb. The outer half is an edge that the focus ring colors.
const INSET: Pixels = px(2.);

type Change = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Built by [`switch`].
#[derive(IntoElement)]
pub(crate) struct Switch {
    id: &'static str,
    name: SharedString,
    is_on: bool,
    about: Option<SharedString>,
    change: Change,
}

/// `change` gets what it is about to be. The click stays here, also when the row takes clicks.
pub(crate) fn switch(
    id: &'static str,
    name: impl Into<SharedString>,
    is_on: bool,
    change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch {
        id,
        name: name.into(),
        is_on,
        about: None,
        change: Rc::new(change),
    }
}

impl Control for Switch {
    fn described(mut self, about: SharedString) -> Self {
        self.about = Some(about);
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            name,
            is_on,
            about,
            change,
        } = self;
        let focus = window
            .use_keyed_state(
                ElementId::from((ElementId::from(id), "focus")),
                cx,
                |_, cx| cx.focus_handle(),
            )
            .read(cx)
            .clone();
        let end = LENGTH - THUMB - INSET * 2.;
        let way = if is_on { end } else { px(0.) };
        let way = motion::glide((id, "thumb"), way, window, cx);
        let tokens = &cx.theme().tokens;
        let thumb = div()
            .flex_none()
            .relative()
            .left(way)
            .size(THUMB)
            .rounded_full()
            .bg(tokens.switch_thumb);
        let track = h_flex()
            .w(LENGTH)
            .h(THUMB + INSET * 2.)
            .flex_none()
            .p(INSET - px(1.))
            .border_1()
            .border_color(cx.theme().transparent)
            .rounded_full()
            .bg(if is_on { tokens.primary } else { tokens.switch })
            .when(is_ringed(&focus, window), |track| {
                track.focus_ring_style(window, cx)
            })
            .child(thumb);

        Bare::new(id)
            .checked(is_on)
            .accessibility_label(name)
            .track_focus(&focus)
            .when_some(about, Bare::aria_description)
            .on_change(move |is_on, _, window, cx| {
                cx.stop_propagation();
                change(is_on, window, cx);
            })
            .child(track)
    }
}

impl std::fmt::Debug for Switch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Switch")
            .field("id", &self.id)
            .field("is_on", &self.is_on)
            .finish_non_exhaustive()
    }
}
