//! Where a capture is, with everything that can be done there.
//!
//! The Capture page shows the latest result with it, and the history its selected record.

use std::time::Instant;

use gpui_kit::{
    AnyElement, App, ClickEvent, Div, Entity, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
    component::{button::Button, h_flex, tooltip::Tooltip, v_flex},
    div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _,
    px, relative, rems, white,
};
use sharer::config::AppConfig;

use super::{
    assets::Lucide,
    changes::Setting,
    hosts::{self, Connection, HostField},
    lifetime::{LinkState, Promise},
    motion,
    number::percentage,
    theme::{Palette as _, TypeRoles as _, layout, tabular},
    widgets::{
        actions::{icon, plate, quiet_line, refuse},
        answers::{Answers, CopyButton, CopyLook},
        commands::{explained, verb_icon},
        details::Details,
        place::{Place, glyph},
        spoken::{Spoken as _, text},
        verbs::{self, Link, Subject, Verb},
    },
    window::{bring_up_setting, second_press, show_setting},
    words,
};
use crate::app::{
    artifact::CaptureTarget,
    capture::cancelling_detail,
    desktop::Desktop,
    history::FOLDER_AWAY,
    job::FailureStage,
    launch::SystemSettings,
    result::RESCUED,
    shell,
    state::{Copied, Failure, SettingsSection, UiState, UploadWork, Work},
};

/// Heading of an upload that did not arrive, also for the row of its record.
pub(super) const UPLOAD_FAILED: &str = "Upload failed";
/// Leads to the field with the folder for new captures.
pub(super) const CHANGE_FOLDER: &str = "Change folder\u{2026}";
const COPY_LINK: &str = "copy-link";
const COPY_IMAGE: &str = "copy-image";
const COPY_FILE: &str = "copy-file";
/// Room for two lines of explanation. No state needs more, so the action below never moves.
const LINES: f32 = 2.25;
/// That many letters fit into them beside the smallest window.
const TWO_LINES: usize = 70;
/// What everybody asks first after a failed upload.
const SAFE: &str = words::by_system(
    "Your file is safe on this Mac.",
    "Your file is safe on this PC.",
);
/// A refused attempt says nothing about the one before it.
const EARLIER_ATTEMPT: &str = "An earlier attempt may have reached the host.";
/// Also for an upload whose file is not on the bench.
pub(super) const PROXY: &str = "Uploads go through the local proxy.";

/// The places of a capture, each with what can be done there.
pub(super) struct Places<'a> {
    pub subject: Subject,
    pub link: &'a str,
    pub state: LinkState,
    pub path: &'a str,
    /// Whether the folder of the file could not be opened.
    pub is_out_of_reach: bool,
    /// Whether the file is only here because it was not uploaded.
    pub is_rescued: bool,
    /// Whether the history keeps its links.
    pub is_recorded: bool,
    /// Lets the buttons that copy something say so.
    pub answers: &'a Entity<Answers>,
    pub focus: &'a PublicFocus,
    pub desktop: &'a Desktop,
}

/// Where the focus is in the public place, whatever can be done there right now.
///
/// Its buttons take each other's place, but none of them leaves the focus to one that uploads.
/// Whoever wants to open a link that has just ended would make the capture public again.
#[derive(Debug)]
pub(super) struct PublicFocus {
    /// Stays on the button that cancels an upload, and then opens the link.
    pub action: FocusHandle,
    /// Belongs to one capture. It must not stay here when the page shows another one.
    pub upload: FocusHandle,
    /// Says what the place is now. Its button is the next stop of Tab.
    pub heading: FocusHandle,
}

impl PublicFocus {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            action: cx.focus_handle(),
            upload: cx.focus_handle(),
            heading: cx.focus_handle(),
        }
    }

    /// Where the focus goes on, if an element of this place held it.
    pub(super) fn after(&self, window: &Window) -> Option<&FocusHandle> {
        let had_it = [&self.action, &self.upload, &self.heading]
            .iter()
            .any(|handle| handle.is_focused(window));

        [&self.action, &self.heading]
            .into_iter()
            .find(|handle| had_it && handle.is_rendered(window))
    }
}

/// Where the light on the way is while the host prepares its answer.
pub(super) fn light(state: &UiState, window: &Window, cx: &App) -> Option<f32> {
    match state.work {
        Work::Uploading(upload) if state.window.is_on_screen() => {
            motion::waiting_light(upload.transferred?, window, cx)
        }

        _ => None,
    }
}

/// Everything the public part shows. It has the same shape in every state.
pub(super) struct PublicPart {
    place: Place,
    heading: SharedString,
    color: Hsla,
    lines: Div,
    action: Option<Button>,
    /// Quiet commands below the action.
    more: Vec<AnyElement>,
    hint: Option<SharedString>,
}

impl PublicPart {
    /// Only the action, where there is no room for the explanation.
    pub(super) fn into_action(self) -> Option<Button> {
        self.action
    }
}

impl Places<'_> {
    /// The default action of the page, and the other thing that can be copied.
    pub(super) fn main_actions(&self, is_compact: bool, cx: &App) -> Option<Div> {
        let subject = self.subject;
        let copy = |verb: Verb, look| {
            CopyButton {
                label: verb.label(),
                icon: verb.icon(),
                look,
                answers: self.answers,
            }
            .build(button_of(verb).unwrap_or_default(), cx, move |desktop| {
                verb.act(subject.target, desktop);
            })
            .flex_1()
            .min_w_0()
            .px(px(8.))
            // Both labels just fit if each button gets the room that it needs.
            .when(is_compact, |button| button.flex_auto().px(px(4.)))
        };
        let copy = |verb, look| explained(copy(verb, look), verb, subject);
        let first = subject.primary_copy()?;
        // The file itself is in the menu, and the pixels are what most people want to paste.
        let second = [Verb::CopyImage, Verb::CopyFile]
            .into_iter()
            .find(|verb| subject.offers(*verb))
            .filter(|verb| *verb != first);
        let buttons = std::iter::once(copy(first, CopyLook::Primary))
            .chain(second.map(|verb| copy(verb, CopyLook::Plate)));

        Some(h_flex().mt(px(12.)).gap(px(8.)).children(buttons))
    }

    /// The file on this computer.
    pub(super) fn here(&self, route: Route, is_compact: bool, cx: &App) -> Div {
        let t = cx.tk();
        let subject = self.subject;
        let (folder, full) = (words::short_folder(self.path), words::folder(self.path));
        let run = |verb: Verb| {
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                shell::act(cx, |desktop| verb.act(subject.target, desktop));
            }
        };
        let path = div()
            .id("result-folder")
            .test_support()
            .spoken(full.clone())
            .t_small()
            .text_color(t.ink_2)
            .text_ellipsis_middle()
            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            .child(folder);
        let path = v_flex()
            .items_stretch()
            .child(path)
            .children(self.is_out_of_reach.then(|| {
                div()
                    .id("result-folder-away")
                    .test_support()
                    .spoken(FOLDER_AWAY)
                    .t_small()
                    .text_color(t.ink)
                    .child(FOLDER_AWAY)
            }))
            .children(self.is_rescued.then(|| {
                div()
                    .id("result-rescued")
                    .test_support()
                    .spoken(RESCUED)
                    .t_small()
                    .text_color(t.ink_2)
                    .child(RESCUED)
            }));
        let actions = [
            ("open-file", Verb::Open),
            ("show-in-folder", Verb::ShowInFolder),
        ];
        let content = if is_compact {
            // Icons keep the way to the public part short in a low window.
            h_flex()
                .mt(px(-20.))
                .mr(-layout::OUTSET)
                .pb(px(12.))
                .child(div().flex_1().min_w_0().pt(px(20.)).pr(px(4.)).child(path))
                .children(
                    actions.map(|(id, verb)| verb_icon(id, verb, subject).on_click(run(verb))),
                )
        } else {
            let halves = actions.map(|(id, verb)| {
                let half = plate(id, verb.label(), cx)
                    .flex_1()
                    .min_w_0()
                    .px(px(4.))
                    .on_click(run(verb));

                explained(half, verb, subject)
            });

            v_flex()
                .items_stretch()
                .pb(px(16.))
                .child(path)
                .child(h_flex().mt(px(8.)).gap(px(8.)).children(halves))
        };

        PlaceBlock {
            place: Place::Here,
            heading: words::on_this_computer(),
            heading_color: t.ink,
            route: Some(route),
            focus: None,
        }
        .build("result-here", content, cx)
        .mt(px(18.))
    }

    /// The place behind the link. `part` says how far the capture got there.
    pub(super) fn public(&self, part: PublicPart, cx: &App) -> Div {
        let t = cx.tk();
        let content = v_flex()
            .items_stretch()
            .child(part.lines.min_h(rems(LINES)).t_small().text_color(t.ink_2))
            .children(part.action.map(|action| action.mt(px(8.)).w_full()))
            .children(part.hint.map(|hint| {
                div()
                    .id("result-hint")
                    .test_support()
                    .spoken(hint.clone())
                    .mt(px(8.))
                    .t_small()
                    .text_color(t.ink_2)
                    .child(hint)
            }))
            .children((!part.more.is_empty()).then(|| {
                v_flex()
                    .mt(px(8.))
                    .mx(-layout::OUTSET)
                    .items_stretch()
                    .children(part.more)
            }));

        PlaceBlock {
            place: part.place,
            heading: part.heading,
            heading_color: part.color,
            route: None,
            focus: Some(&self.focus.heading),
        }
        .build("result-public", content, cx)
        .when(!self.subject.has_file(), |block| block.mt(px(18.)))
    }

    /// The upload of this capture, while it runs.
    pub(super) fn upload(&self) -> Option<UploadWork> {
        let state = &self.desktop.state;
        let shown = self.subject.entry_id;
        let is_shown = self.subject.target == CaptureTarget::Latest
            || (shown != 0 && shown == state.latest.receipt.entry_id);

        match state.work {
            Work::Uploading(upload) if is_shown && state.is_uploading_latest() => Some(upload),
            _ => None,
        }
    }

    /// The public part while the capture is on its way.
    pub(super) fn under_way(&self, cx: &App) -> Option<PublicPart> {
        let size = self.desktop.state.latest.size_bytes();

        self.upload()
            .map(|upload| sending(upload, size, self.focus, self.desktop, cx))
    }

    /// The public part while nothing is under way.
    pub(super) fn settled(&self, cx: &App) -> PublicPart {
        if self.state.works() {
            self.published(cx)
        } else if self.subject.has_file() {
            self.offer(cx)
        } else if self.subject.link == Link::Ended {
            self.ended_without_file(cx)
        } else {
            lost(cx)
        }
    }

    /// The public part after an upload that did not arrive. Its button tries it again.
    pub(super) fn failed(&self, heading: SharedString, failure: &Failure, cx: &App) -> PublicPart {
        let part = self.settled(cx);
        // Only the attempt that got no answer itself leaves the question open.
        let is_unanswered = failure.stage == FailureStage::UploadUnanswered;
        let mut more = Vec::new();

        more.extend(
            remedy_line(failure.stage, self.desktop.config()).map(IntoElement::into_any_element),
        );

        if let Some(details) = &failure.details {
            more.push(Details::new(words::reason(details)).into_any_element());
        }

        let reason = words::reason(&failure.reason);
        let reason = if self.state == LinkState::Unanswered && !is_unanswered {
            words::sentences([reason.as_ref(), EARLIER_ATTEMPT])
        } else if self.subject.has_file() {
            with_comfort(&reason)
        } else {
            reason
        };

        PublicPart {
            heading: if is_unanswered { part.heading } else { heading },
            color: if is_unanswered {
                part.color
            } else {
                cx.tk().danger
            },
            lines: div().child(
                div()
                    .id("upload-failure")
                    .test_support()
                    .spoken(reason.clone())
                    .child(reason),
            ),
            action: part.action.map(|action| action.label("Try again")),
            more,
            ..part
        }
    }

    pub(super) fn copy_deletion_link(&self, look: CopyLook, cx: &App) -> Button {
        let target = self.subject.target;

        CopyButton {
            label: Verb::CopyDeletionLink.label(),
            icon: Verb::CopyDeletionLink.icon(),
            look,
            answers: self.answers,
        }
        .build("copy-deletion-link", cx, move |desktop| {
            Verb::CopyDeletionLink.act(target, desktop);
        })
    }

    /// There is a link that works.
    fn published(&self, cx: &App) -> PublicPart {
        let t = cx.tk();
        let subject = self.subject;
        let words = self.state.words();
        let has_end = self.state.runs_out();
        let shown = words::short_link(self.link);
        let full = words::safe(self.link);
        let second = if has_end {
            "Anyone with the link can open it.".into()
        } else {
            words.clone()
        };
        let address = div()
            .id("result-link")
            .test_support()
            .spoken(full.clone())
            .text_color(t.public)
            .text_ellipsis_middle()
            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            .child(shown);
        let mut more = Vec::new();

        if subject.has_deletion_link {
            // Without a record the button stands above, beside the warning.
            if self.is_recorded {
                more.push(
                    self.copy_deletion_link(CopyLook::Line, cx)
                        .into_any_element(),
                );
            }

            more.push(
                quiet_line(
                    "open-deletion-page",
                    Verb::OpenDeletionPage.icon(),
                    Verb::OpenDeletionPage.label(),
                )
                .on_click(move |_, _, cx| {
                    shell::act(cx, |desktop| {
                        Verb::OpenDeletionPage.act(subject.target, desktop);
                    });
                })
                .into_any_element(),
            );
        }

        PublicPart {
            place: Place::Public,
            heading: if has_end { words } else { "Public".into() },
            color: t.public,
            lines: v_flex().items_stretch().child(address).child(text(second)),
            action: Some(
                plate("open-link", Verb::OpenLink.label(), cx)
                    .track_focus(&self.focus.action)
                    .icon(icon(Verb::OpenLink.icon()))
                    .tooltip(self.subject.hint(Verb::OpenLink))
                    .on_click(move |_, _, cx| {
                        shell::act(cx, |desktop| Verb::OpenLink.act(subject.target, desktop));
                    }),
            ),
            hint: (!subject.has_deletion_link)
                .then(|| hosts::without_deletion_link(self.link).into()),
            more,
        }
    }

    /// The file is only here, or its link has ended.
    fn offer(&self, cx: &App) -> PublicPart {
        let t = cx.tk();
        let desktop = self.desktop;
        let state = &desktop.state;
        let subject = self.subject;
        let has_ended = subject.link == Link::Ended;
        let has_host = state.settings.uploader_ready;
        let host = words::host(desktop.config());
        let promise = Promise::of(desktop.config());
        let explanation = if !has_host {
            "Choose a host to get a link.".into()
        } else if self.state == LinkState::Unanswered {
            "The host got the whole file, but this entry has no public link.".into()
        } else if has_ended {
            promise.renewal()
        } else {
            promise.audience()
        };
        let second = (!has_host && !has_ended && self.state != LinkState::Unanswered)
            .then_some("Nothing is uploaded until then.");
        // The address helps to recognize the link that somebody still has.
        let address =
            has_ended.then(|| text(words::short_link(self.link)).truncate().line_through());
        let refusal = verbs::job_refusal(state);
        let hint = (has_host && uses_proxy(desktop)).then(|| PROXY.into());
        let action = if has_host {
            let label = verbs::upload_label(subject, &host);
            let mark = icon(Lucide::Upload);
            // Without a color of its own it fades together with the words.
            let mark = if refusal.is_some() {
                mark
            } else {
                mark.text_color(t.public)
            };

            let upload = plate("upload-result", label, cx)
                .track_focus(&self.focus.upload)
                .icon(mark)
                .on_click(move |event, _, cx| {
                    if !second_press::is_repeated(event, cx) {
                        shell::act(cx, |desktop| Verb::Upload.act(subject.target, desktop));
                    }
                });

            explained(upload, Verb::Upload, subject)
        } else {
            plate("choose-host", "Choose a host\u{2026}", cx)
                .track_focus(&self.focus.action)
                .on_click(|_, _, cx| {
                    shell::act(cx, |desktop| desktop.show_settings(SettingsSection::Upload));
                })
        };

        PublicPart {
            place: Place::NotPublic,
            heading: self.state.words(),
            color: t.ink,
            lines: v_flex()
                .items_stretch()
                .max_h(rems(LINES))
                .overflow_hidden()
                .children(address)
                .child(text(explanation))
                .children(second.map(text)),
            action: Some(refuse(action, refusal)),
            more: Vec::new(),
            hint,
        }
    }

    /// Nothing is left but the record.
    fn ended_without_file(&self, cx: &App) -> PublicPart {
        PublicPart {
            place: Place::NotPublic,
            heading: self.state.words(),
            color: cx.tk().ink,
            lines: div().child(text("There is no local copy to upload again.")),
            action: None,
            more: Vec::new(),
            hint: None,
        }
    }
}

/// Where a capture is, with what can be done there.
///
/// A line joins consecutive places. During an upload the color of the next one advances on it.
struct PlaceBlock<'a> {
    place: Place,
    pub heading: SharedString,
    pub heading_color: Hsla,
    pub route: Option<Route>,
    /// Lets the heading have the focus when the button below it is another one now.
    pub focus: Option<&'a FocusHandle>,
}

/// The way to the next place.
#[derive(Clone, Copy, Debug)]
pub(super) struct Route {
    pub share: f32,
    pub color: Hsla,
    /// Where a light is on the line while the host prepares its answer.
    pub light: Option<f32>,
}

impl PlaceBlock<'_> {
    /// Put `content` below the heading.
    fn build(self, id: &'static str, content: Div, cx: &App) -> Div {
        let t = cx.tk();
        let route = self.route.map(|route| {
            div()
                .relative()
                .flex_1()
                .w(px(2.))
                .mt(px(5.))
                .bg(t.hairline)
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(relative(route.share.clamp(0., 1.)))
                        .bg(route.color),
                )
                .children(route.light.map(|light| passing(light, route.color)))
        });
        let rail = v_flex()
            .flex_none()
            .w(px(10.))
            .items_center()
            .pt(px(5.))
            .child(glyph(self.place, cx))
            .children(route);
        let heading = div()
            .id(id)
            .test_support()
            .role(Role::Heading)
            .aria_label(self.heading.clone())
            .t_row()
            .truncate()
            .text_color(self.heading_color)
            .when_some(self.focus, |heading, focus| {
                heading
                    .track_focus(focus)
                    // A press beside the controls leaves the focus where it is.
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
            })
            .child(self.heading);

        h_flex()
            .items_stretch()
            .gap(px(8.))
            .child(rail)
            .child(content_beside(heading, content))
    }
}

/// A light on a line of this color. It comes from above the line and leaves below it.
fn passing(place: f32, color: Hsla) -> Div {
    const HALF: Pixels = px(12.);

    let light = motion::mix(color, white(), 0.8);
    let half = |angle| {
        div().h(HALF).w_full().bg(linear_gradient(
            angle,
            linear_color_stop(color, 0.),
            linear_color_stop(light, 1.),
        ))
    };

    v_flex()
        .absolute()
        .left_0()
        .w_full()
        .top(relative(place))
        .mt(HALF * -2. * (1. - place))
        .child(half(180.))
        .child(half(0.))
}

fn content_beside(heading: impl IntoElement, content: Div) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .items_stretch()
        .child(heading)
        .child(content)
}

/// The file is gone, and there never was a link.
fn lost(cx: &App) -> PublicPart {
    PublicPart {
        place: Place::NotPublic,
        heading: "File unavailable".into(),
        color: cx.tk().ink,
        lines: div().child(text("There is no local file and no public link.")),
        action: None,
        more: Vec::new(),
        hint: None,
    }
}

/// The button that stands for a verb and answers for it. All others stand in the menu.
pub(super) const fn button_of(verb: Verb) -> Option<&'static str> {
    match verb {
        Verb::CopyLink => Some(COPY_LINK),
        Verb::CopyImage => Some(COPY_IMAGE),
        Verb::CopyFile => Some(COPY_FILE),
        _ => None,
    }
}

/// Let the button of the last job confirm what is on the clipboard since then.
pub(super) fn confirm(copied: Copied, answers: &Entity<Answers>, cx: &mut App) {
    let button = button_of(match copied {
        Copied::Image => Verb::CopyImage,
        Copied::Link => Verb::CopyLink,
    });

    if let Some(button) = button {
        answers.update(cx, |answers, cx| answers.answer(button.into(), cx));
    }
}

/// Cancel, and then stop waiting for a host that has the whole file already.
pub(super) fn cancel_button(upload: UploadWork, cx: &App) -> Button {
    let still_waits = upload.cancelling && upload.transferred.is_some() && !upload.abandoned;
    let label = if still_waits {
        "Stop waiting"
    } else {
        "Cancel upload"
    };
    let cancel = plate("cancel-upload", label, cx)
        .on_click(|_, _, cx| shell::act(cx, Desktop::cancel_upload));

    refuse(
        cancel,
        (upload.cancelling && !still_waits).then_some("Waiting for the connection to close"),
    )
}

/// The host has the whole file. The time shows that it goes on where nothing else moves.
pub(super) fn waiting(host: &str, since: Instant, shows_time: bool) -> String {
    match since.elapsed().as_secs() {
        seconds @ 1.. if shows_time => format!("Sent. Waiting for {host}, {seconds} s"),
        _ => format!("Sent. Waiting for {host}."),
    }
}

fn sending(
    upload: UploadWork,
    size: u64,
    focus: &PublicFocus,
    desktop: &Desktop,
    cx: &App,
) -> PublicPart {
    let host = words::host(desktop.config());
    let heading = if upload.cancelling {
        SharedString::from("Canceling upload")
    } else {
        format!("Uploading to {host}").into()
    };
    let amount = if upload.cancelling {
        text(cancelling_detail(upload))
    } else if let Some(since) = upload.transferred {
        text(waiting(&host, since, cx.reduce_motion())).truncate()
    } else {
        let progress = words::progress(upload.progress, size);
        let words = format!("{}, {progress}", percentage(upload.progress));

        div()
            .id("upload-progress")
            .test_support()
            .progress(heading.clone(), upload.progress, words.clone())
            .truncate()
            .child(words)
    };
    let copies = desktop.config().behavior.copy_link_after_upload && !upload.cancelling;

    PublicPart {
        place: Place::NotPublic,
        heading,
        color: cx.tk().ink,
        lines: v_flex()
            .items_stretch()
            .font_features(tabular())
            .child(amount)
            .children(copies.then(|| text("The link will be copied when it is ready.").truncate())),
        action: Some(cancel_button(upload, cx).track_focus(&focus.action)),
        more: Vec::new(),
        hint: None,
    }
}

/// Leads to the place where the cause can be removed.
#[derive(Clone, Copy, Debug)]
pub(super) enum Remedy {
    /// The focus goes to this one.
    Setting(Setting),
    Section(SettingsSection),
    /// The system decides who may see the screen.
    ScreenAccess,
}

impl Remedy {
    pub(super) fn go(self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Setting(setting) => show_setting(setting, window, cx),

            Self::Section(section) => {
                shell::act(cx, |desktop| desktop.show_settings(section));
            }

            Self::ScreenAccess => ask_for_access(cx),
        }
    }

    /// The same from a slip, while the main window is away.
    pub(super) fn go_there(self, cx: &mut App) {
        shell::act(cx, Desktop::dismiss_slip);

        match self {
            Self::Setting(setting) => bring_up_setting(setting, cx),

            Self::Section(section) => shell::act(cx, |desktop| {
                desktop.show_settings(section);
                desktop.open_settings();
            }),

            Self::ScreenAccess => ask_for_access(cx),
        }
    }
}

/// Why an upload has failed, and that the file is safe if there is room.
///
/// The place of the file says the same, so nothing may move for it.
pub(super) fn with_comfort(reason: &SharedString) -> SharedString {
    let has_room = reason.chars().count() + SAFE.chars().count() < TWO_LINES;

    if has_room {
        words::sentences([reason.as_ref(), SAFE])
    } else {
        reason.clone()
    }
}

fn ask_for_access(cx: &mut App) {
    shell::act(cx, |desktop| {
        desktop.open_system_settings(SystemSettings::ScreenAccess);
    });
}

/// Where the cause can be removed. A missing file or an empty clipboard needs no other host.
///
/// `config` is what the attempt has used, and tells which key it was.
pub(super) fn remedy(stage: FailureStage, config: &AppConfig) -> Option<(&'static str, Remedy)> {
    let hosts = Remedy::Section(SettingsSection::Upload);
    let field = |field: Option<HostField>| {
        field.map_or(hosts, |field| Remedy::Setting(Setting::Connection(field)))
    };

    match stage {
        FailureStage::Access => Some(("Open System Settings", Remedy::ScreenAccess)),

        FailureStage::Save => Some((CHANGE_FOLDER, Remedy::Setting(Setting::Folder))),

        FailureStage::Settings => {
            let problem = Connection::of(config).problem();

            Some((
                "Open settings",
                field(problem.and_then(|problem| problem.field)),
            ))
        }

        FailureStage::UploadKey => {
            let key = Connection::of(config).key_field();
            // An address has no key, only a login.
            let label = if key == Some(HostField::Address) {
                "Check the login\u{2026}"
            } else {
                "Check the key\u{2026}"
            };

            Some((label, field(key)))
        }

        FailureStage::Upload | FailureStage::UploadTimedOut | FailureStage::UploadUnanswered => {
            Some(("Choose another host\u{2026}", hosts))
        }

        FailureStage::Capture
        | FailureStage::CaptureCanceled
        | FailureStage::Source
        | FailureStage::Changed
        | FailureStage::Metadata
        | FailureStage::Unseen
        | FailureStage::UploadCancelled => None,
    }
}

/// The same way out for the place below a button that tries it again.
pub(super) fn remedy_line(stage: FailureStage, config: &AppConfig) -> Option<Button> {
    remedy(stage, config).map(|(label, way)| {
        quiet_line("remedy", Lucide::Settings, label)
            .on_click(move |_, window, cx| way.go(window, cx))
    })
}

/// Whether uploads go through a proxy, by a setting or by the command line.
pub(super) fn uses_proxy(desktop: &Desktop) -> bool {
    desktop.proxy_is_forced() || desktop.config().privacy.require_tor
}
