//! What a host or a library wrote about a failure, until somebody asks for it.

use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, TestSupportExt as _, Window, component::v_flex, div, prelude::FluentBuilder as _,
    px, rems,
};

use super::{actions::quiet_line, spoken::Spoken as _};
use crate::ui::{
    assets::Lucide,
    theme::{Palette as _, TypeRoles as _, layout},
};

/// A line that opens the technical text below it. Nothing above it moves.
#[derive(Clone, Debug, IntoElement)]
pub(crate) struct Details {
    text: SharedString,
}

impl Details {
    /// `text` has to be safe to display already.
    pub(crate) const fn new(text: SharedString) -> Self {
        Self { text }
    }
}

impl RenderOnce for Details {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Another text is another failure, and nobody has asked for that one yet.
        let state = window.use_keyed_state(self.text.clone(), cx, |_, _| false);
        let is_open = *state.read(cx);
        let glyph = if is_open {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        let line = quiet_line("failure-details", glyph, "Details")
            .aria_expanded(is_open)
            .on_click(move |_, _, cx| {
                state.update(cx, |is_open, cx| {
                    *is_open = !*is_open;
                    cx.notify();
                });
            });

        v_flex()
            .items_stretch()
            .child(line)
            .when(is_open, |details| {
                details.child(
                    div()
                        .id("failure-text")
                        .test_support()
                        .spoken(self.text.clone())
                        // Below the word and not below its icon.
                        .pl(layout::OUTSET + px(8.))
                        .ml(rems(1.))
                        .pr(layout::OUTSET)
                        .pb(px(4.))
                        .t_small()
                        .text_color(cx.tk().ink_2)
                        .child(self.text),
                )
            })
    }
}
