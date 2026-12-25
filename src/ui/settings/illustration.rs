//! What a group of settings leads to, drawn at its end.
//!
//! On the left the picture, on the right the facts that follow.
//! It only shows what is known, and everything in it follows the draft at once.
//!
//! Only what takes place somewhere is worth a picture: around the tray, or on the way to a host.
//! Everything else is said in the words below its control.

use gpui_kit::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    component::{h_flex, v_flex},
    div, px, rems,
};

use super::unfold::Steady;
use crate::ui::theme::{Palette as _, TypeRoles as _, layout, radius};

/// A picture of the consequence, and up to three facts.
#[derive(IntoElement)]
pub(super) struct Illustration {
    id: &'static str,
    display: AnyElement,
    /// What the picture shows, if the facts do not say it.
    words: SharedString,
    facts: Vec<(SharedString, SharedString)>,
}

impl Illustration {
    /// `display` is drawn on the same plate as the facts.
    pub(super) fn new(id: &'static str, display: impl IntoElement) -> Self {
        Self {
            id,
            display: display.into_any_element(),
            words: SharedString::default(),
            facts: Vec::new(),
        }
    }

    /// Say what can only be seen in the picture.
    pub(super) fn showing(mut self, words: impl Into<SharedString>) -> Self {
        self.words = words.into();
        self
    }

    pub(super) fn fact(
        mut self,
        name: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> Self {
        self.facts.push((name.into(), value.into()));
        self
    }
}

impl RenderOnce for Illustration {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let is_narrow = layout::is_narrow(window);
        let facts = self
            .facts
            .iter()
            .map(|(name, value)| format!("{name}: {value}"));
        let spoken = std::iter::once(self.words.to_string())
            .filter(|words| !words.is_empty())
            .chain(facts)
            .collect::<Vec<_>>()
            .join(". ");
        let facts = h_flex()
            .flex_1()
            .min_w_0()
            .min_h(px(64.))
            .items_start()
            .px(px(14.))
            .py(px(12.))
            .gap(px(16.))
            .children(
                self.facts
                    .into_iter()
                    .map(|(name, value)| fact(name, value, cx)),
            );
        let display = h_flex()
            .flex_none()
            .relative()
            .px(px(14.))
            .child(self.display);
        let strip = div()
            .id(self.id)
            .test_support()
            .role(Role::Figure)
            .aria_label(spoken.clone())
            // The rows above and below a group have the same distance to its text.
            .mt(px(6.))
            .mb(px(8.))
            .flex()
            .rounded(radius::PLATE)
            .bg(t.wash);
        let strip = if is_narrow {
            strip.flex_col().child(display.w_full().h(rems(3.5)))
        } else {
            strip.child(display.w(rems(16.75)))
        };

        // A longer value can need a second line, and the rows below glide to their new place.
        Steady::new(self.id, spoken, strip.child(facts))
    }
}

impl std::fmt::Debug for Illustration {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Illustration")
            .field("id", &self.id)
            .field("facts", &self.facts)
            .finish_non_exhaustive()
    }
}

fn fact(name: SharedString, value: SharedString, cx: &App) -> Div {
    // Equally wide in every strip, so that the columns of a section stand below each other.
    v_flex()
        .flex_1()
        .min_w_0()
        .items_stretch()
        .child(div().t_small().text_color(cx.tk().ink_2).child(name))
        .child(div().t_row().child(value))
}
