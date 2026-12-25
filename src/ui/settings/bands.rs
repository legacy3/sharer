//! What stands above the save bar: a refused save, and messages of the other pages.
//!
//! Nothing floats over the settings, because it would cover the fields.
//! Every band has a button that closes it.

use gpui_kit::{
    App, Context, Div, IntoElement, ParentElement as _, Styled as _, Window, component::h_flex,
    div, px,
};

use super::{
    Margin, SettingsPage,
    form::{Form, edit},
    unfold::{lasting, unfold},
};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{Page, Tone},
    },
    ui::{
        assets::Lucide,
        messages::{self, Message},
        theme::{Palette as _, layout},
        widgets::{
            actions::{plate, quiet_icon, refuse},
            answers::{CopyButton, CopyLook},
            note::Note,
            reach,
        },
        words,
    },
};

/// A message of another page, which stays in the page until its band is closed.
#[derive(Debug)]
pub(super) struct News {
    message: Message,
    is_there: bool,
}

impl News {
    /// Take over what there is to tell, or let the last message go.
    pub(super) fn follow(last: Option<Self>, message: Option<Message>) -> Option<Self> {
        match message {
            Some(message) => Some(Self {
                message,
                is_there: true,
            }),

            None => last.map(|news| Self {
                is_there: false,
                ..news
            }),
        }
    }
}

impl SettingsPage {
    pub(super) fn news(
        &self,
        margin: Margin,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<impl IntoElement + use<>> {
        let is_there = self.news.as_ref().is_some_and(|news| news.is_there);
        let message = self.news.as_ref().map(|news| &news.message);

        // Without a message the area is known as closed, so that the first one opens it.
        unfold("news-band", is_there, window, cx, |_, cx| {
            band(margin, cx).children(message.map(|message| tell(message, cx)))
        })
    }

    /// Why the settings were not saved, in the words of whoever refused it.
    pub(super) fn refusal(
        &self,
        form: &Form,
        margin: Margin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let error = form.now.settings.error.clone();
        let is_there = error.is_some();
        // While the band closes, it still shows what it was about.
        let error = lasting("settings-error-words", error, window, cx);
        let headline = if error.is_from_storage || form.now.settings.dirty {
            "Your changes are not saved"
        } else {
            "Something went wrong"
        };
        let note = Note::new("settings-error", Tone::Failure, headline)
            .detail(words::reason(&error.reason));
        // Only then the cause lies outside of ShareR, and can be gone in a moment.
        let note = if error.is_from_storage {
            note.action(self.ways_out(form, cx))
        } else {
            note
        };
        let close = quiet_icon("dismiss-error", Lucide::X, "Dismiss")
            // Every edit clears the error, also one that changes nothing.
            .on_click(|_, _, cx| edit(cx, |_| {}));

        unfold("settings-error-band", is_there, window, cx, |_, cx| {
            // The cross stands on the line of the headline, above the ways out.
            let close = div().flex_none().mt(px(-4.)).child(close);

            band(margin, cx).child(line().items_start().child(words_of(note)).child(close))
        })
    }

    fn ways_out(&self, form: &Form, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let again = plate("save-again", "Try again", cx)
            .on_click(cx.listener(|page, _, window, cx| page.save(window, cx)));
        let open = plate("open-settings-folder", "Open folder", cx)
            .on_click(|_, _, cx| shell::act(cx, Desktop::open_settings_folder));
        let copy = CopyButton {
            label: "Copy details",
            icon: Lucide::Copy,
            look: CopyLook::Plate,
            answers: &self.answers,
        }
        .build("copy-error", cx, Desktop::copy_settings_error);

        reach::beside(h_flex())
            .flex_wrap()
            .gap(px(8.))
            .child(refuse(again, form.wait("You can save")))
            .child(open)
            .child(copy)
    }
}

fn band(margin: Margin, cx: &App) -> Div {
    let t = cx.tk();

    margin
        .beside(div().w_full())
        .py(px(12.))
        .border_t_1()
        .border_color(t.hairline)
        .bg(t.chassis)
        .child(reach::bar())
}

/// As wide as the settings above it.
fn line() -> Div {
    reach::beside(h_flex())
        .w_full()
        .max_w(layout::FORM)
        .mx_auto()
        .gap(px(8.))
}

/// Takes the room that the buttons beside it leave.
fn words_of(note: Note) -> Div {
    div().flex_1().min_w_0().child(note)
}

/// One message with the way to what it is about.
fn tell(message: &Message, cx: &App) -> Div {
    let show = message.leads_to_capture.then(|| {
        plate("show-capture", "Show", cx).on_click(|_, _, cx| {
            messages::dismiss(cx);
            shell::act(cx, |desktop| desktop.show_page(Page::Capture));
        })
    });
    let note =
        Note::new("news", message.tone, message.headline.clone()).detail(message.detail.clone());
    let close =
        quiet_icon("close-news", Lucide::X, "Dismiss").on_click(|_, _, cx| messages::dismiss(cx));

    line()
        .items_center()
        .child(words_of(note))
        .children(show)
        .child(close)
}
