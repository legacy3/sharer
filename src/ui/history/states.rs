//! What the page says without rows, and while it is loading.

use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    component::{Sizable as _, button::Button, h_flex, v_flex},
    div, px,
};

use super::{Body, HistoryPage};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{Page, ShortcutSlot},
    },
    ui::{
        assets::Lucide,
        motion,
        theme::{Palette as _, TypeRoles as _, layout, radius},
        widgets::{
            actions::{icon, plate, primary},
            answers::{CopyButton, CopyLook},
            empty::EmptyState,
        },
        words,
    },
};

/// Height of the sheet about the progress, with its distance from the lower edge.
pub(super) const PROGRESS: Pixels = px(68.);

/// What can be done while the page is being read.
const CHECKING: &str = "You can change the search, or cancel it.";

/// One state in words. The controls below them are the next step.
struct Message {
    id: &'static str,
    glyph: Lucide,
    title: &'static str,
    detail: SharedString,
}

impl Message {
    const fn new(
        id: &'static str,
        glyph: Lucide,
        title: &'static str,
        detail: SharedString,
    ) -> Self {
        Self {
            id,
            glyph,
            title,
            detail,
        }
    }
}

impl HistoryPage {
    /// A centered explanation with the next step.
    pub(super) fn message(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let area = h_flex().size_full().items_stretch();
        // The keys still arrive here, but Tab stops only where something can be done.
        let focus = self.focus.clone().tab_stop(false);
        let Some(message) = self.words() else {
            return area
                .id("history-blank")
                .test_support()
                .track_focus(&focus)
                .into_any_element();
        };
        let spoken = format!("{}. {}", message.title, message.detail);
        let state = EmptyState::new(message.glyph, message.title, message.detail);
        let shown = motion::presence(message.id, true, motion::QUICK, window, cx).progress;

        area.id(message.id)
            .test_support()
            .role(Role::Group)
            .aria_label(spoken)
            .track_focus(&focus)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .opacity(shown)
                    .child(self.next_step(state, cx)),
            )
            .into_any_element()
    }

    /// Whether the rows on screen are old and the new ones take their time.
    pub(super) fn has_progress(&self) -> bool {
        self.body == Body::Records && self.is_overdue()
    }

    /// Tells over the old rows that the new ones take their time.
    pub(super) fn progress(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        /// It comes up from below by this much.
        const RISE: f32 = 8.;

        if !self.has_progress() {
            return None;
        }

        let id = "history-progress-shown";
        let shown = motion::presence(id, true, motion::REVEAL, window, cx).progress;
        let t = cx.tk();

        let words = v_flex()
            .flex_1()
            .min_w_0()
            .child(div().t_row().child("Checking history\u{2026}"))
            .child(div().t_small().text_color(t.ink_2).child(CHECKING));
        let sheet = h_flex()
            .id("history-progress")
            .test_support()
            .role(Role::Status)
            .aria_label(format!("Checking history. {CHECKING}"))
            // The records below it can be pressed as well.
            .occlude()
            .rounded(radius::PLATE)
            .bg(t.plate)
            .shadow(t.float_shadow());

        Some(
            h_flex()
                .absolute()
                .bottom(px((shown - 1.).mul_add(RISE, 12.)))
                .opacity(shown)
                .left_0()
                .w_full()
                .px(layout::EDGE)
                .justify_center()
                .child(
                    sheet
                        .max_w_full()
                        .p(px(8.))
                        .pl(px(14.))
                        .gap(px(12.))
                        .child(icon(Lucide::Search).text_color(t.ink_2))
                        .child(words)
                        .child(cancel(cx).small()),
                ),
        )
    }

    fn words(&self) -> Option<Message> {
        let message = match self.body {
            Body::Records | Body::Blank => return None,

            Body::Checking => Message::new(
                "history-checking",
                Lucide::Search,
                "Checking history\u{2026}",
                CHECKING.into(),
            ),

            Body::Empty => Message::new(
                "history-empty",
                Lucide::Image,
                "No captures yet",
                "Everything you capture or upload is listed here.".into(),
            ),

            Body::NoMatch => Message::new(
                "history-no-match",
                Lucide::SearchX,
                "No matches",
                "Try a different filename, link, path, or date.".into(),
            ),

            Body::Cancelled => Message::new(
                "history-cancelled",
                Lucide::Search,
                "Search canceled",
                "Try again, or change the search.".into(),
            ),

            Body::Failed => Message::new(
                "history-failed",
                Lucide::CircleAlert,
                "Could not load history",
                "The history could not be read, but nothing was deleted. Try again, or restart \
                 ShareR."
                    .into(),
            ),
        };

        Some(message)
    }

    fn next_step(&self, state: EmptyState, cx: &Context<Self>) -> EmptyState {
        match self.body {
            Body::Records | Body::Blank => state,

            Body::Checking => state.action(cancel(cx)),

            Body::Empty => {
                let desktop = self.desktop.read(cx);

                state
                    .shortcut(
                        words::shortcut(desktop, ShortcutSlot::Region),
                        "to capture a region",
                    )
                    .action(
                        primary("go-to-capture", "Go to Capture", cx).on_click(|_, _, cx| {
                            shell::act(cx, |desktop| desktop.show_page(Page::Capture));
                        }),
                    )
            }

            Body::NoMatch => state.action(
                plate("clear-search", "Clear search and filters", cx)
                    .on_click(cx.listener(|page, _, window, cx| page.clear_search(window, cx))),
            ),

            // What the archive said is for a report, and nobody has to understand it.
            Body::Failed if !self.history(cx).failure.is_empty() => {
                let details = CopyButton {
                    label: "Copy details",
                    icon: Lucide::Copy,
                    look: CopyLook::Plate,
                    answers: &self.answers,
                };

                state.action(retry(cx)).action(details.build(
                    "copy-failure",
                    cx,
                    Desktop::copy_history_failure,
                ))
            }

            Body::Cancelled | Body::Failed => state.action(retry(cx)),
        }
    }
}

fn cancel(cx: &App) -> Button {
    plate("cancel-search", "Cancel search", cx)
        .on_click(|_, _, cx| shell::act(cx, Desktop::cancel_history_check))
}

fn retry(cx: &App) -> Button {
    plate("retry-search", "Try again", cx)
        .icon(icon(Lucide::RotateCcw))
        .on_click(|_, _, cx| shell::act(cx, Desktop::retry_history))
}
