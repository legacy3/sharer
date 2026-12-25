//! Pieces that the states of the readout share.

use std::path::Path;

use gpui_kit::{
    App, Div, ParentElement as _, SharedString, Styled as _,
    component::{Sizable as _, v_flex},
    prelude::FluentBuilder as _,
    px,
};

use crate::{
    app::{desktop::Desktop, shell, state::Tone},
    ui::{
        places::{remedy, remedy_line},
        theme::{Palette as _, layout},
        widgets::{
            actions::{icon, plate},
            details::Details,
            note::Note,
            verbs::Verb,
        },
        words,
    },
};

/// The column of the readout with its margins.
pub(super) fn column() -> Div {
    v_flex().items_stretch().w_full().p(layout::EDGE)
}

/// An attempt that ended without what was asked for, with the next step.
///
/// A file that was chosen or dropped does not have to be found once more.
pub(super) fn ended_attempt(desktop: &Desktop, cx: &App) -> Option<Div> {
    let latest = &desktop.state.latest;
    let unsent = latest.unsent.as_deref();
    let name = unsent
        .and_then(Path::file_name)
        .map(|name| words::safe(&name.to_string_lossy()));
    let send = |label: SharedString| {
        plate("ended-attempt-action", label, cx)
            .icon(icon(Verb::Upload.icon()).text_color(cx.tk().public))
            .on_click(|_, _, cx| shell::act(cx, Desktop::retry_unsent))
    };
    let Some(failure) = &latest.ended else {
        // Another host was chosen since. Why the last one failed does not matter any more.
        let label = format!("Upload to {}", words::host(desktop.config()));
        let note = Note::new("ended-attempt", Tone::Neutral, "Not uploaded")
            .file(Some(name?))
            .action(send(label.into()).small());

        return Some(v_flex().items_stretch().child(note));
    };
    let note = Note::new(
        "ended-attempt",
        failure.stage.tone(),
        failure.stage.status(),
    )
    .file(name)
    .detail(words::reason(&failure.reason));
    let step = if unsent.is_some() {
        Some(send("Try again".into()))
    } else {
        remedy(failure.stage, desktop.config()).map(|(label, way)| {
            plate("ended-attempt-action", label, cx)
                .on_click(move |_, window, cx| way.go(window, cx))
        })
    };
    let note = match step {
        Some(step) => note.action(step.small()),
        None => note,
    };
    let other_way = unsent.and_then(|_| remedy_line(failure.stage, desktop.config()));
    let details = failure
        .details
        .as_ref()
        .map(|details| Details::new(words::reason(details)));

    let attempt = v_flex().items_stretch().child(note).when(
        other_way.is_some() || details.is_some(),
        |attempt| {
            attempt.child(
                v_flex()
                    .items_stretch()
                    .mt(px(4.))
                    // Below the words of the note, which begin beside its icon.
                    .ml(px(16.))
                    .children(other_way)
                    .children(details),
            )
        },
    );

    Some(attempt)
}
