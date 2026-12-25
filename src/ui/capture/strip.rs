//! One line between bench and deck for what has to be decided or known first.
//!
//! There is never more than one. What stops the user comes before what is only good to know.

use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    component::{Sizable as _, h_flex, tooltip::Tooltip},
    div, px, rems,
};

use super::CapturePage;
use crate::{
    app::{
        capture::CAPTURE_OUTPUT_REQUIRED,
        desktop::Desktop,
        result::LOCAL_FILE_GONE,
        settings::DRAFT_DETAIL,
        shell,
        state::{Page, SettingsSection, Tone, UpdateState},
    },
    ui::{
        assets::Lucide,
        theme::{Palette as _, TypeRoles as _, layout},
        voice::News,
        widgets::{
            actions::{icon, plate, quiet_icon},
            note::tone_mark,
        },
        words,
    },
};

/// Name of the button that takes away what was only to be read.
const DISMISS: &str = "Dismiss";

/// What a button of the line asks of the controller.
type Act = fn(&mut Desktop);

/// Words and ways out of one line.
struct Line {
    id: &'static str,
    tone: Tone,
    headline: SharedString,
    detail: SharedString,
    action: Option<(&'static str, Act)>,
    /// Takes the line away, with the words of that button.
    dismiss: Option<(&'static str, Act)>,
}

impl CapturePage {
    pub(super) fn strip(&self, cx: &App) -> Option<impl IntoElement> {
        let line = line(self.desktop.read(cx))?;
        let t = cx.tk();
        let (mark, color) = tone_mark(line.tone, cx);
        let full = line.detail.clone();
        let words = h_flex()
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .child(div().flex_none().t_row().child(line.headline.clone()))
            .child(
                div()
                    .id("strip-detail")
                    .test_support()
                    .min_w_0()
                    .t_small()
                    .text_color(t.ink_2)
                    .truncate()
                    // The reason of a failure can be longer than the line.
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .child(line.detail.clone()),
            );
        let action = line.action.map(|(label, act)| {
            plate("strip-action", label, cx)
                .small()
                .on_click(move |_, _, cx| shell::act(cx, act))
        });
        let dismiss = line.dismiss.map(|(label, act)| {
            quiet_icon("strip-dismiss", Lucide::X, label)
                .on_click(move |_, _, cx| shell::act(cx, act))
        });

        let strip = h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.75))
            .px(layout::EDGE)
            .gap(px(8.))
            .border_t_1()
            .border_color(t.hairline)
            .child(icon(mark).flex_none().text_color(color))
            .child(words)
            .children(action)
            .children(dismiss);

        Some(
            strip
                .id(line.id)
                .test_support()
                .role(Role::Status)
                .aria_label(words::sentences([
                    line.headline.as_ref(),
                    line.detail.as_ref(),
                ])),
        )
    }
}

/// What a line can be about, the most urgent first.
const LINES: [fn(&Desktop) -> Option<Line>; 7] =
    [quitting, held, destination, failure, warning, draft, update];

/// What nothing else tells a screen reader. A job and an action have told the rest.
pub(in crate::ui) fn spoken(desktop: &Desktop) -> News {
    [quitting, held, warning, update]
        .into_iter()
        .find_map(|find| find(desktop))
        .map_or(News::Nothing, |line| {
            News::of(line.tone, [line.headline.as_ref(), line.detail.as_ref()])
        })
}

fn line(desktop: &Desktop) -> Option<Line> {
    LINES.iter().find_map(|find| find(desktop))
}

/// The user has asked to quit, and the running work goes first.
fn quitting(desktop: &Desktop) -> Option<Line> {
    desktop.quits_when_done().then(|| Line {
        id: "quits-when-done",
        tone: Tone::Neutral,
        headline: "ShareR quits when this is finished".into(),
        detail: SharedString::default(),
        action: Some(("Stay open", Desktop::stay_open)),
        dismiss: None,
    })
}

/// Captures that no folder has taken. Everything that can save them is one click away.
fn held(desktop: &Desktop) -> Option<Line> {
    let state = &desktop.state;

    if state.work.is_busy() {
        return None;
    }

    let (headline, discard) = match state.held.len() {
        0 => return None,

        1 => (words::NOT_SAVED.into(), "Discard this capture\u{2026}"),

        count => (
            format!("{count} captures are not saved yet").into(),
            "Discard these captures\u{2026}",
        ),
    };

    Some(Line {
        id: "capture-not-saved",
        tone: Tone::Failure,
        headline,
        detail: "Free up space or choose another folder, then try again.".into(),
        action: Some(("Try again", Desktop::retry_held)),
        dismiss: Some((discard, Desktop::ask_discard_held)),
    })
}

fn draft(desktop: &Desktop) -> Option<Line> {
    desktop.state.settings.dirty.then(|| Line {
        id: "unsaved-settings",
        tone: Tone::Neutral,
        headline: "Unsaved settings".into(),
        detail: DRAFT_DETAIL.into(),
        action: Some(("Review settings", |desktop| {
            desktop.show_page(Page::Settings);
        })),
        dismiss: None,
    })
}

/// Captures cannot go anywhere with the saved settings.
fn destination(desktop: &Desktop) -> Option<Line> {
    let behavior = &desktop.config().behavior;
    let (headline, detail) = if behavior.auto_upload_captures {
        if desktop.state.settings.uploader_ready {
            return None;
        }

        (
            "Uploads need a host",
            format!(
                "Choose a host, or keep new captures on this {}.",
                words::COMPUTER
            ),
        )
    } else {
        if behavior.save_captures {
            return None;
        }

        (
            "Choose where captures go",
            CAPTURE_OUTPUT_REQUIRED.to_owned(),
        )
    };

    Some(Line {
        id: "destination-missing",
        tone: Tone::Caution,
        headline: headline.into(),
        detail: detail.into(),
        action: Some(("Open settings", |desktop| {
            desktop.show_settings(SettingsSection::Upload);
        })),
        dismiss: None,
    })
}

/// A pressed button that could not do what it promises.
fn failure(desktop: &Desktop) -> Option<Line> {
    let notice = desktop
        .state
        .notice
        .as_ref()
        .filter(|notice| notice.failed && !notice.is_over(&desktop.state.work))
        // The readout says it beside what is left of the result.
        .filter(|notice| {
            notice.text != LOCAL_FILE_GONE || !desktop.state.latest.has_lost_its_file()
        })?;
    let (headline, detail) = notice.wait.map_or_else(
        || words::failure(&notice.text),
        |wait| (wait.reason.into(), words::reason(wait.instead)),
    );

    Some(Line {
        id: "failed-action",
        tone: notice.tone,
        headline,
        detail,
        action: None,
        dismiss: Some((DISMISS, Desktop::dismiss_notice)),
    })
}

fn warning(desktop: &Desktop) -> Option<Line> {
    let warning = desktop.state.warnings.first()?;

    Some(Line {
        id: "session-warning",
        tone: Tone::Caution,
        headline: words::safe(warning.what.as_deref().unwrap_or("Note")),
        detail: words::reason(&warning.reason),
        action: None,
        dismiss: Some((DISMISS, Desktop::dismiss_warning)),
    })
}

fn update(desktop: &Desktop) -> Option<Line> {
    let UpdateState::Available { version, .. } = &desktop.state.update else {
        return None;
    };

    Some(Line {
        id: "update-available",
        tone: Tone::Neutral,
        headline: format!("ShareR {} is available", words::safe(version)).into(),
        detail: "Download it from the project page.".into(),
        action: Some(("View release", |desktop| desktop.open_update())),
        dismiss: None,
    })
}
