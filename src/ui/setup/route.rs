//! Below the example: where a new capture is, and how far it goes.
//!
//! It is the summary of the setup and follows every choice.

use gpui_kit::{
    App, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    component::{h_flex, tooltip::Tooltip, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, relative,
};

use super::draft::{Draft, NOT_PUBLIC};
use crate::ui::{
    motion,
    theme::{Palette as _, TypeRoles as _, layout},
    widgets::place::{Place, glyph},
};

/// Both places with the way between them. It is as high as the deck.
pub(super) fn route(draft: &Draft, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let t = cx.tk();
    let is_public = draft.is_public();
    let target = if is_public { 1. } else { 0. };
    // The same spring as on the ruler above, so that both arrive together.
    let share = motion::follow("setup-route", target, window, cx).clamp(0., 1.);
    let (here, folder) = draft.here();
    let label = format!(
        "New captures: {here}, {folder}. {}, {}",
        draft.public(),
        public_detail(draft, is_public)
    );
    // In a small window the words need the room more than the line.
    let (gap, shortest) = if layout::is_compact(window) {
        (px(8.), px(8.))
    } else {
        (px(12.), px(24.))
    };
    let way = div()
        .flex_1()
        .min_w(shortest)
        .h(px(2.))
        .bg(t.hairline)
        .child(div().h_full().w(relative(share)).bg(t.public_fill));
    let here = Stop {
        mark: here_mark(draft, cx),
        words: here,
        color: if draft.saves { t.local } else { t.ink_2 },
    };
    // The words change when the line is half way. They are faint around that moment.
    let has_arrived = share >= 0.5;
    let detail = public_detail(draft, has_arrived);
    let (words, color) = if has_arrived {
        (draft.public_at_the_host(), t.public)
    } else {
        (NOT_PUBLIC.into(), t.ink_2)
    };
    let public = Stop {
        mark: public_mark(share, cx),
        words,
        color,
    };
    let clarity = 2_f32.mul_add(share, -1.).abs();
    let clarity = if share <= 0. || share >= 1. {
        1.
    } else {
        clarity
    };
    let path = draft.saves.then(|| draft.folder.path.clone());
    let folder = detail_line(folder, cx)
        .id("setup-folder")
        .test_support()
        .when_some(path, |folder, path| {
            folder.tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
        });
    // The status decides, so only the folder gives way to a lack of room.
    let public = public
        .with(detail_line(detail, cx))
        .id("setup-public")
        .test_support()
        .flex_none()
        .max_w(relative(0.6));
    let places = h_flex()
        .size_full()
        .px(layout::EDGE)
        .gap(gap)
        .child(here.with(folder).min_w_0())
        .child(way)
        .child(public.opacity(clarity));

    div()
        .id("setup-summary")
        .test_support()
        .role(Role::Status)
        .aria_label(label)
        .h(layout::deck_height(window))
        .border_t_1()
        .border_color(t.hairline)
        .child(places)
}

fn public_detail(draft: &Draft, is_public: bool) -> SharedString {
    if is_public {
        format!("On {}", draft.host_name).into()
    } else {
        "Until you upload it".into()
    }
}

fn here_mark(draft: &Draft, cx: &App) -> Div {
    if draft.saves {
        return glyph(Place::Here, cx);
    }

    div()
        .flex_none()
        .size(px(10.))
        .border(px(1.5))
        .rounded(px(1.5))
        .border_color(cx.tk().control)
}

/// The circle fills when the line has reached it.
fn public_mark(share: f32, cx: &App) -> Div {
    let reached = ((share - 0.75) * 4.).clamp(0., 1.);

    div()
        .relative()
        .flex_none()
        .size(px(10.))
        .child(glyph(Place::NotPublic, cx).absolute().inset_0())
        .child(
            glyph(Place::Public, cx)
                .absolute()
                .inset_0()
                .opacity(reached),
        )
}

/// One end of the way.
struct Stop {
    mark: Div,
    words: SharedString,
    color: Hsla,
}

impl Stop {
    fn with(self, detail: impl IntoElement) -> Div {
        let heading = div()
            .t_row()
            .text_color(self.color)
            .truncate()
            .child(self.words);
        let words = v_flex()
            .min_w_0()
            .items_stretch()
            .child(heading)
            .child(detail);

        h_flex()
            .items_start()
            .gap(px(8.))
            .child(div().pt(px(5.)).child(self.mark))
            .child(words)
    }
}

/// Both ends of a long path or address say more than its middle.
fn detail_line(words: SharedString, cx: &App) -> Div {
    div()
        .t_small()
        .text_color(cx.tk().ink_2)
        .text_ellipsis_middle()
        .child(words)
}
