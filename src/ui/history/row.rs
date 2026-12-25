//! One row of the list, and what a row and a picture have in common.

use gpui_kit::{
    AccessibleAction, AnyElement, App, ClickEvent, Context, Div, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Rems, Role, SharedString,
    Stateful, StatefulInteractiveElement, Styled, TestSupportExt as _,
    component::{h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, relative, rems,
};
use sharer::history::HistorySortColumn;

use super::{HistoryPage, drag::draggable, flight::Spot, lines, record::Record};
use crate::{
    app::{history::PAGE_SIZE, state::Failure},
    ui::{
        lifetime::LinkState,
        places::UPLOAD_FAILED,
        theme::{Palette as _, TypeRoles as _, layout, radius, tabular},
        widgets::{
            Named,
            answers::{CopyButton, CopyLook},
            commands::{WINDOW, key_of},
            focus::ring_inside,
            place::{Place, place_line},
            row::INSET,
            spoken::Spoken as _,
            thumbnail::{ROW, Thumbnail},
        },
        words,
    },
};

/// Length of the tick beside a row.
pub(super) const TICK: Pixels = px(8.);
/// Space between the ruler and the surface of a row. The index of the ruler lies in it.
pub(super) const INDENT: Pixels = px(6.);
/// Space between a time and its tick.
const CLEAR: Pixels = px(6.);
/// Name of a line: its row shows that the pointer is on it.
const LINE: &str = "history-line";
/// Space beside the rows for the scroll bar, which would hide the ring otherwise.
const GUTTER: Pixels = px(14.);
/// Space between the parts of a row.
const BETWEEN: Pixels = px(12.);
/// Room for "Public until tomorrow", so that all states begin at the same place.
const STATUS: Rems = rems(9.75);
/// The same with the folder or the address below.
const WHEREABOUTS: Rems = rems(18.75);
/// Longer lines are hard to follow from the name to the state.
const NAME: Rems = rems(27.5);
/// Room for the two buttons of a row.
const ACTIONS: Pixels = px(54.);
/// The surface of the last button reaches this far beyond its column.
const OUTSET: Pixels = px(4.);
/// Glyph of a place and the space after it.
pub(super) const GLYPH: Pixels = px(18.);

impl HistoryPage {
    /// A line of the list: its time on the ruler, and the row.
    ///
    /// All of the line can be pressed, also where nothing is drawn.
    pub(super) fn row(&self, index: usize, record: &Record, cx: &Context<Self>) -> AnyElement {
        let id = record.id;
        let is_selected = self.selected == Some(id);
        let hovered = surface_colors(is_selected, cx)[1];
        let surface = self.option(
            div().id(("history-row", record.key())),
            index,
            record,
            is_selected,
            cx,
        );
        let surface = lie(surface, cx)
            .rounded(radius::CONTROL)
            .px(INSET)
            .group_hover(LINE, move |row| row.bg(hovered))
            .children(self.face(self.small_picture(record), record, cx))
            .child(self.quick_actions(record, is_selected, cx));
        let line = self
            .ruled(record, cx)
            .id(("history-line", record.key()))
            .test_support()
            .group(LINE)
            .on_hover(cx.listener(move |page, is_over: &bool, _, cx| {
                if *is_over {
                    page.hovered = Some(id);
                } else if page.hovered == Some(id) {
                    page.hovered = None;
                }

                cx.notify();
            }))
            // The menu key opens the menu of the focus, so it belongs to the surface as well.
            .child(self.with_menu(surface, record));

        self.with_menu(pressable(line, record, cx), record)
            .into_any_element()
    }

    /// A row on its way out. It can no longer be used.
    pub(super) fn ghost(&self, record: &Record, cx: &App) -> Div {
        self.inert(self.small_picture(record), record, cx)
    }

    /// The words of a row in the view that was left. The picture itself travels.
    pub(super) fn past_row(&self, record: &Record, cx: &App) -> Div {
        let room = div().flex_none().w(ROW.width).h(ROW.height);

        self.inert(room, record, cx)
    }

    /// Where the capture is, if that is not only this computer.
    pub(super) fn status(&self, record: &Record, cx: &App) -> Option<AnyElement> {
        let words = self.status_words(record, cx)?;

        if self.upload_of(record.id, cx).is_some() {
            return Some(place_line(Place::NotPublic, words, cx).into_any_element());
        }

        if self.has_failed(record, cx) {
            return Some(failed_line(words, cx).into_any_element());
        }

        let link = record.link();
        let place = if link.works() {
            Place::Public
        } else {
            Place::NotPublic
        };

        if link == LinkState::Private {
            // Nothing is left that could have a place.
            return Some(
                div()
                    .t_small()
                    .text_color(cx.tk().ink_2)
                    .child(words)
                    .into_any_element(),
            );
        }

        Some(place_line(place, words, cx).into_any_element())
    }

    /// The words of [`Self::status`].
    pub(super) fn status_words(&self, record: &Record, cx: &App) -> Option<SharedString> {
        if let Some(upload) = self.upload_of(record.id, cx) {
            return Some(words::uploading(upload).into());
        }

        if self.has_failed(record, cx) {
            return Some(UPLOAD_FAILED.into());
        }

        record.status()
    }

    /// Why the last upload of a record did not arrive, while that still matters.
    pub(super) fn failure_of<'a>(&self, record: &Record, cx: &'a App) -> Option<&'a Failure> {
        let failures = &self.desktop.read(cx).state.failed_uploads;
        let is_open = record.row.has_local_file() && !record.link().works();

        failures.get(&record.id).filter(|_| is_open)
    }

    /// The button with the menu of one record. It says "Copied" for the whole menu.
    pub(super) fn more(
        &self,
        record: &Record,
        ink: Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let menu = self.menu(("history-more", record.key()), record.subject());
        let button = menu.button(cx).tab_stop(false).text_color(ink);

        menu.below(button, record.name.clone())
    }

    /// The surface of a record, as the list and screen readers know it.
    ///
    /// The selected one holds the focus.
    pub(super) fn option(
        &self,
        element: Stateful<Div>,
        index: usize,
        record: &Record,
        is_selected: bool,
        cx: &Context<Self>,
    ) -> Named {
        let history = self.history(cx);
        let (page, id) = (cx.weak_entity(), record.id);
        let position = history.page * PAGE_SIZE + index;
        let spoken = record.spoken();
        let spoken = if self.has_failed(record, cx) {
            format!("{spoken}, {UPLOAD_FAILED}").into()
        } else {
            spoken
        };
        let option = element
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(spoken)
            .aria_selected(is_selected)
            .aria_position_in_set(position)
            // A row is pressed on its whole line, and that has no name.
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                if let Some(page) = page.upgrade() {
                    page.update(cx, |page, cx| page.reveal(id, window, cx));
                }
            });

        ring_inside(option, cx)
            .bg(surface_colors(is_selected, cx)[0])
            .when(is_selected, |row| row.track_focus(&self.focus))
    }

    /// Everything that can be done, on a right click or with the menu key.
    pub(super) fn with_menu<E>(&self, element: E, record: &Record) -> impl IntoElement + use<E>
    where
        E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
    {
        self.menu(("history-more", record.key()), record.subject())
            .on_right_click(element, record.name.clone())
    }

    /// Time of the day, or the day where the date does not order the records.
    pub(super) fn time(&self, record: &Record, cx: &App) -> SharedString {
        if self.history(cx).sort.column == HistorySortColumn::CreatedAt {
            record.time.clone()
        } else {
            record.date.clone()
        }
    }

    /// The state of a record that has just changed stands out for a moment.
    pub(super) fn marked(&self, entry_id: i64, status: AnyElement, cx: &App) -> Div {
        const REACH: Pixels = px(6.);

        let glow = self.glow(entry_id);

        h_flex().child(
            div()
                .min_w_0()
                .mx(-REACH)
                .px(REACH)
                .rounded(radius::CONTROL)
                .when(glow > 0., |status| {
                    status.bg(cx.tk().public_fill.opacity(0.24 * glow))
                })
                .child(status),
        )
    }

    /// Whether the row says that. An earlier upload that may be public matters more.
    fn has_failed(&self, record: &Record, cx: &App) -> bool {
        record.link() != LinkState::Unanswered && self.failure_of(record, cx).is_some()
    }

    /// A row that is only looked at.
    fn inert(&self, picture: Div, record: &Record, cx: &App) -> Div {
        self.ruled(record, cx).child(
            lie(div(), cx)
                .px(INSET)
                .children(self.face(picture, record, cx))
                .child(div().flex_none().w(cx.grown(ACTIONS))),
        )
    }

    fn ruled(&self, record: &Record, cx: &App) -> Div {
        let t = cx.tk();
        let tick = if record.link().works() {
            t.public_fill
        } else {
            t.tick
        };
        let time = div()
            .id(("history-time", record.key()))
            .test_support()
            .flex_none()
            .child(self.time(record, cx));

        h_flex().w_full().h(cx.grown(lines::ROW)).child(rail(
            Some(time.into_any_element()),
            tick,
            TICK,
            cx,
        ))
    }

    /// Picture, name, facts, and where the file is if any row says that.
    ///
    /// In a narrow list a file without a link needs that room for its name.
    fn face(&self, picture: Div, record: &Record, cx: &App) -> Vec<Div> {
        let is_empty = !self.viewport.is_wide && self.status_words(record, cx).is_none();
        let has_places = self.viewport.has_places && !is_empty;
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .when(has_places, |words| words.max_w(NAME))
            .items_stretch()
            .child(name_line(record).t_row())
            .child(
                div()
                    .t_small()
                    .font_features(tabular())
                    .text_color(cx.tk().ink_2)
                    .truncate()
                    .child(record.facts.clone()),
            );

        [picture, words]
            .into_iter()
            .chain(has_places.then(|| self.whereabouts(record, cx)))
            .collect()
    }

    fn small_picture(&self, record: &Record) -> Div {
        div()
            .relative()
            .flex_none()
            .child(
                Thumbnail::new(
                    ("history-thumbnail", record.key()),
                    record.name.clone(),
                    record.picture.as_ref(),
                )
                .awaited(record.is_awaited)
                .away(self.flights.is_away(record.id, Spot::Small)),
            )
            .child(self.flights.place(record.id, Spot::Small))
    }

    /// The state of the link, in a wide list also with its address.
    ///
    /// A file without a link has its folder there, but only an unusual one.
    ///
    /// The normal case stays empty: a file on this computer, where all the others are.
    fn whereabouts(&self, record: &Record, cx: &App) -> Div {
        // Words without a glyph begin where all the others do.
        let has_glyph = record.link() != LinkState::Private
            || self.upload_of(record.id, cx).is_some()
            || self.has_failed(record, cx);
        let status = self.status(record, cx).map(|status| {
            if has_glyph {
                status
            } else {
                div().pl(GLYPH).child(status).into_any_element()
            }
        });

        if !self.viewport.is_wide {
            let status = status.map(|status| self.marked(record.id, status, cx));

            return div().flex_none().w(STATUS).children(status);
        }

        let place = (!record.place.is_empty()).then(|| {
            div()
                .id(("history-place", record.key()))
                .test_support()
                .pl(GLYPH)
                .t_small()
                .text_color(cx.tk().ink_2)
                .text_ellipsis_middle()
                .child(record.place.clone())
        });

        v_flex()
            .flex_none()
            .w(WHEREABOUTS)
            .ml(px(12.))
            .items_stretch()
            .children(status.map(|status| self.marked(record.id, status, cx)))
            .children(place)
    }

    /// Copy what the capture is good for, and everything else in a menu.
    ///
    /// They are for the pointer only, because a screen reader would read them after every row.
    /// The menu key, the shortcuts, and the details beside the list offer the same.
    fn quick_actions(&self, record: &Record, is_selected: bool, cx: &Context<Self>) -> Named {
        let subject = record.subject();
        let ink = self.inks.get(&record.id).copied().unwrap_or(cx.tk().ink);
        let copy = subject.primary_copy().map(|verb| {
            let id = ("history-copy", record.key());
            let is_answered = self.answers.read(cx).is_answered(&id.into());
            let button = CopyButton {
                label: verb.label(),
                icon: verb.icon(),
                look: CopyLook::Icon,
                answers: &self.answers,
            }
            .build(id, cx, move |desktop| {
                verb.act(subject.target, desktop);
            })
            .tab_stop(false)
            .when(!is_answered, |button| button.text_color(ink));

            // The key is about the selected record, so only its button can show it.
            match key_of(verb, subject) {
                Some(key) if is_selected && !is_answered => {
                    button.tooltip_with_action(verb.label(), key.as_ref(), Some(WINDOW))
                }

                _ => button,
            }
        });

        for_the_pointer(h_flex(), record)
            .flex_none()
            .w(cx.grown(ACTIONS) + OUTSET)
            .ml_auto()
            .mr(-OUTSET)
            .justify_end()
            .gap(px(2.))
            .children(copy)
            .child(self.more(record, ink, cx))
    }
}

/// Buttons on a record that the pointer finds and nobody hears.
pub(super) fn for_the_pointer(buttons: Div, record: &Record) -> Named {
    buttons
        .id(("history-quick-actions", record.key()))
        .test_support()
        .role(Role::Group)
        .aria_label("Actions")
        // Two presses on a button do not open the record around it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .unheard()
}

/// Whatever stands for a record: a press selects it, and two open it.
///
/// It can also be dragged out of the window as a file.
pub(super) fn pressable<E>(element: E, record: &Record, cx: &Context<HistoryPage>) -> E
where
    E: StatefulInteractiveElement,
{
    let id = record.id;
    let element = element
        // The menu of a right click and the button of a row are about this row as well.
        .capture_any_mouse_down(cx.listener(move |page, _: &MouseDownEvent, window, cx| {
            page.choose(id, false, cx);
            page.take_focus(window, cx);
        }))
        .on_click(cx.listener(|page, event: &ClickEvent, window, cx| {
            if event.click_count() == 2 {
                page.open(window, cx);
            }
        }));

    draggable(element, record, cx)
}

/// The name of a record on one line.
///
/// Some scripts are higher than the line. They are cut, so that they never reach the next one.
pub(super) fn name_line(record: &Record) -> Div {
    div()
        .overflow_hidden()
        .text_ellipsis_middle()
        .child(record.name.clone())
}

/// The ruler beside a line: a time or nothing, and the tick at its middle.
///
/// Times end at the same distance from their ticks, however long they are.
pub(super) fn rail(time: Option<AnyElement>, tick: Hsla, length: Pixels, cx: &App) -> Div {
    let thickness = if length > TICK { px(1.) } else { px(2.) };

    h_flex()
        .flex_none()
        .relative()
        .w(cx.grown(layout::RAIL))
        .h_full()
        .justify_end()
        .pr(TICK + CLEAR)
        .t_small()
        .font_features(tabular())
        .text_color(cx.tk().ink_2)
        .children(time)
        .child(
            div()
                .absolute()
                .right_0()
                .top(relative(0.5))
                .mt(-thickness / 2.)
                .w(length)
                .h(thickness)
                .bg(tick),
        )
}

/// Surface of a record at rest, and below the pointer. The selected one is never weaker.
pub(super) fn surface_colors(is_selected: bool, cx: &App) -> [Hsla; 2] {
    let t = cx.tk();

    if is_selected {
        [t.wash_strong, t.wash_strong]
    } else {
        [t.wash.opacity(0.), t.wash]
    }
}

/// The place of a row on its line.
fn lie<E>(element: E, cx: &App) -> E
where
    E: Styled,
{
    element
        .flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .h(cx.grown(lines::ROW) - px(4.))
        .ml(INDENT)
        .mr(GUTTER)
        .gap(BETWEEN)
}

/// The upload did not arrive. The readout has the reason and the next step.
fn failed_line(words: SharedString, cx: &App) -> Div {
    let t = cx.tk();

    h_flex()
        .gap(px(8.))
        .min_w_0()
        .child(
            div()
                .flex_none()
                .size(px(10.))
                .rounded_full()
                .border(px(1.5))
                .border_color(t.danger_fill),
        )
        .child(div().t_small().text_color(t.danger).truncate().child(words))
}
