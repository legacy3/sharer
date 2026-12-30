//! A question before something that cannot be undone.
//!
//! It names the thing it is about and shows its picture, so that nobody deletes the wrong file.
//! "Cancel" has the focus, and everything that is not the button means no.

use std::{cell::RefCell, ffi::OsStr, path::Path};

use gpui_kit::{
    App, Div, Entity, FocusHandle, InteractiveElement as _, ParentElement as _, Pixels, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window,
    component::{
        WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::{DialogFooter, DialogId},
        h_flex,
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, size,
};
use sharer::presentation::format_size;

use super::{GAP, frame, scrolled_by_keys};
use crate::{
    app::{
        desktop::Desktop,
        excerpt::Excerpt,
        history::HistoryRow,
        picture_file::Picture,
        shell,
        state::{ConfirmedAction, JobFile, Tone, UiState, Work},
    },
    ui::{
        changes::{self, Change},
        theme::{Palette as _, TypeRoles as _, radius},
        voice::News,
        widgets::{
            Named,
            actions::{danger_plate, plate, primary},
            spoken::{Spoken as _, text},
            thumbnail::Thumbnail,
            wheel::Wheel,
        },
        words,
    },
};

/// Title, explanation, and buttons need this much of a low window.
const BESIDE_THE_TARGET: Pixels = px(250.);
/// The target never gets higher than this, however long it is.
const HIGHEST_TARGET: Pixels = px(320.);

/// The words of a [`Confirmation`], without the action it carries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Question {
    title: &'static str,
    description: SharedString,
    target: SharedString,
    action: &'static str,
    subject: Subject,
}

/// What the question is about.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Subject {
    File(Capture),
    /// A file on its way to a host. Waiting for the end is the third answer.
    Upload(Capture),
    /// A file that goes to a host if the answer is yes.
    Outgoing(Capture),
    /// A text that goes to a host if the answer is yes.
    Text {
        excerpt: SharedString,
        /// Where it goes and how large it is, for example "To Litterbox, 1.2 KB".
        facts: SharedString,
    },
    /// A running recording. Its file is kept, so nothing is lost.
    Recording(Capture),
    /// Settings that are not saved yet. Saving them is the third answer.
    Changes(Vec<Change>),
}

impl Subject {
    /// Captures that no folder has taken, with the size of all of them.
    fn not_saved<'a>(target: &str, captures: impl Iterator<Item = &'a JobFile>) -> Self {
        let size = captures.map(|file| file.size_bytes).sum();

        Self::File(Capture::new(0, target, "Not saved".into(), size))
    }

    /// The file it is about, if it is one.
    const fn capture(&self) -> Option<&Capture> {
        match self {
            Self::File(file)
            | Self::Upload(file)
            | Self::Outgoing(file)
            | Self::Recording(file) => Some(file),
            Self::Text { .. } | Self::Changes(_) => None,
        }
    }
}

/// The capture that the question is about.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Capture {
    entry_id: i64,
    name: SharedString,
    /// Where it is and how large, for example "Pictures/ShareR, 18.9 KB".
    facts: SharedString,
}

impl Capture {
    fn new(entry_id: i64, name: &str, place: SharedString, size: u64) -> Self {
        let size = (size > 0).then(|| format_size(size).into());
        let facts = [Some(place), size]
            .into_iter()
            .flatten()
            .filter(|fact: &SharedString| !fact.is_empty())
            .collect::<Vec<_>>();

        Self {
            entry_id,
            name: words::safe(name),
            facts: facts.join(", ").into(),
        }
    }

    /// Its picture as far as it is decoded already. Nothing is read for a question.
    ///
    /// Everything without a record has the same number, so its picture could be of another file.
    fn picture(&self, state: &UiState) -> Option<Picture> {
        if self.entry_id == 0 {
            return None;
        }

        let latest = &state.latest;
        let history = &state.history;
        // Another program can remove the record of the latest result. The next one gets its number.
        let is_another = |row: &HistoryRow| {
            row.token.entry_id == self.entry_id && !latest.receipt.is_recorded_in(row)
        };
        let shown = || {
            let is_latest = latest.receipt.entry_id == self.entry_id
                && !history.rows.iter().chain(&history.recent).any(is_another);

            is_latest
                .then(|| latest.preview.picture().cloned())
                .flatten()
        };

        history
            .thumbnails
            .get(&self.entry_id)
            .cloned()
            .or_else(shown)
    }
}

impl Question {
    /// The question that the controller is asking.
    pub(super) fn of(desktop: &Desktop) -> Option<Self> {
        let confirmation = desktop.state.confirmation.as_ref()?;
        let subject = match &confirmation.action {
            ConfirmedAction::DiscardDraftAndQuit => {
                let draft = &desktop.state.settings.draft;

                Subject::Changes(changes::between(desktop.config(), draft))
            }

            ConfirmedAction::QuitDuringUpload => {
                let state = &desktop.state;
                let size = state.job_file.as_ref().map_or(0, |file| file.size_bytes);
                let host = words::host(desktop.config());

                Subject::Upload(Capture::new(
                    state.uploading_entry().unwrap_or_default(),
                    &confirmation.target,
                    format!("To {host}").into(),
                    size,
                ))
            }

            ConfirmedAction::StopRecordingAndQuit => {
                let size = match desktop.state.work {
                    Work::Recording(recording) => recording.size,
                    _ => None,
                };
                let facts = size.map_or_default(|(width, height)| words::pixels(width, height));

                Subject::Recording(Capture::new(0, &confirmation.target, facts.into(), 0))
            }

            ConfirmedAction::DiscardCapture => {
                Subject::not_saved(&confirmation.target, desktop.state.held.iter())
            }

            ConfirmedAction::DiscardCaptureAndQuit => {
                Subject::not_saved(&confirmation.target, desktop.state.held_in_memory())
            }

            ConfirmedAction::UploadAsItIs {
                file,
                capture,
                options,
            } => {
                let host = words::host_of(&options.uploader);

                Subject::Outgoing(Capture::new(
                    capture.as_ref().map_or(0, |entry| entry.id),
                    &confirmation.target,
                    format!("To {host}").into(),
                    file.len(),
                ))
            }

            ConfirmedAction::UploadText { text, options } => {
                let host = words::host_of(&options.uploader);
                let excerpt = Excerpt::of(text)?;
                let size = format_size(text.len());
                let lines = match excerpt.lines() {
                    0 | 1 => "1 line".to_owned(),
                    lines => format!("{lines} lines"),
                };

                Subject::Text {
                    excerpt: excerpt.text(),
                    facts: format!("To {host}, {size}, {lines}").into(),
                }
            }

            // The page belongs to the upload, so its link says which one it is.
            ConfirmedAction::OpenLatestDeletionPage { name, receipt } => {
                Subject::File(Capture::new(
                    receipt.entry_id,
                    name,
                    words::short_link(&receipt.link),
                    receipt.size_bytes,
                ))
            }

            ConfirmedAction::OpenHistoryDeletionPage(selection) => {
                let entry = &selection.entry;
                let place = words::short_link(&entry.link);

                Subject::File(Capture::new(
                    entry.id,
                    &entry.filename,
                    place,
                    entry.size_bytes,
                ))
            }

            ConfirmedAction::RemoveHistoryEntry(selection)
            | ConfirmedAction::DeleteLocalFile(selection) => {
                let entry = &selection.entry;
                let place = words::short_folder(&entry.local_path);
                // What goes away is this file, whatever its record knows about it.
                let name = Path::new(&entry.local_path)
                    .file_name()
                    .map_or(entry.filename.as_str().into(), OsStr::to_string_lossy);

                Subject::File(Capture::new(
                    entry.id,
                    &name,
                    place,
                    selection.row.size_bytes,
                ))
            }
        };

        Some(Self {
            title: confirmation.title,
            description: confirmation.description.clone().into(),
            target: words::safe(&confirmation.target),
            action: confirmation.action_label,
            subject,
        })
    }

    /// The changes, because nobody hears the rows of a list when its dialog opens.
    ///
    /// All texts are read together with the dialog, and would be heard twice.
    pub(super) fn spoken(&self) -> News {
        match &self.subject {
            Subject::Changes(changes) => {
                let changes = changes.iter().map(Change::sentence).collect::<Vec<_>>();

                News::of(Tone::Neutral, changes.iter().map(AsRef::as_ref))
            }

            Subject::File(_)
            | Subject::Upload(_)
            | Subject::Outgoing(_)
            | Subject::Text { .. }
            | Subject::Recording(_) => News::Nothing,
        }
    }

    /// Show it. The caller moves the focus to `cancel`.
    pub(super) fn open(
        &self,
        desktop: &Entity<Desktop>,
        cancel: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> DialogId {
        let question = self.clone();
        let desktop = desktop.clone();
        let cancel = cancel.clone();
        let scroll = ScrollHandle::new();
        // The dialog fades out after the file and its picture are gone.
        let picture = RefCell::new(None);

        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if picture.borrow().is_none() {
                let state = &desktop.read(cx).state;

                picture.replace(
                    question
                        .subject
                        .capture()
                        .and_then(|file| file.picture(state)),
                );
            }

            let target = question.target(picture.borrow().as_ref(), &scroll, window, cx);
            // Some screen readers read the texts of a dialog, and some its description.
            let explanation = div()
                .id("confirmation-explanation")
                .test_support()
                .absolute()
                .size_0()
                .spoken(question.description.clone());

            frame(dialog, question.title, cx)
                .description(question.description.clone())
                .child(target.child(explanation))
                .footer(question.footer(&cancel, &scroll, cx))
                .on_cancel(|_, _, cx| answer(false, cx))
                // Enter outside of the buttons.
                .on_ok(|_, _, cx| answer(false, cx))
        })
    }

    /// What it is about. A long name wraps, and everything that is too high scrolls.
    fn target(
        &self,
        picture: Option<&Picture>,
        scroll: &ScrollHandle,
        window: &Window,
        cx: &App,
    ) -> Div {
        let t = cx.tk();
        let room = window.viewport_size().height - cx.grown(BESIDE_THE_TARGET);
        let content = match &self.subject {
            Subject::File(file)
            | Subject::Upload(file)
            | Subject::Outgoing(file)
            | Subject::Recording(file) => h_flex()
                .items_start()
                .gap(px(12.))
                .p(px(10.))
                .child(mark(file, picture))
                .child(self.names(file, cx)),

            Subject::Text { excerpt, facts } => v_flex()
                .items_stretch()
                .gap(px(6.))
                .px(px(12.))
                .py(px(10.))
                .child(
                    div()
                        .id("confirmation-facts")
                        .test_support()
                        .spoken(facts.clone())
                        .t_small()
                        .text_color(t.ink_2)
                        .child(facts.clone()),
                )
                .child(
                    div()
                        .id("confirmation-text")
                        .test_support()
                        .spoken(excerpt.clone())
                        .t_body()
                        .child(excerpt.clone()),
                ),

            Subject::Changes(changes) => div().px(px(12.)).py(px(3.)).child(changes::list(
                "confirmation-changes",
                changes,
                cx,
            )),
        };
        let is_named = self
            .subject
            .capture()
            .is_some_and(|file| file.name == self.target);
        let area = div()
            .id("confirmation-target")
            .test_support()
            // Exactly as the controller names it, for a file with its whole path. A screen
            // reader leaves out a text that is called like the group around it.
            .when(!is_named, |area| {
                area.role(Role::Group).aria_label(self.target.clone())
            })
            .max_h(room.clamp(px(68.), cx.grown(HIGHEST_TARGET)))
            .overflow_y_scroll()
            .track_scroll(scroll)
            .child(content);

        div()
            .relative()
            .mt(px(4.))
            .rounded(radius::CONTROL)
            .overflow_hidden()
            .bg(if t.dark { t.chassis } else { t.wash })
            .child(area)
            .child(Wheel {
                id: "confirmation-wheel".into(),
                scroll: scroll.clone(),
            })
            .vertical_scrollbar(scroll)
    }

    /// The name decides, so it is complete. The path to it is in the tooltip.
    fn names(&self, file: &Capture, cx: &App) -> Named {
        let full = self.target.clone();
        let facts = (!file.facts.is_empty()).then(|| {
            div()
                .id("confirmation-facts")
                .test_support()
                .spoken(file.facts.clone())
                .t_small()
                .text_color(cx.tk().ink_2)
                .text_ellipsis_middle()
                .child(file.facts.clone())
                .when(full != file.name, |facts| {
                    facts.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                })
        });

        v_flex()
            .id("confirmation-names")
            .test_support()
            .items_stretch()
            .flex_1()
            .min_w_0()
            .child(text(file.name.clone()).t_section())
            .children(facts)
    }

    /// Equal parts, with "Cancel" first and the best answer last.
    fn footer(&self, cancel: &FocusHandle, scroll: &ScrollHandle, cx: &App) -> Div {
        let part = |button: Button| button.flex_1().min_w_0();
        let cancel = plate("confirmation-cancel", "Cancel", cx)
            .track_focus(cancel)
            .on_click(|_, _, cx| {
                answer(false, cx);
            });
        let accept = |button: Button| {
            button.on_click(|_, _, cx| {
                answer(true, cx);
            })
        };
        let buttons = DialogFooter::new().gap(GAP).child(part(cancel));
        let buttons = match &self.subject {
            Subject::File(_) => buttons.child(part(accept(
                Button::new("confirmation-accept")
                    .danger()
                    .label(self.action),
            ))),

            Subject::Outgoing(_) | Subject::Text { .. } | Subject::Recording(_) => buttons.child(
                part(accept(primary("confirmation-accept", self.action, cx))),
            ),

            Subject::Upload(_) => {
                let quit = danger_plate("confirmation-accept", self.action, cx);
                let wait = primary("confirmation-wait", "Quit when done", cx)
                    .on_click(|_, _, cx| shell::act(cx, Desktop::quit_when_done));

                buttons.child(part(accept(quit))).child(part(wait))
            }

            Subject::Changes(_) => {
                let discard = danger_plate("confirmation-accept", self.action, cx);
                let save = primary("confirmation-save", "Save and quit", cx)
                    .on_click(|_, _, cx| shell::act(cx, Desktop::save_and_quit));

                buttons.child(part(accept(discard))).child(part(save))
            }
        };

        scrolled_by_keys(buttons, scroll)
    }
}

/// The picture of the file, or the icon of its type.
fn mark(file: &Capture, picture: Option<&Picture>) -> Named {
    const SIZE: gpui_kit::Size<Pixels> = size(px(72.), px(48.));

    let mark = Thumbnail::new("confirmation-file", file.name.clone(), picture).size(SIZE);

    div()
        .id("confirmation-picture")
        .test_support()
        .when(picture.is_some(), |mark| {
            mark.role(Role::Image).aria_label("File preview")
        })
        .flex_none()
        .child(mark)
}

/// Answer the question. The layer stays until the controller has let go of it.
fn answer(accepted: bool, cx: &mut App) -> bool {
    shell::act(cx, |desktop| desktop.answer_confirmation(accepted));

    false
}
