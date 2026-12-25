//! Buttons that confirm in place that they did what they promise: "Copied".
//!
//! Copying gives no other sign of success, so the button itself is the answer.
//! A failure is not shown here: the main window turns it into a message.

use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, ParentElement as _, SharedString,
    Styled, Subscription, Task,
    component::{
        button::{Button, ButtonVariants as _},
        h_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};

use super::actions::{icon, lead, quiet_icon, quiet_line, raise};
use crate::{
    app::{desktop::Desktop, shell, told::Told},
    ui::{assets::Lucide, motion, theme::Palette as _, words::COPIED},
};

/// Remembers which button has just answered. A page holds one for all its buttons.
///
/// The view that draws the buttons has to observe it.
#[derive(Debug, Default)]
pub(crate) struct Answers {
    answered: Option<ElementId>,
    /// Takes the answer back. Closing the page drops it with everything else.
    reset: Option<Task<()>>,
    /// Hears how something ends that takes a moment.
    expected: Option<Subscription>,
}

impl Answers {
    /// Answers for the buttons of one page.
    pub(crate) fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self::default())
    }

    /// Whether this button shows its answer right now.
    pub(crate) fn is_answered(&self, id: &ElementId) -> bool {
        self.answered.as_ref() == Some(id)
    }

    /// Let the button `id` confirm something that happened without a press.
    pub(crate) fn answer(&mut self, id: ElementId, cx: &mut Context<Self>) {
        self.expected = None;
        self.answered = Some(id);
        self.reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::CONFIRM).await;

            // The page may be gone by now.
            let _ = this.update(cx, |this, cx| {
                this.answered = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Wait for the answer to something that takes a moment.
    fn expect(
        &mut self,
        id: ElementId,
        desktop: &Entity<Desktop>,
        before: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.expected = Some(cx.observe(desktop, move |this, desktop, cx| {
            let desktop = desktop.read(cx);

            if desktop.expects_an_answer() {
                return;
            }

            if has_worked(desktop, before) {
                this.answer(id.clone(), cx);
            } else {
                this.expected = None;
            }
        }));
    }
}

/// Whether a notice is a success that nobody has seen before.
fn has_worked(desktop: &Desktop, before: Option<u64>) -> bool {
    desktop
        .state
        .notice
        .as_ref()
        .is_some_and(|notice| Some(notice.serial()) != before && !notice.failed)
}

/// Run an action and let the button `id` confirm it when it worked.
///
/// Use this directly for keyboard shortcuts and menu items that do the same as a button.
pub(crate) fn run(
    answers: &Entity<Answers>,
    id: impl Into<ElementId>,
    cx: &mut App,
    action: impl FnOnce(&mut Desktop),
) {
    let (before, is_pending, worked) = shell::act(cx, |desktop| {
        let before = desktop.state.notice.as_ref().map(Told::serial);

        action(desktop);

        (
            before,
            desktop.expects_an_answer(),
            has_worked(desktop, before),
        )
    });

    if worked {
        answers.update(cx, |answers, cx| answers.answer(id.into(), cx));
    } else if is_pending {
        let desktop = shell::desktop(cx);

        answers.update(cx, |answers, cx| {
            answers.expect(id.into(), &desktop, before, cx);
        });
    }
}

/// How a [`CopyButton`] looks between its answers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CopyLook {
    /// The default action of the view.
    Primary,
    /// A raised button.
    Plate,
    /// A line without a surface.
    Line,
    /// Only the icon, for rows.
    Icon,
}

/// Describes a button that copies something.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CopyButton<'a> {
    pub label: &'static str,
    pub icon: Lucide,
    pub look: CopyLook,
    pub answers: &'a Entity<Answers>,
}

impl CopyButton<'_> {
    /// Build the button. Its width is the same with and without the answer.
    pub(crate) fn build(
        self,
        id: impl Into<ElementId>,
        cx: &App,
        action: impl Fn(&mut Desktop) + 'static,
    ) -> Button {
        let id = id.into();
        let is_answered = self.answers.read(cx).is_answered(&id);
        let answers = self.answers.clone();
        let button = self.face(id.clone(), is_answered, cx);

        button.on_click(move |_, _, cx| run(&answers, id.clone(), cx, &action))
    }

    fn face(&self, id: ElementId, is_answered: bool, cx: &App) -> Button {
        let glyph = if is_answered {
            Lucide::Check
        } else {
            self.icon
        };
        let words = if is_answered { COPIED } else { self.label };

        match self.look {
            CopyLook::Primary => lead(Button::new(id), cx)
                .accessibility_label(words)
                .child(steady(self.label, is_answered, self.icon)),

            CopyLook::Plate => raise(Button::new(id).secondary(), cx)
                .accessibility_label(words)
                .child(steady(self.label, is_answered, self.icon)),

            CopyLook::Line => quiet_line(id, glyph, words),

            CopyLook::Icon => quiet_icon(id, glyph, words)
                .when(is_answered, |button| button.text_color(cx.tk().ink)),
        }
    }
}

/// The label keeps its place, so that the button does not change its width.
fn steady(label: &'static str, is_answered: bool, name: Lucide) -> Div {
    let words =
        |name: Lucide, words: SharedString| h_flex().gap(px(8.)).child(icon(name)).child(words);

    div()
        .relative()
        .child(words(name, label.into()).when(is_answered, Styled::invisible))
        .when(is_answered, |face| {
            face.child(
                h_flex()
                    .absolute()
                    .inset_0()
                    .justify_center()
                    .child(words(Lucide::Check, COPIED.into())),
            )
        })
}
