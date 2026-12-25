//! The picture view: shelves of pictures in their own proportions.

use gpui_kit::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled, TestSupportExt as _,
    component::{h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};

use super::{
    HistoryPage,
    flight::Spot,
    lines::{CAPTION, Card, FRAME},
    readout::contain,
    record::Record,
    row::{for_the_pointer, name_line, pressable, surface_colors},
};
use crate::ui::{
    number::float,
    theme::{Palette as _, TypeRoles as _, layout, radius, tabular},
    widgets::{actions::icon, thumbnail::Thumbnail, tile::file_icon},
};

/// Name of a card for what appears only under the pointer.
const CARD: &str = "history-card";
/// What the button of the menu covers of the line below a picture.
const MENU: gpui_kit::Pixels = px(26.);
/// Below a wider picture the words never reach that button.
///
/// They stay as they are when the pointer comes.
const WIDE: gpui_kit::Pixels = px(140.);

impl HistoryPage {
    /// Pictures side by side. Their places are known already.
    pub(super) fn shelf(&self, cards: &[Card], cx: &Context<Self>) -> Div {
        let cards = cards.iter().filter_map(|card| {
            let record = self.records.items.get(card.index)?;

            Some(
                div()
                    .absolute()
                    .top_0()
                    .left(card.left)
                    .child(self.card(*card, record, cx)),
            )
        });

        shelf().children(cards.collect::<Vec<_>>())
    }

    /// The words below a picture in the view that was left. The picture itself travels.
    pub(super) fn past_caption(&self, card: Card, record: &Record, cx: &App) -> Div {
        div()
            .absolute()
            .top(FRAME + card.picture.height + px(2.))
            .left(card.left + FRAME)
            .w(card.picture.width)
            .child(self.caption_words(record, cx))
    }

    fn card(&self, card: Card, record: &Record, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_selected = self.selected == Some(record.id);
        let [_, hovered] = surface_colors(is_selected, cx);
        let option = self.option(
            div().id(("history-row", record.key())),
            card.index,
            record,
            is_selected,
            cx,
        );
        let surface = pressable(option, record, cx)
            .group(CARD)
            .hover(move |card| card.bg(hovered))
            .w(card.picture.width + FRAME * 2.)
            .p(FRAME)
            .rounded(radius::CONTROL)
            .child(self.picture(card, record, cx))
            .child(self.caption(card, record, is_selected, cx));

        self.with_menu(surface, record)
    }

    fn picture(&self, card: Card, record: &Record, cx: &App) -> AnyElement {
        let t = cx.tk();

        if record.picture.is_some() || record.is_awaited {
            // It is never enlarged, so a small one lies in the middle of its tile.
            let small = record
                .extent()
                .filter(|(_, height)| px(float(*height)) < card.picture.height)
                .map(|extent| contain(extent, card.picture));
            let thumbnail = Thumbnail::new(
                ("history-picture", record.key()),
                record.name.clone(),
                record.picture.as_ref(),
            );
            let picture = div()
                .relative()
                .child(
                    thumbnail
                        .awaited(true)
                        .away(self.flights.is_away(record.id, Spot::Small))
                        .size(small.unwrap_or(card.picture)),
                )
                .child(self.flights.place(record.id, Spot::Small));

            return h_flex()
                .w(card.picture.width)
                .h(card.picture.height)
                .justify_center()
                .when(small.is_some(), |tile| tile.bg(t.wash_strong))
                .child(picture)
                .into_any_element();
        }

        // Without a picture the name has to tell what it is.
        let tile = v_flex()
            .id(("history-tile", record.key()))
            .test_support()
            .w(card.picture.width)
            .h(card.picture.height)
            .rounded(radius::FLAG)
            .border_1()
            .border_color(t.ink.opacity(0.14))
            .bg(t.wash_strong);

        tile.p(px(10.))
            .gap(px(8.))
            .items_center()
            .justify_center()
            .child(
                icon(file_icon(&record.name))
                    .size(px(28.))
                    .text_color(t.ink_2),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_center()
                    .t_small()
                    .child(name_line(record).min_w_0()),
            )
            .into_any_element()
    }

    /// Time and link below the picture, and the menu where it is needed.
    ///
    /// Where both do not fit, the state of the link counts more.
    fn caption(&self, card: Card, record: &Record, is_selected: bool, cx: &Context<Self>) -> Div {
        let t = cx.tk();
        // Below a narrow picture the words have its room as long as it is not there.
        let more = for_the_pointer(div(), record)
            .absolute()
            .right(px(-2.))
            .bottom_0()
            .pl(px(4.))
            .bg(if is_selected { t.wash_strong } else { t.wash })
            .when(!is_selected, |more| {
                more.invisible().group_hover(CARD, Styled::visible)
            })
            .child(self.more(record, t.ink, cx));

        div()
            .relative()
            .h(cx.grown(CAPTION))
            .pt(px(2.))
            .when(is_selected || card.picture.width > cx.grown(WIDE), |line| {
                line.pr(MENU)
            })
            .group_hover(CARD, |line| line.pr(MENU))
            .child(self.caption_words(record, cx))
            .child(more)
    }

    /// The time, and the state of the link if there is one.
    fn caption_words(&self, record: &Record, cx: &App) -> Div {
        let t = cx.tk();
        // Each line of words is as high as the room for them, so the other one is out of sight.
        let height = cx.grown(CAPTION) - px(2.);
        let time = h_flex()
            .id(("history-time", record.key()))
            .test_support()
            .flex_none()
            .h(height)
            .t_small()
            .font_features(tabular())
            .text_color(t.ink_2)
            .child(self.time(record, cx));
        let status = self.status(record, cx).map(|status| {
            self.marked(record.id, status, cx)
                .id(("history-status", record.key()))
                .test_support()
                .min_w_0()
                .max_w_full()
                .h(height)
        });

        // The last line is the one that shows, and that is the link.
        h_flex()
            .w_full()
            .h(height)
            .flex_wrap_reverse()
            .content_end()
            .overflow_hidden()
            .gap_x(px(8.))
            .child(time)
            .children(status)
    }
}

/// The place of the cards on a line.
pub(super) fn shelf() -> Div {
    div().relative().ml(layout::EDGE - FRAME)
}
