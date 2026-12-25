//! What a list or a page shows instead of content.
//!
//! Use it for "nothing yet", "nothing found", and "could not be loaded".
//! It says what is the case and offers what to do next.

use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window,
    component::{h_flex, v_flex},
    div, px,
};

use super::{
    actions::icon,
    keycaps::{CapSize, KeyCaps},
};
use crate::ui::{
    assets::Lucide,
    theme::{Palette as _, TypeRoles as _},
};

/// A centered explanation that fills the area it replaces.
#[derive(IntoElement)]
pub(crate) struct EmptyState {
    icon: Lucide,
    title: SharedString,
    detail: SharedString,
    shortcut: Option<SharedString>,
    /// What the shortcut does, for example "to capture a region".
    purpose: SharedString,
    actions: Vec<AnyElement>,
}

impl EmptyState {
    /// Say what is the case, and in the detail what to do about it.
    pub(crate) fn new(
        icon: Lucide,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> Self {
        Self {
            icon,
            title: title.into(),
            detail: detail.into(),
            shortcut: None,
            purpose: SharedString::default(),
            actions: Vec::new(),
        }
    }

    /// Show a shortcut as keycaps with what it does: "Press Ctrl+3 to capture a region".
    pub(crate) fn shortcut(
        mut self,
        shortcut: Option<SharedString>,
        purpose: impl Into<SharedString>,
    ) -> Self {
        self.shortcut = shortcut;
        self.purpose = purpose.into();
        self
    }

    /// Offer the next step as a button.
    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let words = v_flex()
            .items_center()
            .max_w(px(340.))
            .child(icon(self.icon).size(px(28.)).text_color(t.ink_2))
            .child(div().mt(px(12.)).t_section().child(self.title))
            .child(
                div()
                    .mt(px(4.))
                    .t_body()
                    .text_center()
                    .text_color(t.ink_2)
                    .child(self.detail),
            )
            .children(self.shortcut.map(|keys| {
                h_flex()
                    .mt(px(14.))
                    .gap(px(8.))
                    .t_body()
                    .text_color(t.ink_2)
                    .child("Press")
                    .child(KeyCaps::new(keys, CapSize::Large))
                    .child(self.purpose)
            }));

        let words = if self.actions.is_empty() {
            words
        } else {
            words.child(h_flex().mt(px(16.)).gap(px(8.)).children(self.actions))
        };

        h_flex()
            .size_full()
            .p(px(24.))
            .justify_center()
            .child(words)
    }
}

impl std::fmt::Debug for EmptyState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EmptyState")
            .field("title", &self.title)
            .field("detail", &self.detail)
            .finish_non_exhaustive()
    }
}
