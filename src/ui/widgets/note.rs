//! A statement inside a page that needs attention: a failure, a warning, or a hint.
//!
//! Use it where the reader has to act in the same place, as after a failed upload.
//! For something that happened elsewhere there are messages, see `crate::ui::messages`.

use gpui_kit::{
    AnyElement, App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
    component::{h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};

use super::{actions::icon, spoken::text};
use crate::{
    app::state::Tone,
    ui::{
        assets::Lucide,
        theme::{Palette as _, TypeRoles as _},
        words,
    },
};

/// An icon, a headline, and what to do.
#[derive(IntoElement)]
pub(crate) struct Note {
    id: ElementId,
    tone: Tone,
    headline: SharedString,
    /// The file that it is about.
    file: Option<SharedString>,
    details: Vec<SharedString>,
    action: Option<AnyElement>,
}

impl Note {
    /// Say what happened. The tone chooses icon and color.
    pub(crate) fn new(
        id: impl Into<ElementId>,
        tone: Tone,
        headline: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            tone,
            headline: headline.into(),
            file: None,
            details: Vec::new(),
            action: None,
        }
    }

    /// Name the file that it is about. A long name keeps its beginning and its end.
    pub(crate) fn file(mut self, name: Option<SharedString>) -> Self {
        self.file = name;
        self
    }

    /// Add a paragraph that explains it. Empty text is ignored.
    pub(crate) fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        let detail = detail.into();

        if !detail.is_empty() {
            self.details.push(detail);
        }

        self
    }

    /// Offer the way out below the explanation.
    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for Note {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let (name, color) = tone_mark(self.tone, cx);
        let spoken = std::iter::once(&self.headline)
            .chain(&self.file)
            .chain(&self.details);
        let label = words::sentences(spoken.map(AsRef::as_ref));

        let words = v_flex()
            .items_stretch()
            .flex_1()
            .min_w_0()
            .child(div().t_row().child(self.headline))
            .children(
                self.file
                    .map(|name| div().t_small().text_ellipsis_middle().child(name)),
            )
            .children(
                self.details
                    .into_iter()
                    .map(|detail| div().t_small().text_color(t.ink_2).child(detail)),
            )
            .when_some(self.action, |words, action| {
                words.child(h_flex().mt(px(8.)).child(action))
            });

        h_flex()
            .id(self.id)
            .test_support()
            .role(Role::Status)
            .aria_label(label)
            .w_full()
            .items_start()
            .gap(px(8.))
            .child(
                h_flex()
                    .h(gpui_kit::rems(1.25))
                    .child(icon(name).text_color(color)),
            )
            .child(words)
    }
}

impl std::fmt::Debug for Note {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Note")
            .field("tone", &self.tone)
            .field("headline", &self.headline)
            .field("file", &self.file)
            .field("details", &self.details)
            .finish_non_exhaustive()
    }
}

/// One small line that warns of something that is easily overlooked.
pub(crate) fn caution(words: impl Into<SharedString>, cx: &App) -> Div {
    let (name, color) = tone_mark(Tone::Caution, cx);

    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .child(icon(name).mt(px(1.)).text_color(color))
        .child(
            text(words)
                .flex_1()
                .min_w_0()
                .t_small()
                .text_color(cx.tk().ink_2),
        )
}

/// Icon and color of a tone. The shape differs too, so the color is never alone.
///
/// A warning has the color of the text, because orange means a place, see `Tokens::local`.
pub(crate) fn tone_mark(tone: Tone, cx: &App) -> (Lucide, Hsla) {
    let t = cx.tk();

    match tone {
        Tone::Neutral | Tone::Working => (Lucide::Info, t.ink_2),
        Tone::Success => (Lucide::CircleCheck, t.public),
        Tone::Caution => (Lucide::TriangleAlert, t.ink),
        Tone::Failure => (Lucide::CircleAlert, t.danger),
    }
}
