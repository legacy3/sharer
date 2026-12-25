//! The scrolled area: a ruler of time with rows, or shelves of pictures.
//!
//! Only visible lines are built, so a long page costs no more than a short one.

use std::ops::Range;

use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, ElementId, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement as _, Pixels, Role, ScrollHandle,
    StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window,
    component::{h_flex, scroll::ScrollableElement as _},
    div, point,
    prelude::FluentBuilder as _,
    px, relative,
};
use sharer::config::HistoryView;

use super::{
    HistoryPage, Successor,
    card::shelf,
    lines::{Card, Closing, DAY, FRAME, Heading, Kind, Layout, Line, ROW, Sizes, Step},
    readout::column_width,
    record::{Record, Records},
    row::{INDENT, rail},
};
use crate::ui::{
    motion,
    theme::{Palette as _, TypeRoles as _, layout},
    widgets::{
        commands::{RECORDS, ShowLarge, are_arrows_taken},
        verbs::Verb,
        wheel,
    },
};

/// Lines are built this far beyond the edges, so that fast scrolling shows no holes.
const BEYOND: Pixels = px(120.);
/// Length of the tick beside a heading, and of the last one.
const LONG_TICK: Pixels = px(14.);
/// More than this many removed records are not worth an animation.
const FEW: usize = 3;
/// A list that is wider than this names the place of every file.
const WIDE: Pixels = px(900.);
/// How much of the rows is seen while they are those of an earlier request.
const OVERDUE: f32 = 0.5;

/// Where the list is scrolled to, and what must be seen next.
#[derive(Debug, Default)]
pub(super) struct Viewport {
    scroll: ScrollHandle,
    layout: Layout,
    /// Keep the selected record at this distance from the top.
    pub anchor: Option<Pixels>,
    /// Scroll until the selected record can be seen.
    pub must_reveal: bool,
    /// Whether a row has room for the place of its file.
    pub is_wide: bool,
    /// Whether any row of the page has something to say about its place.
    pub has_places: bool,
}

/// How a view looked when it was left for the other one.
///
/// Its words fade away below the pictures that travel, so the page never blinks.
#[derive(Debug)]
pub(super) struct Past {
    view: HistoryView,
    layout: Layout,
    offset: Pixels,
}

impl Viewport {
    pub(super) fn scroll_to_top(&mut self) {
        self.anchor = None;
        self.scroll_to(px(0.));
    }

    /// Distance of a record from the top of the view. Nothing while the list is at its top.
    pub(super) fn place_of(&self, record: usize) -> Option<Pixels> {
        let line = self.layout.line_of(record)?;

        (self.offset() > px(0.)).then(|| line.top - self.offset())
    }

    /// The visible part of the list in the window, as it was painted last.
    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        self.scroll.bounds()
    }

    /// Remember this view, which another one takes the place of.
    pub(super) fn past(&self, view: HistoryView) -> Past {
        Past {
            view,
            layout: self.layout.clone(),
            offset: self.offset(),
        }
    }

    /// The record below the pointer, if the pointer is over the list.
    fn record_below(&self, window: &Window) -> Option<usize> {
        let bounds = self.scroll.bounds();
        let pointer = window.mouse_position();

        bounds
            .contains(&pointer)
            .then(|| pointer.y - bounds.top() + self.offset())
            .and_then(|height| self.layout.record_at(height))
    }

    fn offset(&self) -> Pixels {
        -self.scroll.offset().y
    }

    fn scroll_to(&self, offset: Pixels) {
        self.scroll.set_offset(point(px(0.), -offset.max(px(0.))));
    }

    /// Height of the view. Before the first frame the window has to do.
    fn height(&self, window: &Window) -> Pixels {
        let height = self.scroll.bounds().size.height;

        if height > px(0.) {
            height
        } else {
            window.viewport_size().height - px(160.)
        }
    }

    /// Take the lines of this frame and scroll to where the selected record belongs.
    fn settle(&mut self, layout: Layout, selected: Option<usize>, view: Pixels) {
        self.layout = layout;

        let line = selected.and_then(|record| self.layout.line_of(record));

        if let Some((line, place)) = line.zip(self.anchor.take()) {
            self.scroll_to(line.top - place);
        }

        if self.must_reveal
            && let Some(record) = selected
        {
            self.scroll_to(self.layout.reveal(record, self.offset(), view));
        }

        self.must_reveal = false;
        // Rows can have gone since the last frame.
        self.scroll_to(self.offset().min(self.layout.height - view));
    }

    fn seen(&self, view: Pixels) -> Range<Pixels> {
        let offset = self.offset();

        offset - BEYOND..offset + view + BEYOND
    }
}

/// A removed record whose place is still closing.
#[derive(Debug)]
pub(super) struct Leaving {
    record: Record,
    before: usize,
    is_above_heading: bool,
    /// The place it had, with the heading of its day if that has gone too.
    height: Pixels,
}

/// The records that are gone from the middle of a page that was loaded again.
pub(super) fn leaving(before: &[Record], records: &Records, cx: &App) -> Vec<Leaving> {
    if cx.reduce_motion() {
        return Vec::new();
    }

    let gone = before
        .iter()
        .enumerate()
        .filter(|(_, record)| records.position(record.id).is_none());
    let leaving = gone
        .filter_map(|(index, record)| {
            // Something that falls off the end of the page is not removed.
            let next = before
                .get(index + 1..)?
                .iter()
                .find_map(|record| records.position(record.id))?;
            let group = records
                .groups
                .iter()
                .find(|group| group.records.contains(&next))?;
            let is_first = group.records.start == next;
            let had_own_day = !records.items.iter().any(|other| other.is_same_day(record));

            Some(Leaving {
                record: record.clone(),
                before: next,
                is_above_heading: is_first
                    && !records
                        .items
                        .get(next)
                        .is_some_and(|other| other.is_same_day(record)),
                height: cx.grown(if had_own_day { ROW + DAY } else { ROW }),
            })
        })
        .collect::<Vec<_>>();

    if leaving.len() > FEW {
        return Vec::new();
    }

    leaving
}

impl HistoryPage {
    pub(super) fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let wheel = wheel::advance("history-wheel", &self.viewport.scroll, window, cx);
        let selected = self.position();
        let view = self.viewport.height(window);
        let layout = self.lay_out(window, cx);

        self.viewport.is_wide = list_width(window) > cx.grown(WIDE);
        self.viewport.has_places = self.has_places(cx);
        self.viewport.settle(layout, selected, view);
        self.shade(selected, view, window, cx);

        if self.flights.arranged() >= 1. {
            self.past = None;
        }

        let offset = self.viewport.offset();
        let mark = self.mark(selected, window, cx);
        let presence = if self.is_overdue() { OVERDUE } else { 1. };
        let presence = motion::ease("history-overdue", presence, motion::QUICK, window, cx);
        let t = cx.tk();
        let is_list = self.view == HistoryView::List;
        let lines = self
            .viewport
            .layout
            .drawn(self.viewport.seen(view), selected)
            .map(|line| {
                div()
                    .absolute()
                    .top(line.top)
                    .left_0()
                    .w_full()
                    .h(line.height)
                    .child(self.line(line, cx))
            })
            .collect::<Vec<_>>();
        let end = self.viewport.layout.lines.last();
        let ruler = end
            .filter(|_| is_list)
            .map(|end| ruler(end.top + end.height / 2., cx));
        let content = div()
            .relative()
            .w_full()
            .h(self.viewport.layout.height)
            // The words of a new arrangement appear while the pictures travel to it.
            .opacity(presence * self.flights.arranged())
            .children(ruler)
            .children(lines)
            .children(mark);
        let heading = self
            .viewport
            .layout
            .heading_at(offset)
            .filter(|_| offset > px(0.5))
            .map(|(headings, push)| {
                div()
                    .absolute()
                    .top(push)
                    .left_0()
                    .w_full()
                    .bg(t.chassis)
                    // While the next heading pushes, the two belong together.
                    .when(push >= px(0.), |heading| {
                        heading.border_b_1().border_color(t.hairline)
                    })
                    .child(heading(self.view, headings, cx))
                    .children(is_list.then(|| self::ruler(cx.grown(DAY), cx)))
            });
        let open = cx.listener(|page, _: &ShowLarge, window, cx| page.open(window, cx));

        let records = div()
            .id("history-list")
            .test_support()
            .role(Role::ListBox)
            .aria_label("Captures")
            // Of all pages. An option alone does not know how many there are.
            .aria_size_of_set(usize::try_from(self.history(cx).total).unwrap_or(usize::MAX))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.viewport.scroll);
        let records = records
            .key_context(RECORDS)
            .on_action(open)
            .on_key_down(cx.listener(Self::press))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|page, _, window, cx| page.take_focus(window, cx)),
            );

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(records.child(content))
            .children(self.past_words(view, cx))
            .children(heading)
            .child(wheel::watch(wheel, self.viewport.scroll.clone()))
            .vertical_scrollbar(&self.viewport.scroll)
            .into_any_element()
    }

    /// Let the keys act on the list. Nothing behind it takes the focus for the same press.
    pub(super) fn take_focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
        window.prevent_default();
    }

    /// Show the selected record on the Capture page.
    pub(super) fn open(&self, window: &mut Window, cx: &mut App) {
        if let Some(record) = self.selected_record() {
            Verb::ShowLarge.run(record.subject(), window, cx);
        }
    }

    /// Whether a row says more than its name.
    ///
    /// Otherwise the names get the room for that.
    fn has_places(&self, cx: &App) -> bool {
        let is_wide = self.viewport.is_wide;

        self.records.items.iter().any(|record| {
            record.has_status()
                || self.upload_of(record.id, cx).is_some()
                || self.failure_of(record, cx).is_some()
                || (is_wide && !record.place.is_empty())
        })
    }

    /// Quiet the buttons of a row until the pointer or the selection comes.
    fn shade(&mut self, selected: Option<usize>, view: Pixels, window: &mut Window, cx: &mut App) {
        self.inks.clear();

        if self.view != HistoryView::List {
            return;
        }

        // The rows move below a pointer that rests, and it learns nothing of that.
        let hovered = self
            .hovered
            .and_then(|_| self.viewport.record_below(window));
        let (quiet, ink) = (cx.tk().ink_2, cx.tk().ink);

        for index in self
            .viewport
            .layout
            .drawn(self.viewport.seen(view), selected)
            .filter_map(Line::record)
        {
            if let Some(record) = self.records.items.get(index) {
                let is_near = Some(index) == selected || Some(index) == hovered;
                let id = ("history-ink", record.key());
                let share = f32::from(u8::from(is_near));
                let share = motion::ease(ElementId::from(id), share, motion::FAST, window, cx);

                self.inks.insert(record.id, motion::mix(quiet, ink, share));
            }
        }
    }

    /// The words of the view before, while they can still be seen.
    fn past_words(&self, height: Pixels, cx: &App) -> Option<Div> {
        /// They are gone after this share of the way.
        const LEAVING: f32 = 0.4;

        let past = self.past.as_ref()?;
        let share = 1. - self.flights.arranged() / LEAVING;

        if share <= 0. {
            return None;
        }

        let seen = past.offset..past.offset + height;
        let lines = past.layout.drawn(seen, None).map(|line| {
            div()
                .absolute()
                .top(line.top - past.offset)
                .left_0()
                .w_full()
                .h(line.height)
                .children(self.past_line(past.view, line, cx))
        });

        Some(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .opacity(share)
                .children(lines.collect::<Vec<_>>()),
        )
    }

    /// One line of the view before, without its pictures and buttons.
    fn past_line(&self, view: HistoryView, line: &Line, cx: &App) -> Option<Div> {
        let records = |cards: &[Card]| {
            cards
                .iter()
                .filter_map(|card| Some((*card, self.records.items.get(card.index)?)))
                .collect::<Vec<_>>()
        };

        match (&line.kind, view) {
            (Kind::Days(headings), _) => Some(heading(view, headings, cx)),

            (Kind::Records(cards), HistoryView::List) => Some(
                div().children(
                    records(cards)
                        .into_iter()
                        .map(|(_, record)| self.past_row(record, cx)),
                ),
            ),

            (Kind::Records(cards), HistoryView::Pictures) => Some(
                shelf().children(
                    records(cards)
                        .into_iter()
                        .map(|(card, record)| self.past_caption(card, record, cx)),
                ),
            ),

            (Kind::Gap(_) | Kind::End, _) => None,
        }
    }

    fn lay_out(&mut self, window: &mut Window, cx: &mut App) -> Layout {
        let groups = &self.records.groups;
        let sizes = Sizes::now(cx);

        match self.view {
            HistoryView::List => {
                let closing = closing(&mut self.leaving, window, cx);

                Layout::list(groups, &closing, sizes)
            }

            HistoryView::Pictures => {
                let extents = self
                    .records
                    .items
                    .iter()
                    .map(Record::extent)
                    .collect::<Vec<_>>();
                let width = list_width(window) - (layout::EDGE - FRAME) * 2.;

                Layout::pictures(groups, &extents, width, sizes)
            }
        }
    }

    /// The index of the ruler. It glides to the selected row while the others keep their places.
    fn mark(&self, selected: Option<usize>, window: &mut Window, cx: &mut App) -> Option<Div> {
        let line = self.viewport.layout.line_of(selected?)?;
        let id = ElementId::from(("history-mark", self.arrangement));
        let top = motion::glide(id, line.top, window, cx);

        (self.view == HistoryView::List).then(|| {
            // Laid out like the tick that it extends, so both round to the same pixels.
            div()
                .absolute()
                .top(top)
                .left(cx.grown(layout::RAIL))
                .w(INDENT)
                .h(line.height)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(relative(0.5))
                        .mt(px(-1.))
                        .w_full()
                        .h(px(2.))
                        .bg(cx.tk().ink),
                )
        })
    }

    fn line(&self, line: &Line, cx: &Context<Self>) -> AnyElement {
        match &line.kind {
            Kind::Days(headings) => heading(self.view, headings, cx).into_any_element(),

            Kind::Records(cards) if self.view == HistoryView::Pictures => {
                self.shelf(cards, cx).into_any_element()
            }

            Kind::Records(cards) => div()
                .children(
                    cards
                        .iter()
                        .filter_map(|card| Some((card.index, self.records.items.get(card.index)?)))
                        .map(|(index, record)| self.row(index, record, cx)),
                )
                .into_any_element(),

            Kind::Gap(position) => {
                let record = self.leaving.get(*position).map(|leaving| &leaving.record);
                // It is hardly there any more when its neighbor arrives.
                let open: f32 = line.height / cx.grown(ROW);
                let share = open.mul_add(1.6, -0.6).clamp(0., 1.);

                div()
                    .size_full()
                    .overflow_hidden()
                    .opacity(share)
                    .children(record.map(|record| self.ghost(record, cx)))
                    .into_any_element()
            }

            Kind::End if self.view == HistoryView::List => {
                rail(None, cx.tk().tick, LONG_TICK, cx).into_any_element()
            }

            Kind::End => div().into_any_element(),
        }
    }

    /// Everything the keyboard does while a record has the focus.
    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() || are_arrows_taken(window) {
            return;
        }

        let is_picture = self.view == HistoryView::Pictures;
        let step = match event.keystroke.key.as_str() {
            "up" => Step::Up,
            "down" => Step::Down,
            "left" if is_picture => Step::Previous,
            "right" if is_picture => Step::Next,
            "home" => Step::First,
            "end" => Step::Last,
            "pageup" => Step::PageUp,
            "pagedown" => Step::PageDown,
            _ => return,
        };

        cx.stop_propagation();
        self.step(step, event.is_held, window, cx);
    }

    fn step(&mut self, step: Step, is_held: bool, window: &Window, cx: &mut Context<Self>) {
        let view = self.viewport.height(window);
        let next = self
            .position()
            .and_then(|position| self.viewport.layout.step(position, step, view));

        match (next.and_then(|index| self.records.items.get(index)), step) {
            (Some(record), _) => {
                let id = record.id;

                self.viewport.must_reveal = true;
                self.choose(id, is_held, cx);
                cx.notify();
            }

            // Beyond the edge of the page the next one begins.
            (None, Step::PageDown) => self.next_page(cx),

            (None, Step::PageUp) => self.previous_page(Successor::Last, cx),

            (None, _) => {}
        }
    }
}

/// How far the places of removed records are still open.
fn closing(leaving: &mut Vec<Leaving>, window: &mut Window, cx: &mut App) -> Vec<Closing> {
    let mut places = Vec::new();

    leaving.retain(|gap| {
        let id = ElementId::from(("history-leaving", gap.record.key()));
        let share = 1. - motion::pass(id, motion::REVEAL, window, cx);
        let is_open = share > 0.;

        if is_open {
            places.push(Closing {
                before: gap.before,
                is_above_heading: gap.is_above_heading,
                height: gap.height * share,
            });
        }

        is_open
    });

    places
}

/// Width of the list in this window, with its margins.
fn list_width(window: &Window) -> Pixels {
    let paddings = gpui_kit::component::window_paddings(window);

    window.viewport_size().width - paddings.left - paddings.right - column_width(window)
}

/// The name of a day at its long tick, or the days above a shelf.
fn heading(view: HistoryView, headings: &[Heading], cx: &App) -> Div {
    let is_list = view == HistoryView::List;
    let start = if is_list {
        cx.grown(layout::RAIL) + px(14.)
    } else {
        layout::EDGE
    };
    let names = headings.iter().map(|heading| {
        h_flex()
            .absolute()
            .top_0()
            .h_full()
            .left(start + heading.left)
            .when_some(heading.width, Styled::w)
            .child(
                div()
                    .min_w_0()
                    .t_section()
                    .truncate()
                    .child(heading.label.clone()),
            )
    });
    let names = names.collect::<Vec<_>>();
    let tick = is_list.then(|| rail(None, cx.tk().tick, LONG_TICK, cx));

    h_flex()
        .relative()
        .h(cx.grown(DAY))
        .children(tick)
        .children(names)
}

/// The line of the ruler from the top down to this height.
fn ruler(height: Pixels, cx: &App) -> Div {
    div()
        .absolute()
        .top_0()
        .left(cx.grown(layout::RAIL) - px(1.))
        .w(px(1.))
        .h(height)
        .bg(cx.tk().hairline)
}
