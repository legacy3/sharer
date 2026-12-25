//! `FFmpeg` is offered for recordings as MP4, and its download is shown.
//!
//! The dialog keeps its size while its content changes, so the buttons stay where they are.
//! It ends with the news that recordings work now, and with the button that starts one.

use std::{
    cell::{Cell, RefCell},
    mem,
};

use gpui_kit::{
    App, ClickEvent, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
    component::{
        Sizable as _, WindowExt as _,
        button::Button,
        dialog::{DialogFooter, DialogId},
        h_flex,
        progress::Progress,
        scroll::ScrollableElement as _,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, relative, rems,
};

use super::{GAP, frame, scrolled_by_keys};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{EncoderPhase, EncoderSetup, Tone},
    },
    ui::{
        motion,
        number::{self, percent, percentage},
        theme::{Palette as _, TypeRoles as _, tabular},
        voice::News,
        widgets::{
            actions::{icon, plate, primary},
            note::tone_mark,
            spoken::text,
            wheel::Wheel,
        },
        words,
    },
};

/// Title, buttons, and margins need this much of a low window.
const BESIDE_THE_MESSAGE: Pixels = px(170.);

/// The open dialog and where its focus belongs.
#[derive(Debug)]
pub(super) struct EncoderDialog {
    cancel: FocusHandle,
    way_out: FocusHandle,
    /// The phase that the focus belongs to.
    followed: Option<mem::Discriminant<EncoderPhase>>,
}

impl EncoderDialog {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            cancel: cx.focus_handle(),
            way_out: cx.focus_handle(),
            followed: None,
        }
    }

    /// Show it. The first [`Self::follow`] sets the focus.
    pub(super) fn open(
        &self,
        desktop: &Entity<Desktop>,
        window: &mut Window,
        cx: &mut App,
    ) -> DialogId {
        let desktop = desktop.clone();
        let choices = Choices {
            cancel: self.cancel.clone(),
            way_out: self.way_out.clone(),
            action: Cell::new(Action::Download),
        };
        // The dialog fades out after the state has let go of it.
        let last = RefCell::new(EncoderSetup::default());
        // Title and message of the phase that is leaving stay until they are invisible.
        let shown = RefCell::new(EncoderSetup::default());
        let scroll = ScrollHandle::new();

        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if let Some(setup) = &desktop.read(cx).state.encoder {
                last.replace(setup.clone());
            }

            let setup = last.borrow();
            let phase = mem::discriminant(&setup.phase);
            let (visible, share) = motion::swap("encoder-words", phase, window, cx);

            if visible == phase {
                shown.replace(setup.clone());
            }

            let shown = shown.borrow();
            let title = title(&shown);
            let ink = cx.tk().ink.opacity(share);
            let body = body(&shown, &scroll, window, cx).opacity(share);
            let footer = choices.footer(&setup, window, cx);

            frame(dialog, title, cx)
                .text_color(ink)
                .child(body)
                .footer(scrolled_by_keys(footer, &scroll))
                .on_cancel(|_, _, cx| {
                    leave(cx);

                    false
                })
                .on_ok(|_, _, _| false)
        })
    }

    /// Put the focus on the button that makes sense in this phase.
    ///
    /// It only moves when the buttons change, not with every report of the progress.
    pub(super) fn follow(&mut self, setup: &EncoderSetup, window: &mut Window, cx: &mut App) {
        let phase = mem::discriminant(&setup.phase);

        if self.followed.replace(phase) == Some(phase) {
            return;
        }

        let offered = Action::of(setup);

        let target = if offered.is_some() {
            &self.way_out
        } else {
            &self.cancel
        };

        target.focus(window, cx);
    }
}

/// The default action of a phase, which is the last button.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Download,
    TryAgain,
    /// The only way to record where there is no download.
    RecordAsWebp,
    Record,
}

impl Action {
    const fn of(setup: &EncoderSetup) -> Option<Self> {
        match setup.phase {
            EncoderPhase::Offered | EncoderPhase::Failed if !setup.download_available => {
                Some(Self::RecordAsWebp)
            }

            EncoderPhase::Offered => Some(Self::Download),

            EncoderPhase::Failed => Some(Self::TryAgain),

            EncoderPhase::Ready => Some(Self::Record),

            EncoderPhase::Downloading { .. } | EncoderPhase::Cancelling { .. } => None,
        }
    }

    fn button(self, cx: &App) -> Button {
        match self {
            Self::Download => primary("encoder-download", "Download FFmpeg", cx)
                .on_click(|_, _, cx| shell::act(cx, Desktop::download_encoder)),

            Self::TryAgain => primary("encoder-download", "Try again", cx)
                .on_click(|_, _, cx| shell::act(cx, Desktop::download_encoder)),

            Self::RecordAsWebp => primary("encoder-webp", "Record as WebP", cx)
                .on_click(|_, _, cx| shell::act(cx, Desktop::record_as_webp)),

            Self::Record => primary("encoder-record", "Record region", cx)
                .on_click(|_, _, cx| shell::act(cx, Desktop::record_with_encoder)),
        }
    }
}

/// The buttons, which share the width evenly in every phase.
#[derive(Debug)]
struct Choices {
    cancel: FocusHandle,
    way_out: FocusHandle,
    /// The default action, which keeps its words while it makes room for "Cancel".
    action: Cell<Action>,
}

impl Choices {
    fn footer(
        &self,
        setup: &EncoderSetup,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let action = Action::of(setup);
        let has_webp = matches!(action, Some(Action::Download | Action::TryAgain));

        if let Some(action) = action {
            self.action.set(action);
        }

        // Equal parts of a row that is one gap wider than the footer.
        let part = match action {
            Some(_) if has_webp => 1. / 3.,
            Some(_) => 0.5,
            None => 0.,
        };
        let webp_part = if has_webp { part } else { 0. };
        let part = Part::follow("encoder-action", part, window, cx);
        let webp_part = Part::follow("encoder-webp", webp_part, window, cx);
        let webp = plate("encoder-webp", "Record as WebP", cx)
            .on_click(|_, _, cx| shell::act(cx, Desktop::record_as_webp));
        let way_out = self.action.get().button(cx).track_focus(&self.way_out);
        let row = h_flex()
            .flex_1()
            .min_w_0()
            .ml(-GAP)
            .child(self.cancel(setup, cx))
            .children(webp_part.show(webp))
            .children(part.show(way_out));

        DialogFooter::new().child(row)
    }

    /// It takes the whole width while it is the only choice.
    fn cancel(&self, setup: &EncoderSetup, cx: &App) -> Div {
        let is_cancelling = matches!(setup.phase, EncoderPhase::Cancelling { .. });
        let label = match setup.phase {
            EncoderPhase::Cancelling { .. } => "Canceling\u{2026}",
            EncoderPhase::Ready => "Close",
            _ => "Cancel",
        };
        let button = plate("encoder-cancel", label, cx)
            .track_focus(&self.cancel)
            .loading(is_cancelling)
            .on_click(|event: &ClickEvent, _, cx| {
                // It grows under the pointer after a click on the download.
                if event.click_count() < 2 {
                    leave(cx);
                }
            })
            .w_full();

        div().flex_1().min_w_0().pl(GAP).child(button)
    }
}

/// The part of the row that one button has now. It is on its way to another one.
#[derive(Clone, Copy, Debug)]
struct Part {
    now: f32,
    share: f32,
    is_wanted: bool,
}

impl Part {
    fn follow(id: &'static str, wanted: f32, window: &mut Window, cx: &mut App) -> Self {
        let is_wanted = wanted > 0.;
        let share = if is_wanted { 1. } else { 0. };

        Self {
            now: motion::ease((id, "part"), wanted, motion::REVEAL, window, cx),
            share: motion::ease((id, "share"), share, motion::REVEAL, window, cx),
            is_wanted,
        }
    }

    /// Words without enough room are cut off at the edge, not squeezed.
    fn show(self, button: Button) -> Option<Div> {
        let is_moving = self.share < 1.;

        (self.now > 0.).then(|| {
            div()
                .flex()
                .flex_none()
                .w(relative(self.now))
                .pl(GAP * self.share)
                .opacity(self.share)
                // At rest the focus ring lies outside of the button.
                .when(is_moving, |part| part.overflow_hidden().relative())
                .child(button.px(px(8.)).flex_grow(1.).flex_shrink_0())
                // A button that leaves cannot be pressed any more.
                .when(!self.is_wanted, |part| {
                    part.child(div().absolute().inset_0().occlude())
                })
        })
    }
}

/// The steps after the offer, which is read together with the dialog.
pub(super) fn spoken(desktop: &Desktop) -> News {
    let Some(setup) = &desktop.state.encoder else {
        return News::Nothing;
    };
    let title = title(setup);
    let (tone, message) = match setup.phase {
        EncoderPhase::Offered => return News::Nothing,

        // The message counts the bytes.
        EncoderPhase::Downloading { .. } | EncoderPhase::Cancelling { .. } => {
            (Tone::Working, SharedString::default())
        }

        EncoderPhase::Failed => (Tone::Failure, words::failure(&setup.message).1),

        EncoderPhase::Ready => (Tone::Success, words::reason(&setup.message)),
    };

    News::of(tone, [title.as_ref(), message.as_ref()])
}

fn title(setup: &EncoderSetup) -> SharedString {
    match setup.phase {
        EncoderPhase::Offered => "MP4 recordings need FFmpeg".into(),
        EncoderPhase::Downloading { .. } => "Downloading FFmpeg".into(),
        EncoderPhase::Cancelling { .. } => "Canceling download".into(),
        EncoderPhase::Failed => words::failure(&setup.message).0,
        EncoderPhase::Ready => "FFmpeg is ready".into(),
    }
}

/// The message of the controller, with the bar below it while something is running.
fn body(setup: &EncoderSetup, scroll: &ScrollHandle, window: &Window, cx: &App) -> Div {
    let area = v_flex()
        .items_stretch()
        // Three lines, which is what the offer needs.
        .min_h(rems(3.75));
    let text = |words: SharedString| text(words).flex_1().min_w_0().t_body();
    let mark = |tone: Tone| {
        let (name, color) = tone_mark(tone, cx);

        h_flex().h(rems(1.25)).child(icon(name).text_color(color))
    };

    let (EncoderPhase::Downloading { progress } | EncoderPhase::Cancelling { progress }) =
        setup.phase
    else {
        let (mark, message) = match setup.phase {
            EncoderPhase::Failed => (Some(mark(Tone::Failure)), words::failure(&setup.message).1),
            EncoderPhase::Ready => (Some(mark(Tone::Success)), words::reason(&setup.message)),
            _ => (None, words::reason(&setup.message)),
        };
        let content = h_flex()
            .items_start()
            .gap(px(8.))
            .children(mark)
            .child(text(message));

        return area.child(scrolling(content, scroll, window, cx));
    };

    area.gap(px(10.))
        .child(
            h_flex()
                .items_start()
                .gap(px(16.))
                .child(text(words::safe(&setup.message)).font_features(tabular()))
                .children(progress.map(|progress| {
                    div()
                        .flex_none()
                        .t_row()
                        .font_features(tabular())
                        .child(percentage(progress))
                })),
        )
        .child(
            Progress::new("encoder-progress")
                .with_size(px(6.))
                .loading(progress.is_none())
                .value(number::float(percent(progress.unwrap_or_default())))
                .color(cx.tk().ink)
                .accessibility_label("Download progress"),
        )
}

/// The reason of a failure can be as long as the libraries like.
fn scrolling(message: Div, scroll: &ScrollHandle, window: &Window, cx: &App) -> Div {
    let room = window.viewport_size().height - cx.grown(BESIDE_THE_MESSAGE);

    div()
        .relative()
        .child(
            div()
                .id("encoder-message")
                .test_support()
                .max_h(room)
                .overflow_y_scroll()
                .track_scroll(scroll)
                .child(message),
        )
        .child(Wheel {
            id: "encoder-message-wheel".into(),
            scroll: scroll.clone(),
        })
        .vertical_scrollbar(scroll)
}

fn leave(cx: &mut App) {
    shell::act(cx, Desktop::cancel_encoder_setup);
}
