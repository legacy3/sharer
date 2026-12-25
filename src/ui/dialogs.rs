//! The two dialogs over a page: a question before something irreversible, and `FFmpeg`.
//!
//! The controller owns both, and [`Dialogs`] opens and closes the layers to match the state.
//! No layer closes on its own: every way out of it asks the controller, which then lets it go.

mod encoder;
mod question;

use gpui_kit::{
    App, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, ScrollHandle, SharedString, Styled as _, Window,
    component::{
        WindowExt as _,
        dialog::{AlertDialog, DialogEntrance, DialogId},
    },
    div, point, px,
};

use super::{
    theme::{Palette as _, radius},
    voice::News,
    widgets::scroll::after_key,
};
use crate::app::desktop::Desktop;
use encoder::EncoderDialog;
use question::Question;

/// Room between two buttons of a footer, which share its width evenly.
const GAP: Pixels = px(8.);

/// The open layers.
#[derive(Debug)]
pub(super) struct Dialogs {
    question: Option<(DialogId, Question)>,
    encoder: Option<(DialogId, EncoderDialog)>,
    /// "Cancel" of the open question. It has the focus first, so Enter does no harm.
    cancel: FocusHandle,
}

impl Dialogs {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            question: None,
            encoder: None,
            cancel: cx.focus_handle(),
        }
    }

    /// Open what the state asks for, and close what it does not name any more.
    pub(super) fn sync(&mut self, desktop: &Entity<Desktop>, window: &mut Window, cx: &mut App) {
        self.sync_question(desktop, window, cx);
        self.sync_encoder(desktop, window, cx);
    }

    fn sync_question(&mut self, desktop: &Entity<Desktop>, window: &mut Window, cx: &mut App) {
        let next = Question::of(desktop.read(cx));

        if next.as_ref() == self.question.as_ref().map(|(_, question)| question) {
            return;
        }

        if let Some((id, _)) = self.question.take() {
            window.close_dialog_by_id(id, cx);
        }

        if let Some(question) = next {
            let id = question.open(desktop, &self.cancel, window, cx);

            self.cancel.focus(window, cx);
            self.question = Some((id, question));
        }
    }

    fn sync_encoder(&mut self, desktop: &Entity<Desktop>, window: &mut Window, cx: &mut App) {
        let setup = desktop.read(cx).state.encoder.clone();

        match (setup, &mut self.encoder) {
            (Some(setup), Some((_, dialog))) => dialog.follow(&setup, window, cx),

            (Some(setup), None) => {
                let mut dialog = EncoderDialog::new(cx);
                let id = dialog.open(desktop, window, cx);

                dialog.follow(&setup, window, cx);
                self.encoder = Some((id, dialog));
            }

            (None, Some((id, _))) => {
                window.close_dialog_by_id(*id, cx);
                self.encoder = None;
            }

            (None, None) => {}
        }
    }
}

/// What a screen reader does not read by itself when a dialog opens or changes.
pub(super) fn spoken(desktop: &Desktop) -> News {
    Question::of(desktop).map_or_else(|| encoder::spoken(desktop), |question| question.spoken())
}

/// Surface and movement of both dialogs.
///
/// The title has to be plain text, because it also names the dialog for assistive technology.
fn frame(dialog: AlertDialog, title: impl Into<SharedString>, cx: &App) -> AlertDialog {
    dialog
        .centered()
        .entrance(DialogEntrance::FadeSlide)
        // In a narrow window the kit makes it smaller.
        .width(cx.grown(px(500.)))
        .p(px(20.))
        .rounded(radius::PLATE)
        .title(title.into())
}

/// Let the arrow and page keys scroll the body.
///
/// The focus stays on a button of the footer.
fn scrolled_by_keys(footer: impl IntoElement, scroll: &ScrollHandle) -> Div {
    let scroll = scroll.clone();

    div()
        .on_key_down(move |event, window, cx| {
            if scroll_by_key(event, &scroll) {
                window.refresh();
                cx.stop_propagation();
            }
        })
        .child(footer)
}

/// Scroll what the focus does not reach. Returns whether the key was one that scrolls.
pub(super) fn scroll_by_key(event: &KeyDownEvent, scroll: &ScrollHandle) -> bool {
    let after = after_key(&event.keystroke.key, scroll.offset().y, scroll);

    if let Some(offset) = after {
        scroll.set_offset(point(px(0.), offset));
    }

    after.is_some()
}
