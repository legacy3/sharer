//! Upload: which host makes the public links, and what follows from it.

use gpui_kit::{
    Context, Div, IntoElement, ParentElement as _, Styled as _, Window, component::h_flex, div, px,
};

use super::{
    SettingsPage,
    capture::more,
    form::{Form, groups, hint},
    unfold::{Steady, unfold},
};
use crate::{
    app::state::Tone,
    ui::{
        changes::Setting,
        hosts::facts,
        widgets::{
            actions::{plate, refuse},
            in_view::shown_as_a_whole,
            note::Note,
            setting::{SettingRow, setting_group},
        },
        words::{self, COMPUTER},
    },
};

impl SettingsPage {
    pub(super) fn upload(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let host = setting_group("host-title", "Host for public links")
            .child(hint(
                "Anyone with a link can open it until the host deletes the file.",
                cx,
            ))
            .children(unusable_host(form, window, cx))
            .child(self.host_table(form, window, cx))
            .children(self.chosen_host(form, window, cx));

        groups().child(host).child(when_it_uploads(form, cx))
    }
}

/// The saved host cannot be used yet, or not any more.
///
/// This stays until another state is saved, whatever is typed or chosen meanwhile.
/// Otherwise the rows below would move away under the hand that uses them.
fn unusable_host(
    form: &Form,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) -> Option<impl IntoElement + use<>> {
    let is_unusable = form.now.saved.upload_target().validate().is_err();
    let note = if is_unusable {
        way_to_usable_host(form, cx)
    } else {
        Note::new("unusable-host", Tone::Success, "Uploads are ready")
    };
    let note = shown_as_a_whole(div())
        .relative()
        .pt(px(14.))
        .pb(px(4.))
        .child(note);
    // A host that is gone has no row in the table that the save bar could lead to.
    let note = if form.draft().uploader_kind.is_available() {
        note
    } else {
        form.scroller.place(Setting::Host, note)
    };

    unfold("unusable-host-reveal", is_unusable, window, cx, |_, _| note)
}

fn way_to_usable_host(form: &Form, cx: &mut Context<SettingsPage>) -> Note {
    let kind = form.draft().uploader_kind;

    // It is kept until another one is chosen.
    if !kind.is_available() {
        let words = format!("{} no longer works", kind.name());

        return Note::new("unusable-host", Tone::Caution, words)
            .detail(facts(kind).remark.unwrap_or_default());
    }

    let note = Note::new("unusable-host", Tone::Caution, "Uploads are not ready yet");
    let (words, action) = if let Some(problem) = form.connection().problem() {
        let setting = problem.field.map_or(Setting::Host, Setting::Connection);
        let show = plate("show-unfinished", "Show", cx).on_click(cx.listener(
            move |page, _, window, cx| {
                page.lead_to(setting, window, cx);
            },
        ));

        (format!("{}.", problem.words), show)
    } else {
        let save = plate("save-host", "Save changes", cx)
            .on_click(cx.listener(|page, _, window, cx| page.save(window, cx)));

        (
            format!("Save your changes to use {}.", words::host(form.draft())),
            refuse(save, form.wait("You can save")),
        )
    };
    let note = note.detail(words);

    // The words about a host that is gone had no button either, and the height stays.
    if form.now.saved.uploader_kind.is_available() {
        note.action(h_flex().child(action))
    } else {
        note
    }
}

/// Choosing a host uploads nothing by itself. This says what does.
fn when_it_uploads(form: &Form, cx: &Context<SettingsPage>) -> Div {
    let (headline, words) = if form.draft().behavior.auto_upload_captures {
        let words = if form.connection().problem().is_some() {
            "Once the host above is set up."
        } else {
            "New captures are uploaded right away."
        };

        ("Every new capture", words.to_owned())
    } else {
        (
            "Only what you choose",
            format!("New captures stay on this {COMPUTER} until you upload them."),
        )
    };
    let row = SettingRow::new(
        headline,
        more(
            "change-uploads",
            "what gets uploaded",
            Setting::UploadCaptures,
            cx,
        ),
    )
    .help(words)
    .first();

    setting_group("when-title", "What gets uploaded").child(Steady::new("when-row", headline, row))
}
