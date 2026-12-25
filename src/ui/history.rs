//! The History page: everything that was captured or uploaded, newest first.
//!
//! The controller loads one page after the other and forgets its rows with every request.
//! This view keeps the last ones on screen until the next ones have arrived.
//! It also owns what only the eye needs: the selection, the scroll position, and typed text.

mod card;
mod drag;
mod flight;
mod footer;
mod lines;
mod list;
mod readout;
mod record;
mod row;
mod search;
mod states;
mod toolbar;

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window,
    component::{
        h_flex,
        input::{InputEvent, InputState},
        v_flex,
    },
    div, px,
};
use sharer::{
    config::HistoryView,
    history::{HistoryCounts, HistoryFilter},
    storage::capture_directory_or_default,
};

use self::{
    flight::Flights,
    list::{Leaving, Past, Viewport},
    readout::Exchange,
    record::{Record, Records},
};
use super::{
    messages,
    motion::{self, Beat, Pulse},
    places::{PublicFocus, button_of, confirm},
    theme::{Palette as _, layout},
    widgets::{
        answers::Answers, bench::Arrival, commands::Command, menu::CaptureMenu, verbs::Subject,
    },
};
use crate::app::{
    desktop::Desktop,
    shell,
    state::{HistoryLoad, HistoryState, UploadWork, Work},
    told::Told,
};

#[rustfmt::skip]
pub(super) use footer::spoken;

/// Most pages arrive sooner. Until then nothing says that anything is going on.
const PATIENCE: Duration = Duration::from_millis(300);
/// Midnight turns "Today" into "Yesterday" while the page is open.
const MINUTE: Duration = Duration::from_mins(1);

/// Lists the records and shows the selected one beside them.
#[derive(Debug)]
pub(super) struct HistoryPage {
    desktop: Entity<Desktop>,
    /// Belongs to the selected record, so that keys and menus start there.
    focus: FocusHandle,
    /// The buttons that upload the selected record, cancel, and open its link.
    public_focus: PublicFocus,
    search: Entity<InputState>,
    /// Applies the typed text after a pause.
    pending: Option<Task<()>>,
    view: HistoryView,
    body: Body,
    records: Records,
    selected: Option<i64>,
    /// Whether somebody chose the record. Otherwise the first one is selected.
    is_chosen: bool,
    successor: Successor,
    wanted: Option<Wanted>,
    waiting: Option<Waiting>,
    /// The largest number that every filter has shown. It keeps their width.
    widest: HistoryCounts,
    /// How many records were found, in the words that belong to the rows on screen.
    found: SharedString,
    /// The search that found them.
    asked: (String, HistoryFilter),
    leaving: Vec<Leaving>,
    viewport: Viewport,
    readout: ScrollHandle,
    /// Counts the orders in which the records were laid out: view, sorting, and page.
    arrangement: u64,
    flights: Flights,
    /// The view that was left a moment ago.
    past: Option<Past>,
    /// The record below the pointer, as the last movement has told.
    hovered: Option<i64>,
    /// The color of the buttons in every visible row.
    inks: BTreeMap<i64, Hsla>,
    exchange: Exchange,
    news: Option<News>,
    /// Lets the button that copied something say so.
    answers: Entity<Answers>,
    /// Number of the last copy that was confirmed, see [`Self::confirm_copy`].
    copied: Option<u64>,
    clock: Pulse,
    _subscriptions: [Subscription; 3],
}

/// What stands in the place of the list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Body {
    /// The first page is on its way.
    Blank,
    Checking,
    Records,
    Empty,
    NoMatch,
    Cancelled,
    Failed,
}

/// Which record is selected when the old one is not on the next page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Successor {
    /// The page was only loaded again. The neighbor takes the place.
    #[default]
    Beside,
    First,
    Last,
}

/// A record that another page asked to see.
#[derive(Clone, Copy, Debug)]
struct Wanted {
    entry_id: i64,
    /// The page with this record was already asked for.
    is_requested: bool,
}

/// A record that got its link while the page was open.
#[derive(Clone, Copy, Debug)]
struct News {
    entry_id: i64,
    /// How strongly its place is marked, from one to zero.
    share: f32,
}

impl News {
    const fn about(entry_id: i64) -> Self {
        Self {
            entry_id,
            share: 1.,
        }
    }
}

/// The controller is loading.
#[derive(Debug)]
struct Waiting {
    /// It takes so long that the page has to say so.
    is_long: bool,
    _task: Task<()>,
}

impl HistoryPage {
    /// Created when the page is shown for the first time in a window.
    pub(super) fn new(
        desktop: Entity<Desktop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = desktop.read(cx).state.history.query.clone();
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search history")
                .default_value(query)
                .clean_on_escape()
        });
        let answers = Answers::new(cx);
        let copied = desktop.read(cx).state.latest.copied.as_ref();
        let copied = copied.map(Told::serial);
        let subscriptions = [
            cx.observe_in(&desktop, window, |page, _, window, cx| {
                page.follow(window, cx);
            }),
            cx.observe(&answers, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |page, _, event: &InputEvent, cx| {
                page.typed(event, cx);
            }),
        ];
        let mut page = Self {
            focus: cx.focus_handle().tab_stop(true),
            public_focus: PublicFocus::new(cx),
            search,
            pending: None,
            view: desktop.read(cx).config().history_view,
            body: Body::Blank,
            records: Records::default(),
            selected: None,
            is_chosen: false,
            successor: Successor::First,
            wanted: None,
            waiting: None,
            widest: HistoryCounts::default(),
            found: SharedString::default(),
            asked: (String::new(), HistoryFilter::default()),
            leaving: Vec::new(),
            viewport: Viewport::default(),
            readout: ScrollHandle::new(),
            arrangement: 0,
            flights: Flights::default(),
            past: None,
            hovered: None,
            inks: BTreeMap::new(),
            exchange: Exchange::default(),
            news: None,
            answers,
            copied,
            clock: Pulse::default(),
            desktop,
            _subscriptions: subscriptions,
        };

        page.follow(window, cx);

        page
    }

    /// Where the focus goes when the element that held it is gone.
    pub(super) fn resting_focus(&self, window: &Window) -> &FocusHandle {
        self.public_focus.after(window).unwrap_or(&self.focus)
    }

    /// Put the cursor into the search field. The page is already shown.
    pub(super) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.body == Body::Empty {
            self.focus.focus(window, cx);
        } else {
            self.search
                .update(cx, |search, cx| search.focus(window, cx));
        }
    }

    /// Select one record and scroll to it, also if a filter hides it now.
    pub(super) fn reveal(&mut self, entry_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.wanted = Some(Wanted {
            entry_id,
            is_requested: false,
        });
        self.focus.focus(window, cx);

        if matches!(
            self.history(cx).load,
            HistoryLoad::Cancelled | HistoryLoad::Failed
        ) {
            self.request_wanted(window, cx);
        }

        self.follow(window, cx);
    }

    /// Do with the selected record what a key asks for. Its button answers as if it was pressed.
    pub(super) fn perform(&mut self, command: Command, window: &mut Window, cx: &mut App) {
        let Some(subject) = self.selected_record().map(Record::subject) else {
            return;
        };

        if let Some(verb) = command.verb(subject) {
            self.menu(button_of(verb).unwrap_or(readout::MENU), subject)
                .run(verb, window, cx);
        }
    }

    /// The picture of this record and its place, for a page that shows it next.
    pub(super) fn departure(&self, entry_id: i64) -> Option<Arrival> {
        let record = self.records.items.get(self.records.position(entry_id)?)?;

        let picture = record.picture.clone()?;
        let from = self.flights.largest(entry_id, &picture)?;

        Some(Arrival { picture, from })
    }

    /// The page before showed this record. Its picture travels to where it is here.
    pub(super) fn expect(&mut self, entry_id: i64, arrival: Arrival, cx: &App) {
        self.flights.receive(entry_id, arrival, cx);
    }

    /// Everything that can be done with a record. The button `id` answers for it.
    fn menu(&self, id: impl Into<ElementId>, subject: Subject) -> CaptureMenu {
        CaptureMenu {
            id: id.into(),
            subject,
            desktop: self.desktop.clone(),
            answers: self.answers.clone(),
        }
    }

    fn history<'a>(&self, cx: &'a App) -> &'a HistoryState {
        &self.desktop.read(cx).state.history
    }

    /// Position of the selected record on this page.
    fn position(&self) -> Option<usize> {
        self.selected.and_then(|id| self.records.position(id))
    }

    fn selected_record(&self) -> Option<&Record> {
        self.records.items.get(self.position()?)
    }

    /// Whether the rows on screen are those of an earlier request.
    fn is_overdue(&self) -> bool {
        self.waiting.as_ref().is_some_and(|waiting| waiting.is_long)
    }

    /// Whether another search is running, so that its pages are not known yet.
    fn is_searching(&self, cx: &App) -> bool {
        let history = self.history(cx);

        self.is_overdue() && (&self.asked.0, self.asked.1) != (&history.query, history.filter)
    }

    /// The controller has changed. Take what is new.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desktop = self.desktop.clone();
        let history = &desktop.read(cx).state.history;

        match history.load {
            HistoryLoad::Checking => {
                let published = self.records.follow_rows(history);

                self.news = published.map(News::about).or(self.news);
                self.wait(cx);
            }

            HistoryLoad::Loaded => {
                self.waiting = None;
                self.arrive(window, cx);
            }

            HistoryLoad::Idle => self.give_up(Body::Blank),

            HistoryLoad::Cancelled => self.give_up(Body::Cancelled),

            HistoryLoad::Failed => self.give_up(Body::Failed),
        }

        cx.notify();
    }

    /// Let a button confirm what a job has copied, if its record is selected.
    fn confirm_copy(&mut self, cx: &mut App) {
        let latest = &self.desktop.read(cx).state.latest;
        let Some(copied) = latest.copied.clone() else {
            return;
        };
        let is_selected = self.selected == Some(latest.receipt.entry_id);

        if self.copied.replace(copied.serial()) != Some(copied.serial()) && is_selected {
            confirm(*copied, &self.answers, cx);
        }
    }

    fn give_up(&mut self, body: Body) {
        self.waiting = None;
        self.wanted = None;
        self.body = body;
        self.records.clear();
        self.leaving.clear();
    }

    /// Keep what is on screen for a moment before anything says that it is old.
    fn wait(&mut self, cx: &Context<Self>) {
        if self.waiting.is_some() {
            return;
        }

        let task = cx.spawn(async move |page, cx| {
            cx.background_executor().timer(PATIENCE).await;

            // The window may be closed by now.
            let _ = page.update(cx, |page, cx| {
                if let Some(waiting) = &mut page.waiting {
                    waiting.is_long = true;
                }

                if page.records.items.is_empty() {
                    page.body = Body::Checking;
                }

                cx.notify();
            });
        });

        self.waiting = Some(Waiting {
            is_long: false,
            _task: task,
        });
    }

    /// Show the page that the controller has loaded, and find the selection on it.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desktop = self.desktop.clone();
        let wanted = self.wanted.map(|wanted| wanted.entry_id);
        let selected = self.selected_record().map(Record::capture);

        if let Some(wanted) = self.wanted {
            let rows = &self.history(cx).rows;
            let is_listed = rows.iter().any(|row| row.token.entry_id == wanted.entry_id);

            if !is_listed && !wanted.is_requested {
                self.request_wanted(window, cx);

                return;
            }

            self.wanted = None;

            if is_listed {
                self.selected = Some(wanted.entry_id);
                self.is_chosen = true;
            }
        }

        let position = self.position();
        let place = position.and_then(|position| self.viewport.place_of(position));
        let history = &desktop.read(cx).state.history;

        self.body = match (history.rows.is_empty(), history.is_unfiltered()) {
            (false, _) => Body::Records,
            (true, true) => Body::Empty,
            (true, false) => Body::NoMatch,
        };
        self.found = footer::count_words(history);
        self.asked = (history.query.clone(), history.filter);
        self.remember_counts(history.counts);

        let before = self.records.follow(history, &captures(&desktop, cx));

        self.records.follow_pictures(history);

        if let Some(before) = before {
            self.news = self
                .records
                .published_since(&before)
                .map(News::about)
                .or(self.news);

            // More may be known about the same records now, and nothing has moved.
            if !self.records.are_those(&before) {
                self.replaced(&before, position, place, cx);
            }
        }

        // Whoever was about to upload the record before did not mean this one.
        if self.selected_record().map(Record::capture) != selected
            && self.public_focus.upload.is_focused(window)
        {
            self.focus.focus(window, cx);
        }

        self.successor = Successor::default();
        self.confirm_copy(cx);

        if wanted.is_some() {
            self.viewport.must_reveal = true;
        }
    }

    /// Other records are listed now. `position` and `place` are those of the selected one before.
    fn replaced(
        &mut self,
        before: &[Record],
        position: Option<usize>,
        place: Option<Pixels>,
        cx: &App,
    ) {
        self.past = None;

        let last = self.records.items.len().saturating_sub(1);
        let is_kept = self.is_chosen && self.position().is_some();

        if !is_kept {
            let index = match self.successor {
                Successor::Beside if self.is_chosen => position.unwrap_or_default().min(last),
                Successor::Beside | Successor::First => 0,
                Successor::Last => last,
            };

            self.selected = self.records.items.get(index).map(|record| record.id);
            self.is_chosen &= self.successor != Successor::First;
            self.readout.set_offset(gpui_kit::Point::default());
        }

        if self.successor == Successor::Beside {
            // The eye stays where it is, whatever was added or removed above.
            self.viewport.anchor = place.filter(|_| is_kept);
            self.leaving = list::leaving(before, &self.records, cx);
        } else {
            self.viewport.scroll_to_top();
            self.viewport.must_reveal = true;
            self.leaving.clear();
            self.arrange_anew();
        }
    }

    /// Nothing has kept its place, so the index of the ruler does not glide there.
    fn arrange_anew(&mut self) {
        self.arrangement = self.arrangement.wrapping_add(1);
    }

    /// Load the page with the record that another page asked for.
    fn request_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wanted) = &mut self.wanted else {
            return;
        };
        let entry_id = wanted.entry_id;

        wanted.is_requested = true;
        self.successor = Successor::First;
        self.empty_search(window, cx);
        shell::act(cx, |desktop| desktop.show_history_entry(entry_id));
    }

    fn remember_counts(&mut self, counts: HistoryCounts) {
        self.widest.local_only = self.widest.local_only.max(counts.local_only);
        self.widest.uploaded = self.widest.uploaded.max(counts.uploaded);
    }

    /// Make this record the one that the readout and the keys are about.
    ///
    /// While somebody holds an arrow key, every picture is seen at once.
    fn choose(&mut self, entry_id: i64, is_held: bool, cx: &mut Context<Self>) {
        self.is_chosen = true;

        if self.selected == Some(entry_id) {
            return;
        }

        let before = self.selected_record().filter(|_| !is_held).cloned();

        self.exchange.begin(before.as_ref(), cx);
        self.selected = Some(entry_id);
        self.readout.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    fn update_clock(&mut self, cx: &mut Context<Self>) {
        let mut links = self.records.items.iter().map(Record::link);
        let beat = match self.desktop.read(cx).state.work {
            Work::Uploading(UploadWork {
                transferred: Some(since),
                ..
            }) => Beat::SecondsSince(since),
            _ if links.any(|link| link.runs_out()) => Beat::Every(motion::EXPIRY),
            _ => Beat::Every(MINUTE),
        };

        self.clock.set(Some(beat), cx);

        if self.records.is_outdated() && self.history(cx).is_loaded() {
            let desktop = self.desktop.clone();
            let history = &desktop.read(cx).state.history;

            self.records.follow(history, &captures(&desktop, cx));
            self.records.follow_pictures(history);
        }
    }

    /// Let everything that moves go on for one frame.
    fn animate(&mut self, window: &mut Window, cx: &mut App) {
        let is_beside = self.view == HistoryView::List && !layout::is_compact(window);

        match self.body {
            Body::Records => {
                let large = self.selected.filter(|_| is_beside);

                self.flights.advance(large, true, window, cx);
            }

            Body::Blank | Body::Checking => self.flights.advance(None, false, window, cx),

            Body::Empty | Body::NoMatch | Body::Cancelled | Body::Failed => self.flights.land(),
        }

        self.flights.forget_places();
        self.exchange.advance(window, cx);

        if let Some(news) = &mut self.news {
            let id = ElementId::from(("history-news", news.entry_id.unsigned_abs()));

            news.share = 1. - motion::pass(id, motion::CONFIRM, window, cx);
        }

        self.news = self.news.filter(|news| news.share > 0.);
    }

    /// How strongly the place of a record is marked, because it is public now.
    fn glow(&self, entry_id: i64) -> f32 {
        self.news
            .filter(|news| news.entry_id == entry_id)
            .map_or(0., |news| news.share)
    }

    /// Keep messages away from the bar at the lower edge.
    fn lower_edge(&self, window: &Window, cx: &App) -> Pixels {
        let bar = if layout::is_compact(window) && self.selected_record().is_some() {
            cx.grown(readout::BAR)
        } else if self.has_footer(window, cx) {
            cx.grown(footer::HEIGHT)
        } else {
            px(0.)
        };

        if self.has_progress() {
            bar + states::PROGRESS
        } else {
            bar
        }
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        match self.body {
            Body::Records => self.list(window, cx),
            Body::Blank
            | Body::Checking
            | Body::Empty
            | Body::NoMatch
            | Body::Cancelled
            | Body::Failed => self.message(window, cx),
        }
    }
}

/// The folder where new captures go. Nothing if nobody knows it.
fn captures(desktop: &Entity<Desktop>, cx: &App) -> PathBuf {
    capture_directory_or_default(&desktop.read(cx).config().capture_directory).unwrap_or_default()
}

impl Focusable for HistoryPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for HistoryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_clock(cx);
        self.animate(window, cx);

        let is_compact = layout::is_compact(window);
        let bar = self.lower_edge(window, cx);

        messages::stay_above(bar, cx);

        let body = self.body(window, cx);
        // The navigation names the page already, so this is only for screen readers.
        let title = div()
            .id("history-title")
            .test_support()
            .role(Role::Heading)
            .aria_label("History")
            .absolute()
            .size(px(1.));
        let has_toolbar = self.body != Body::Empty;
        let main = v_flex()
            .flex_1()
            .min_w_0()
            .items_stretch()
            .child(title)
            .children(has_toolbar.then(|| self.toolbar(window, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .children(self.progress(window, cx)),
            )
            .children(self.has_footer(window, cx).then(|| self.footer(cx)))
            .child(self.count());

        // A press beside all controls leaves the keys where they are useful.
        let page = div().relative().size_full().on_mouse_down(
            MouseButton::Left,
            cx.listener(|page, _, window, cx| {
                if !window.default_prevented() {
                    page.take_focus(window, cx);
                }
            }),
        );
        let page = if is_compact {
            page.child(main.size_full().children(self.bar(cx)))
        } else {
            page.child(
                h_flex()
                    .size_full()
                    .items_stretch()
                    .child(main)
                    .child(self.readout(window, cx)),
            )
        };

        page.children(self.flights.layer(self.viewport.bounds()))
    }
}
