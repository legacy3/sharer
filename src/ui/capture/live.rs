//! The readout while something new is being captured, recorded, or uploaded.

use gpui_kit::{
    App, Div, InteractiveElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    component::{h_flex, v_flex},
    div, px, rems,
};
use sharer::presentation::format_size;

use super::{CapturePage, parts::column};
use crate::{
    app::state::{Latest, RecordingWork, UploadWork, Work},
    ui::{
        number::{clock, percentage},
        places::{PROXY, cancel_button, uses_proxy, waiting},
        theme::{Palette as _, TypeRoles as _, tabular},
        widgets::{
            heading::{section_heading, state_heading},
            place::{Place, place_line},
            spoken::{Spoken as _, text},
            thumbnail::Thumbnail,
        },
        words,
    },
};

impl CapturePage {
    pub(super) fn working(&self, cx: &App) -> Div {
        let live = match self.state(cx).work.clone() {
            Work::Recording(recording) => self.recording(recording, cx),
            Work::Uploading(upload) => self.sending(upload, cx),
            _ => self.waiting(cx),
        };

        column().child(live).children(self.previous(cx))
    }

    /// A recording, with the only clock of the page.
    fn recording(&self, work: RecordingWork, cx: &App) -> Div {
        let t = cx.tk();
        let elapsed = work.started.elapsed().as_secs();
        // The light changes with the seconds, so it proves that the clock runs.
        // It does not fade: a recording films this computer, which has better things to draw.
        let light = if cx.reduce_motion() || elapsed.is_multiple_of(2) {
            1.
        } else {
            0.35
        };
        let desktop = self.desktop.read(cx);
        let config = desktop.config();
        let (place, destination) = if work.uploads {
            let host = words::host(config);

            (Place::Public, format!("Will be public on {host}"))
        } else {
            (Place::Here, format!("Stays on this {}", words::COMPUTER))
        };
        let size = work.size.map(|(width, height)| {
            let size = words::pixels(width, height);

            div()
                .id("recording-size")
                .test_support()
                .spoken(size.clone())
                .mt(px(2.))
                .t_small()
                .text_color(t.ink_2)
                .font_features(tabular())
                .child(size)
        });
        let limit = words::recording_limit(work);
        let time = h_flex()
            .mt(px(4.))
            .gap(px(12.))
            .child(
                div()
                    .size(px(12.))
                    .rounded_full()
                    .bg(t.local_fill.opacity(light)),
            )
            .child(
                div()
                    .id("recording-time")
                    .test_support()
                    .role(Role::Timer)
                    .aria_label(clock(elapsed))
                    .t_live()
                    .font_features(tabular())
                    .child(clock(elapsed)),
            );

        v_flex()
            .items_stretch()
            .child(state_heading("recording-title", "Recording region"))
            .child(time)
            .children(size)
            .child(text(limit).mt(px(2.)).t_small().text_color(t.ink_2))
            .child(
                div()
                    .id("recording-place")
                    .test_support()
                    .spoken(destination.clone())
                    .mt(px(14.))
                    .child(place_line(place, destination, cx)),
            )
    }

    /// An upload whose file is not on the bench.
    fn sending(&self, work: UploadWork, cx: &App) -> Div {
        let t = cx.tk();
        let desktop = self.desktop.read(cx);
        let host = words::host(desktop.config());
        let heading = if work.cancelling {
            "Canceling upload".into()
        } else {
            SharedString::from(format!("Uploading to {host}"))
        };
        let detail = match work.transferred {
            // Nothing here moves meanwhile.
            Some(since) if !work.cancelling => waiting(&host, since, true).into(),
            _ => words::safe(&desktop.state.status.detail),
        };
        let cancel = cancel_button(work, cx)
            .track_focus(&self.public_focus.action)
            .w_full()
            .mt(px(14.));
        let file = desktop.state.job_file.as_ref().map(|file| {
            let name = words::safe(&file.name);
            let size = (file.size_bytes > 0).then(|| format_size(file.size_bytes));

            h_flex()
                .mt(px(2.))
                .gap(px(8.))
                .t_small()
                .text_color(t.ink_2)
                .child(
                    div()
                        .id("upload-name")
                        .test_support()
                        .spoken(name.clone())
                        .min_w_0()
                        .text_ellipsis_middle()
                        .child(name),
                )
                .children(size.map(|size| text(size).flex_none().font_features(tabular())))
        });

        v_flex()
            .items_stretch()
            .child(state_heading("upload-title", heading.clone()))
            .children(file)
            .child(
                div()
                    .id("upload-progress")
                    .test_support()
                    .progress(heading, work.progress, percentage(work.progress))
                    .mt(px(4.))
                    .t_live()
                    .font_features(tabular())
                    .child(percentage(work.progress)),
            )
            .child(
                div()
                    .mt(px(2.))
                    .min_h(rems(2.25))
                    .t_small()
                    .text_color(t.ink_2)
                    .font_features(tabular())
                    .child(text(detail)),
            )
            .child(cancel)
            .children(
                uses_proxy(desktop).then(|| text(PROXY).mt(px(8.)).t_small().text_color(t.ink_2)),
            )
    }

    /// Short work that cannot be stopped.
    fn waiting(&self, cx: &App) -> Div {
        let status = &self.state(cx).status;
        let headline = words::safe(status.headline.trim_end_matches('\u{2026}'));

        v_flex()
            .items_stretch()
            .child(state_heading("work-title", headline))
            .child(
                text(words::safe(&status.detail))
                    .mt(px(2.))
                    .t_small()
                    .text_color(cx.tk().ink_2),
            )
    }

    /// What was there before is safe, and it comes back if the new attempt fails.
    fn previous(&self, cx: &App) -> Option<Div> {
        let Latest {
            receipt, preview, ..
        } = &self.state(cx).latest;

        if receipt.is_empty() {
            return None;
        }

        let name = words::safe(&receipt.display_name());

        Some(
            v_flex()
                .items_stretch()
                .mt(px(22.))
                .pt(px(14.))
                .border_t_1()
                .border_color(cx.tk().hairline)
                .child(section_heading("previous-title", "Previous capture"))
                .child(
                    h_flex()
                        .mt(px(8.))
                        .gap(px(10.))
                        .child(Thumbnail::new(
                            "previous-picture",
                            name.clone(),
                            preview.picture(),
                        ))
                        .child(div().min_w_0().t_row().text_ellipsis_middle().child(name)),
                ),
        )
    }
}
