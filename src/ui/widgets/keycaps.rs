//! A shortcut the way it looks on the keyboard.
//!
//! Use it where a shortcut stands on its own: in settings, in the setup, or on an empty page.
//! Inside a button the plain text is enough.

use gpui_kit::{
    App, BoxShadow, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    TestSupportExt as _, Window,
    component::h_flex,
    point,
    prelude::{FluentBuilder as _, InteractiveElement as _},
    px, rems,
};

use super::spoken::Spoken as _;
use crate::ui::theme::{Palette as _, TypeRoles as _, radius};

/// Where the caps stand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CapSize {
    /// In fields and rows.
    Small,
    /// The instruction on an empty page.
    Large,
}

/// One cap for each key.
#[derive(Clone, Debug, IntoElement)]
pub(crate) struct KeyCaps {
    shortcut: SharedString,
    size: CapSize,
    is_on_bench: bool,
}

impl KeyCaps {
    /// `shortcut` is the text for display, for example "Ctrl+Shift+A".
    pub(crate) fn new(shortcut: impl Into<SharedString>, size: CapSize) -> Self {
        Self {
            shortcut: shortcut.into(),
            size,
            is_on_bench: false,
        }
    }

    /// Take the colors of the bench instead of those of the window.
    pub(crate) const fn on_bench(mut self) -> Self {
        self.is_on_bench = true;
        self
    }
}

impl RenderOnce for KeyCaps {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let is_large = self.size == CapSize::Large;
        let caps = self.shortcut.split('+').filter(|key| !key.is_empty());
        let caps = caps.map(|key| {
            let cap = h_flex()
                .justify_center()
                .whitespace_nowrap()
                .child(SharedString::from(key.trim().to_owned()));
            let cap = if is_large {
                cap.h(rems(2.5))
                    .min_w(rems(2.75))
                    .px(px(13.))
                    .rounded(radius::CONTROL)
                    .t_section()
            } else {
                cap.h(rems(1.375))
                    .min_w(rems(1.375))
                    .px(px(6.))
                    .rounded(px(4.))
                    .t_small()
            };

            if self.is_on_bench {
                // A cap has a front edge that is lower than its top.
                let edge = |drop: f32| BoxShadow {
                    color: t.bench_line,
                    offset: point(px(0.), px(drop)),
                    blur_radius: px(0.),
                    spread_radius: px(1.),
                    inset: false,
                };

                cap.bg(t.bench_raised)
                    .text_color(t.bench_ink)
                    .shadow(vec![edge(0.), edge(if is_large { 2. } else { 1. })])
            } else {
                cap.bg(t.plate).text_color(t.ink).shadow(t.key_shadow())
            }
        });

        h_flex()
            // Several shortcuts can stand side by side, and a screen reader tells them apart.
            .id(self.shortcut.clone())
            .test_support()
            .spoken(self.shortcut.clone())
            .flex_none()
            .gap(px(4.))
            .when(is_large, |row| row.gap(px(7.)))
            .children(caps.collect::<Vec<_>>())
    }
}
