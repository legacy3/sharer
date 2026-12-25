//! The readout of the latest result: its name, then each place with its actions.
//!
//! The history shows its selected record with the same [`Places`].

use gpui_kit::{
    App, Div, ParentElement as _, Styled as _, Window,
    component::{Sizable as _, h_flex, v_flex},
    div, px,
};
use sharer::presentation::format_size;

use super::{
    CapturePage,
    parts::{column, ended_attempt},
};
use crate::{
    app::{
        job::FailureStage,
        picture_file::HDR_JPEG,
        result::{LOCAL_FILE_GONE, saved_instead},
        state::{Tone, Work},
    },
    naming,
    ui::{
        changes::Setting,
        lifetime::LinkState,
        number::{clock, percent, percentage},
        places::{self, CHANGE_FOLDER, Places, PublicPart, Route, UPLOAD_FAILED},
        theme::{Palette as _, TypeRoles as _, layout, tabular},
        widgets::{
            Named,
            actions::plate,
            answers::CopyLook,
            heading::state_heading,
            note::Note,
            spoken::text,
            verbs::{Subject, Verb},
        },
        window::show_setting,
        words,
    },
};

pub(super) const MENU: &str = "result-menu";

impl CapturePage {
    pub(super) fn result(&self, window: &Window, cx: &App) -> Div {
        let places = self.places(cx);
        let subject = places.subject;
        let is_compact = layout::is_compact(window);
        let newer = ended_attempt(self.desktop.read(cx), cx).map(|attempt| {
            div()
                .pb(px(14.))
                .mb(px(14.))
                .border_b_1()
                .border_color(cx.tk().hairline)
                .child(attempt)
        });

        column()
            .children(newer)
            .child(self.title(subject, cx))
            .child(self.facts(cx))
            .children(self.problems(&places, cx))
            .children(places.main_actions(is_compact, cx))
            .children(
                subject
                    .has_file()
                    .then(|| places.here(self.route(window, cx), is_compact, cx)),
            )
            .child(places.public(self.public_part(&places, cx), cx))
    }

    /// The result for the parts that the history shares.
    fn places<'a>(&'a self, cx: &'a App) -> Places<'a> {
        let desktop = self.desktop.read(cx);
        let receipt = &desktop.state.latest.receipt;

        Places {
            subject: Subject::latest(&desktop.state),
            link: &receipt.link,
            state: LinkState::of_receipt(receipt),
            path: &receipt.local_path,
            is_out_of_reach: false,
            is_rescued: receipt.is_rescued,
            is_recorded: receipt.history_saved,
            answers: &self.answers,
            focus: &self.public_focus,
            desktop,
        }
    }

    fn title(&self, subject: Subject, cx: &App) -> Div {
        let name = words::safe(&self.state(cx).latest.receipt.display_name());
        let menu = self.menu(MENU, subject);
        let more = menu.button(cx);

        h_flex()
            .gap(px(8.))
            .child(
                state_heading("result-name", name.clone())
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis_middle(),
            )
            .child(
                div()
                    .flex_none()
                    .mr(-layout::OUTSET)
                    .child(menu.below(more, name)),
            )
    }

    /// Type, size in pixels, playing time, and size of the file on one line.
    ///
    /// The picture comes from the bench, which keeps it while the same file is read again.
    fn facts(&self, cx: &App) -> Named {
        let latest = &self.state(cx).latest;
        let receipt = &latest.receipt;
        let picture = self.bench.read(cx).picture();
        let name = receipt.display_name();
        let kind = match picture.map(|picture| picture.format) {
            // A chosen region is on the bench before its file has been read.
            Some("") if naming::is_hdr(&name) => Some(HDR_JPEG.to_owned()),
            None | Some("") => words::extension(&name),
            Some(format) => Some(format.to_owned()),
        };
        let extent = picture.map(|picture| {
            let (width, height) = picture.natural;

            words::pixels(width, height)
        });
        let playtime = latest
            .playtime
            .or_else(|| picture?.playtime)
            .map(|playtime| clock(playtime.as_secs().max(1)));
        let size = latest.size_bytes();
        let size = (size > 0).then(|| format_size(size));
        let facts = [kind, extent, playtime, size]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");

        text(facts)
            .t_small()
            .text_color(cx.tk().ink_2)
            .font_features(tabular())
            .truncate()
    }

    fn route(&self, window: &Window, cx: &App) -> Route {
        let t = cx.tk();
        let state = self.state(cx);
        let link = LinkState::of_receipt(&state.latest.receipt);
        let failure = state.latest.receipt.upload_failure.as_ref();
        let mut light = None;
        let (share, color) = match &state.work {
            Work::Uploading(upload) if state.is_uploading_latest() => {
                light = places::light(state, window, cx);

                (upload.progress, t.public_fill)
            }

            _ if link.works() => (1., t.public_fill),

            // The last attempt has an answer, whatever became of the one before it.
            _ if failure.is_some_and(|failure| failure.stage != FailureStage::UploadUnanswered) => {
                (self.bench.read(cx).reached(), t.danger_fill)
            }

            // It has left this computer, and nobody knows whether it has arrived.
            _ if link == LinkState::Unanswered => (1., t.control),

            _ => (0., t.public_fill),
        };

        Route {
            share,
            color,
            light,
        }
    }

    fn public_part(&self, places: &Places<'_>, cx: &App) -> PublicPart {
        let state = &places.desktop.state;

        if let Some(part) = places.under_way(cx) {
            return part;
        }

        if places.subject.offers(Verb::Upload)
            && let Some(failure) = &state.latest.receipt.upload_failure
        {
            let reached = self.bench.read(cx).reached();
            let heading = if (1..100).contains(&percent(reached)) {
                format!("Upload stopped at {}", percentage(reached)).into()
            } else {
                UPLOAD_FAILED.into()
            };

            return places.failed(heading, failure, cx);
        }

        places.settled(cx)
    }

    /// What else did not go as asked. The failed upload stands beside its button.
    fn problems(&self, places: &Places<'_>, cx: &App) -> Option<Div> {
        let latest = &self.state(cx).latest;
        let receipt = &latest.receipt;
        let is_gone = latest.has_lost_its_file();
        let is_unrecorded = !receipt.delete_url.is_empty() && !receipt.history_saved;
        let elsewhere = receipt.refused_folder.as_ref().map(|refused| {
            let place = saved_instead(&receipt.local_path).unwrap_or_default();
            let change =
                plate("change-folder", CHANGE_FOLDER, cx)
                    .small()
                    .on_click(|_, window, cx| {
                        show_setting(Setting::Folder, window, cx);
                    });

            Note::new("result-elsewhere", Tone::Caution, refused.headline())
                .detail(words::reason(&refused.reason))
                .detail(words::reason(&place))
                .action(change)
        });
        let gone = is_gone.then(|| {
            let note = Note::new("result-file-gone", Tone::Caution, LOCAL_FILE_GONE);

            if LinkState::of_receipt(receipt).works() {
                note.detail("Its public link still works.")
            } else {
                note
            }
        });
        let problems = receipt
            .problems
            .iter()
            .map(|problem| words::headline(problem))
            // The last word belongs to what cannot be made up for later.
            .chain(is_unrecorded.then(|| words::DELETION_LINK_AT_RISK.into()));
        let last = problems.clone().count().saturating_sub(1);
        let notes = problems
            .enumerate()
            .map(|(index, problem)| {
                let note = Note::new(("result-problem", index), Tone::Caution, problem);

                if is_unrecorded && index == last {
                    note.detail(words::DELETION_LINK_IS_NOWHERE)
                        .action(places.copy_deletion_link(CopyLook::Plate, cx))
                } else {
                    note
                }
            })
            .collect::<Vec<_>>();

        (is_gone || elsewhere.is_some() || !notes.is_empty()).then(|| {
            v_flex()
                .items_stretch()
                .mt(px(12.))
                .gap(px(8.))
                .children(gone)
                .children(elsewhere)
                .children(notes)
        })
    }
}
