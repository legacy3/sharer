//! The number of records, and the way to the other pages if there are any.

use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role,
    SharedString, StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window,
    component::{
        Disableable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems,
};
use sharer::history::{HistorySort, HistorySortColumn, SortDirection};

use super::{Body, HistoryPage, Successor};
use crate::{
    app::{
        desktop::Desktop,
        state::{HistoryLoad, HistoryState, Page, Tone},
    },
    ui::{
        assets::Lucide,
        number::grouped,
        theme::{Palette as _, TypeRoles as _, layout, tabular},
        voice::News,
        widgets::{
            actions::{icon, refuse},
            spoken::Spoken as _,
        },
    },
};

/// Height of the line below the list.
pub(super) const HEIGHT: Pixels = px(44.);

/// Where a button leads, as the list is sorted now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Direction {
    Back,
    Forth,
}

/// What the two directions are called.
struct Turns {
    back: &'static str,
    forth: &'static str,
}

impl Turns {
    const fn of(sort: HistorySort) -> Self {
        match (sort.column, sort.direction) {
            (HistorySortColumn::CreatedAt, SortDirection::Descending) => Self {
                back: "Newer",
                forth: "Older",
            },

            (HistorySortColumn::CreatedAt, SortDirection::Ascending) => Self {
                back: "Older",
                forth: "Newer",
            },

            _ => Self {
                back: "Previous",
                forth: "Next",
            },
        }
    }
}

impl HistoryPage {
    /// Whether there is a line with the number of records and the other pages.
    ///
    /// A single page needs no way to others, and a small window has it in its only bar.
    pub(super) fn has_footer(&self, window: &Window, cx: &App) -> bool {
        self.body == Body::Records
            && self.history(cx).page_count() > 1
            && !layout::is_compact(window)
    }

    /// Newer and older pages.
    pub(super) fn footer(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.tk();
        // The number belongs to the rows of before, and the new search has its own.
        let count = (!self.is_overdue()).then(|| {
            div()
                .id("history-total")
                .test_support()
                .spoken(self.found.clone())
                .child(self.found.clone())
        });

        h_flex()
            .flex_none()
            .h(cx.grown(HEIGHT))
            .px(layout::EDGE)
            .border_t_1()
            .border_color(t.hairline)
            .t_small()
            .text_color(t.ink_2)
            .child(div().flex_1().children(count))
            .child(self.pager(false, cx))
    }

    /// The way to the pages around this one. The `short` one has only arrows and numbers.
    pub(super) fn pager(&self, is_short: bool, cx: &Context<Self>) -> Div {
        let history = self.history(cx);
        let turns = Turns::of(history.sort);
        let (page, pages) = (history.page + 1, history.page_count());
        let spoken = page_words(history);
        let shown = if is_short {
            let [current, last] = [page, pages].map(grouped);

            format!("{current} / {last}").into()
        } else {
            spoken.clone()
        };
        let face = |name: &'static str| (!is_short).then_some(name);
        // Nothing is said at the ends, because the number beside the button tells it.
        // A reason would come up below the pointer that has just turned to the last page.
        let back = turn(
            "history-previous",
            turns.back,
            face(turns.back),
            Direction::Back,
            page > 1,
        )
        .on_click(cx.listener(|page, _, _, cx| page.previous_page(Successor::First, cx)));
        let forth = turn(
            "history-next",
            turns.forth,
            face(turns.forth),
            Direction::Forth,
            page < pages,
        )
        .on_click(cx.listener(|page, _, _, cx| page.next_page(cx)));
        // Nobody can go on from a page that is not there yet.
        let is_searching = self.is_searching(cx);
        let refusal = self.is_overdue().then_some(if is_searching {
            "Wait until the search is finished"
        } else {
            "Wait until this page is loaded"
        });

        h_flex()
            .flex_none()
            .gap(px(if is_short { 0. } else { 4. }))
            .t_small()
            .text_color(cx.tk().ink_2)
            .child(refuse(back, refusal))
            .child(
                div()
                    .id("history-page")
                    .test_support()
                    .when(!is_searching, |page| {
                        page.role(Role::Status).aria_label(spoken)
                    })
                    .px(px(if is_short { 4. } else { 8. }))
                    .font_features(tabular())
                    .whitespace_nowrap()
                    // The number is that of the last search. Its room stays.
                    .when(is_searching, Styled::invisible)
                    .child(shown),
            )
            .child(refuse(forth, refusal))
    }

    /// Tells screen readers how many records were found, whenever that changes.
    pub(super) fn count(&self) -> impl IntoElement + use<> {
        let words = match self.body {
            Body::Records | Body::Empty | Body::NoMatch => self.found.clone(),
            Body::Blank | Body::Checking | Body::Cancelled | Body::Failed => "".into(),
        };

        div()
            .id("history-count")
            .test_support()
            .when(!words.is_empty(), |count| {
                count.role(Role::Status).aria_label(words)
            })
            .absolute()
            .size(px(1.))
    }
}

/// A quiet button whose arrow points to where it leads. Without a `face` it is only the arrow.
fn turn(
    id: &'static str,
    name: &'static str,
    face: Option<&'static str>,
    direction: Direction,
    is_possible: bool,
) -> Button {
    let glyph = match direction {
        Direction::Back => Lucide::ChevronLeft,
        Direction::Forth => Lucide::ChevronRight,
    };
    let button = Button::new(id).ghost().small().disabled(!is_possible);

    match face {
        Some(words) => button
            .accessibility_label(name)
            .h(rems(1.75))
            .px(px(8.))
            .child(
                h_flex()
                    .gap(px(6.))
                    .t_body()
                    .when(direction == Direction::Forth, Styled::flex_row_reverse)
                    .child(icon(glyph))
                    .child(words),
            ),

        // The tooltip is the name as well.
        None if is_possible => button.icon(icon(glyph)).tooltip(name),

        None => button.icon(icon(glyph)).accessibility_label(name),
    }
}

/// The answer of a search, also of an emptied one, and the current page.
pub(in crate::ui) fn spoken(desktop: &Desktop) -> News {
    let state = &desktop.state;
    let history = &state.history;

    if state.page != Page::History || state.wizard.visible {
        return News::Nothing;
    }

    match history.load {
        HistoryLoad::Idle | HistoryLoad::Checking => News::Pending,

        HistoryLoad::Cancelled => News::of(Tone::Neutral, ["Search canceled"]),

        HistoryLoad::Failed => News::of(Tone::Failure, ["Could not load history"]),

        HistoryLoad::Loaded => {
            let found = match (history.is_unfiltered(), history.total) {
                // The page itself says that there is nothing yet.
                (true, 0) => SharedString::default(),
                (false, 0) => "No matches".into(),
                (_, _) => count_words(history),
            };
            let page = if history.page_count() > 1 {
                page_words(history)
            } else {
                SharedString::default()
            };

            News::of(Tone::Neutral, [found.as_ref(), page.as_ref()])
        }
    }
}

fn page_words(history: &HistoryState) -> SharedString {
    let [page, pages] = [history.page + 1, history.page_count()].map(grouped);

    format!("Page {page} of {pages}").into()
}

/// "60 entries" for the whole archive, and "30 matches" for a part of it.
pub(super) fn count_words(history: &HistoryState) -> SharedString {
    let total = history.total;
    let noun = match (history.is_unfiltered(), total) {
        (true, 1) => "entry",
        (true, _) => "entries",
        (false, 1) => "match",
        (false, _) => "matches",
    };

    format!("{} {noun}", grouped(total)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_and_matches_are_counted_in_words() {
        let words = |total, query: &str| {
            count_words(&HistoryState {
                total,
                query: query.to_owned(),
                ..HistoryState::default()
            })
        };

        assert_eq!(words(60, ""), "60 entries");
        assert_eq!(words(1, " "), "1 entry");
        assert_eq!(words(30, "png"), "30 matches");
        assert_eq!(words(1, "png"), "1 match");
        assert_eq!(words(0, "png"), "0 matches");
        assert_eq!(words(250_040, ""), "250,040 entries");
    }

    #[test]
    fn the_directions_follow_the_order() {
        let turns = |column, direction| Turns::of(HistorySort { column, direction });
        let newest = turns(HistorySortColumn::CreatedAt, SortDirection::Descending);
        let oldest = turns(HistorySortColumn::CreatedAt, SortDirection::Ascending);
        let largest = turns(HistorySortColumn::Size, SortDirection::Descending);

        assert_eq!((newest.back, newest.forth), ("Newer", "Older"));
        assert_eq!((oldest.back, oldest.forth), ("Older", "Newer"));
        assert_eq!((largest.back, largest.forth), ("Previous", "Next"));
    }
}
