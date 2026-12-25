//! Search, filters, view, and order in one line above the list.
//!
//! Nothing in it changes its width while somebody types.

use gpui_kit::{
    Anchor, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, Styled as _, TestSupportExt as _, Window,
    component::{
        Sizable as _, h_flex,
        input::Input,
        tab::{Tab, TabBar},
    },
    div,
    prelude::FluentBuilder as _,
    px, rems,
};
use sharer::{
    config::HistoryView,
    history::{HistoryFilter, HistorySort, HistorySortColumn, PERIODS, SortDirection, days},
};

use super::{Body, HistoryPage, record::order_words};
use crate::{
    app::shell,
    ui::{
        assets::Lucide,
        dates,
        number::{float, grouped},
        theme::{Palette as _, TypeRoles as _, layout, tabular},
        widgets::{
            actions::{icon, quiet_icon},
            menu::opening,
            popup::{Entry, Menu},
            segments::{Segments, picture_segments},
        },
    },
};

/// Every filter with its id and its name.
const FILTERS: [(HistoryFilter, &str, &str); 3] = [
    (HistoryFilter::All, "filter-all", "All"),
    (HistoryFilter::LocalOnly, "filter-local", "Not uploaded"),
    (HistoryFilter::Uploaded, "filter-uploaded", "Uploaded"),
];
const VIEWS: [(HistoryView, Lucide, &str); 2] = [
    (HistoryView::List, Lucide::List, "List"),
    (HistoryView::Pictures, Lucide::LayoutGrid, "Grid"),
];
const COLUMNS: [(HistorySortColumn, &str); 4] = [
    (HistorySortColumn::CreatedAt, "Date"),
    (HistorySortColumn::Filename, "Name"),
    (HistorySortColumn::Size, "Size"),
    (HistorySortColumn::ExpiresAt, "Link expiration"),
];
/// The button for the days, inside the search field.
const DAYS: Pixels = px(24.);
/// Width of one digit in the size of a row.
const DIGIT: f32 = 7.8;

impl HistoryPage {
    pub(super) fn toolbar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.tk();
        let is_compact = layout::is_compact(window);
        let field = div()
            .id("history-search")
            .relative()
            .flex_1()
            .min_w(rems(6.875))
            .max_w(rems(27.5))
            .on_key_down(cx.listener(Self::leave_search))
            .child(
                Input::new(&self.search)
                    .bg(t.well)
                    .aria_label("Search history")
                    .cleanable(true)
                    .prefix(icon(Lucide::Search).text_color(t.ink_2))
                    .suffix(div().w(DAYS - px(6.))),
            )
            // Inside of the field it would light up the frame of the field when it has the focus.
            .child(
                h_flex()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(4.))
                    .child(days_button(cx)),
            );

        h_flex()
            .flex_none()
            .h(rems(if is_compact { 3. } else { 3.25 }))
            .px(layout::EDGE)
            .gap(px(if is_compact { 8. } else { 12. }))
            .border_b_1()
            .border_color(t.hairline)
            .child(field)
            .child(self.filters(cx))
            .child(div().flex_none().ml_auto().child(self.views(cx)))
            .child(self.order(cx))
    }

    /// The field keeps Escape while it has text. Down goes into the list.
    fn leave_search(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event.keystroke.key.as_str(), "escape" | "down") {
            cx.stop_propagation();
            self.focus.focus(window, cx);
        }
    }

    /// Which part of the history is listed. The mark glides to the chosen one.
    fn filters(&self, cx: &Context<Self>) -> TabBar {
        let page = cx.entity();
        let active = self.history(cx).filter;
        let selected = FILTERS.iter().position(|(filter, ..)| *filter == active);

        TabBar::new("history-filter")
            .segmented()
            .small()
            .flex_none()
            .children(FILTERS.map(|filter| self.filter(filter, cx)))
            .when_some(selected, TabBar::selected_index)
            .on_click(move |index, _, cx| {
                if let Some((filter, ..)) = FILTERS.get(*index) {
                    page.update(cx, |page, cx| {
                        page.search(Some(*filter), cx);
                    });
                }
            })
    }

    /// One part of the history with the number of its matches.
    ///
    /// The number is left out while it is that of another search. Its room stays.
    fn filter(
        &self,
        (filter, id, name): (HistoryFilter, &'static str, &'static str),
        cx: &Context<Self>,
    ) -> Tab {
        let counts = self.history(cx).counts;
        let is_known = matches!(self.body, Body::Records | Body::NoMatch) && !self.is_overdue();
        let count = counts.of(filter);
        let widest = grouped(self.widest.of(filter).max(count));
        let spoken = if is_known {
            format!("{name}, {count}")
        } else {
            name.to_owned()
        };
        let face = h_flex()
            .id(id)
            .test_support()
            .gap(px(5.))
            .t_row()
            .child(name)
            .child(
                h_flex()
                    .min_w(px(DIGIT * float(widest.chars().count())))
                    .justify_center()
                    .font_weight(FontWeight::NORMAL)
                    .font_features(tabular())
                    .text_color(cx.tk().ink_2)
                    .children(is_known.then(|| grouped(count))),
            );

        Tab::new().aria_label(spoken).child(face)
    }

    fn views(&self, cx: &Context<Self>) -> Segments {
        let page = cx.entity();
        let selected = VIEWS.iter().position(|(view, ..)| *view == self.view);

        picture_segments(
            "history-view",
            "View",
            VIEWS.map(|(_, glyph, name)| (glyph, name)),
            selected,
            move |index, window, cx| {
                if let Some((view, ..)) = VIEWS.get(index) {
                    page.update(cx, |page, cx| page.show_view(*view, window, cx));
                }
            },
        )
    }

    /// The selected record keeps its height in the window.
    fn show_view(&mut self, view: HistoryView, window: &mut Window, cx: &mut Context<Self>) {
        // The arrow keys belong to the pictures now, unless they are changing the view.
        if !window.last_input_was_keyboard() {
            self.focus.focus(window, cx);
        }

        if self.view == view {
            return;
        }

        self.viewport.anchor = self
            .position()
            .and_then(|position| self.viewport.place_of(position));
        self.viewport.must_reveal = true;
        self.leaving.clear();
        self.past = Some(self.viewport.past(self.view));
        self.flights.rearrange(&self.records.items, cx);
        self.arrange_anew();
        self.view = view;
        shell::act(cx, |desktop| desktop.set_history_view(view));
        cx.notify();
    }

    fn order(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let sort = self.history(cx).sort;
        let page = cx.entity();
        let label = format!("Sort: {}", order_words(sort));

        let button = quiet_icon("history-sort", Lucide::ArrowDownUp, label)
            .size(px(30.))
            .mr(px(-7.));

        opening(button, Anchor::TopRight, move |_| order_menu(sort, &page))
    }
}

/// The periods that can be searched for. The words in the field say which one it is.
///
/// Any other day can be typed, as it stands above its captures.
fn days_button(cx: &Context<HistoryPage>) -> impl IntoElement + use<> {
    let page = cx.entity();
    let button = quiet_icon("history-days", Lucide::CalendarDays, "Search by date")
        .size(DAYS)
        .text_color(cx.tk().ink_2);

    opening(button, Anchor::TopRight, move |cx| days_menu(&page, cx))
}

/// Puts the words of a period into the search, or takes them out again.
fn days_menu(page: &Entity<HistoryPage>, cx: &App) -> Menu {
    let query = page.read(cx).search.read(cx).value().trim().to_lowercase();
    let has_day = days(&query, dates::today()).is_some();
    let write = |words: &'static str| {
        let page = page.clone();

        move |window: &mut Window, cx: &mut App| {
            page.update(cx, |page, cx| page.search_for(words, window, cx));
        }
    };
    let clear = write("");
    let any = Entry::choice("Any time", !has_day, move |window, cx| {
        // Other words than those of a day stay.
        if has_day {
            clear(window, cx);
        }
    });
    let periods =
        PERIODS.map(|period| Entry::choice(period, period.to_lowercase() == query, write(period)));

    Menu::new("Search by date")
        .width(rems(10.))
        .group([any])
        .group(periods)
}

/// What the records are ordered by, and in which direction.
fn order_menu(sort: HistorySort, page: &Entity<HistoryPage>) -> Menu {
    type Order = fn(&mut HistoryPage, HistorySort, &mut Context<HistoryPage>);

    let item = |name: &'static str, is_current: bool, order: Order, wanted: HistorySort| {
        let page = page.clone();

        Entry::choice(name, is_current, move |_, cx| {
            page.update(cx, |page, cx| order(page, wanted, cx));
        })
    };
    let columns = COLUMNS.map(|(column, name)| {
        item(
            name,
            sort.column == column,
            |page, wanted, cx| {
                if page.history(cx).sort.column != wanted.column {
                    page.sort_by(wanted.column, cx);
                }
            },
            HistorySort { column, ..sort },
        )
    });
    let directions = [SortDirection::Descending, SortDirection::Ascending].map(|direction| {
        item(
            direction_words(sort.column, direction),
            sort.direction == direction,
            HistoryPage::sort_like,
            HistorySort { direction, ..sort },
        )
    });

    Menu::new("Sort by")
        .width(rems(11.25))
        .group(columns)
        .group(directions)
}

const fn direction_words(column: HistorySortColumn, direction: SortDirection) -> &'static str {
    use HistorySortColumn::{CreatedAt, ExpiresAt, Filename, Size};
    use SortDirection::{Ascending, Descending};

    match (column, direction) {
        (CreatedAt | Size | ExpiresAt, _) => order_words(HistorySort { column, direction }),
        (Filename, Ascending) => "A to Z",
        (Filename, Descending) => "Z to A",
    }
}
