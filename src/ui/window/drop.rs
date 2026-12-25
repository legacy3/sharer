//! Files dropped on the window.
//!
//! The whole page takes them.
//! While something is dragged over it, it says what dropping would do, or why it does nothing.

use gpui_kit::{
    AnyElement, App, Context, DragMoveEvent, ExternalPaths, InteractiveElement as _,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, component::v_flex, div, prelude::FluentBuilder as _, px,
};

use super::{CopyColor, Inspect, MainView};
use crate::{
    app::{desktop::Desktop, shell, state::UiState},
    ui::{
        assets::Lucide,
        lifetime::Promise,
        motion,
        theme::{Palette as _, TypeRoles as _, radius},
        widgets::{Named, actions::icon, verbs::job_refusal},
        words,
    },
};

const AREA: &str = "drop-area";

/// Files that somebody holds above the page.
#[derive(Debug, Default)]
pub(super) struct Held {
    /// They are there, and nobody has let go of them yet.
    are_above: bool,
    are_several: bool,
    answer: Answer,
}

/// What dropping would do, or why it does nothing: a title and a sentence.
type Answer = (SharedString, SharedString);

impl MainView {
    /// The area below the title bar with the page in it.
    pub(super) fn drop_area(
        &mut self,
        page: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Named {
        // gpui forgets the files as soon as they leave the window or are dropped.
        self.files.are_above &= cx.has_active_drag();

        let desktop = self.desktop.read(cx);
        let refusal = refusal(&desktop.state, self.files.are_several);
        let is_refused = refusal.is_some();

        // What was dropped changes the answer, but not on the curtain that is going away.
        if self.files.are_above {
            self.files.answer = answer(desktop, refusal);
        }

        let curtain = motion::presence(
            "drop-curtain",
            self.files.are_above,
            motion::QUICK,
            window,
            cx,
        );
        let curtain = curtain
            .should_render()
            .then(|| self::curtain(&self.files.answer, curtain.progress, cx));

        div()
            .id(AREA)
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .on_drag_move(
                cx.listener(|view, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    let is_above = event.bounds.contains(&event.event.position);

                    view.files.are_several = event.drag(cx).paths().len() > 1;

                    if std::mem::replace(&mut view.files.are_above, is_above) != is_above {
                        cx.notify();
                    }
                }),
            )
            .when(!is_refused, |area| {
                area.on_drop(|paths: &ExternalPaths, _, cx| {
                    let paths = paths.paths().to_vec();

                    shell::act(cx, |desktop| desktop.upload_dropped(&paths));
                })
            })
            .child(page)
            .children(curtain)
    }
}

/// The keys that belong to the picture on the bench.
pub(super) fn with_bench_keys(view: Named, cx: &Context<MainView>) -> Named {
    view.on_action(cx.listener(|view, _: &Inspect, window, cx| {
        view.capture
            .update(cx, |page, cx| page.toggle_inspection(window, cx));
    }))
    .on_action(cx.listener(|view, _: &CopyColor, _, cx| {
        view.capture.update(cx, |page, cx| page.copy_color(cx));
    }))
}

/// Lies over the page as long as files hang over it. The frame opens towards the edges.
fn curtain((title, detail): &Answer, progress: f32, cx: &App) -> Named {
    let t = cx.tk();
    let label = format!("{title}. {detail}");
    let words = v_flex()
        .items_center()
        .max_w(px(400.))
        .text_center()
        .child(icon(Lucide::Upload).size(px(26.)).text_color(t.public_fill))
        .child(
            div()
                .mt(px(12.))
                .t_title()
                .text_color(t.bench_ink)
                .child(title.clone()),
        )
        .child(
            div()
                .mt(px(4.))
                .text_color(t.bench_ink_2)
                .child(detail.clone()),
        );
    let frame = v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .rounded(radius::PLATE)
        .border_1()
        .border_dashed()
        .border_color(t.public_fill)
        .child(words);

    div()
        .id("drop-curtain")
        .test_support()
        .role(Role::Status)
        .aria_label(label)
        .absolute()
        .inset_0()
        .p(px(16. + 12. * (1. - progress)))
        .bg(t.bench)
        .opacity(progress)
        .child(frame)
}

fn answer(desktop: &Desktop, refusal: Option<SharedString>) -> Answer {
    refusal.map_or_else(
        || {
            let host = words::host(desktop.config());

            (
                format!("Drop to upload to {host}").into(),
                Promise::of(desktop.config()).sentence(),
            )
        },
        |reason| (reason, "Nothing is uploaded.".into()),
    )
}

/// Why a file cannot be uploaded right now.
fn refusal(state: &UiState, are_several: bool) -> Option<SharedString> {
    let needs_host = !state.settings.uploader_ready;

    job_refusal(state)
        .or_else(|| needs_host.then(|| "Choose a host first".into()))
        .or_else(|| are_several.then(|| "Drop a single file".into()))
}
