//! The selected record: its picture, its facts, and what can be done with it.
//!
//! The places and their actions are the same as on the Capture page.
//! In a small window all of it becomes one bar below the list.

use std::sync::Arc;

use gpui_kit::{
    App, Context, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Role, SharedString, Size, StatefulInteractiveElement, Styled, TestSupportExt as _, Window,
    canvas,
    component::{button::Button, h_flex, tooltip::Tooltip, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, size,
};
use sharer::config::HistoryView;

use super::{
    Body, HistoryPage,
    drag::draggable,
    flight::Spot,
    record::Record,
    row::{GLYPH, name_line},
};
use crate::{
    app::{
        picture_file::{Picture, recognizable},
        state::{UploadWork, Work},
    },
    ui::{
        lifetime::Promise,
        motion,
        number::float,
        places::{self, Places, PublicPart, Route, UPLOAD_FAILED},
        theme::{self, Palette as _, TypeRoles as _, layout, radius, sheet_shadow, tabular},
        widgets::{
            actions::{icon, quiet_line, refuse},
            commands::{RECORDS, ShowLarge},
            place::{Place, glyph, place_line},
            pose::Pose,
            scroll::scrolling_column,
            spoken::Spoken as _,
            thumbnail::play_mark,
            tile::file_icon,
            verbs::{self, Verb},
        },
        words::{self, COMPUTER},
    },
};

/// Its button answers for everything that has no button of its own.
pub(super) const MENU: &str = "record-menu";
/// Height of the line with everything below the list of a small window.
pub(super) const BAR: Pixels = px(48.);
/// Height of the bench in a window of the default size. All actions fit below it.
const PICTURE: Pixels = px(132.);
/// Names with more letters may be shortened, so the tooltip has them.
const LONG_NAME: usize = 20;
/// Space between the picture and the edge of its bench.
const MARGIN: Pixels = px(8.);
/// Width of each of the two buttons in the bar. They never move.
const BUTTON: Pixels = px(116.);

/// What lies on the bench of the readout.
#[derive(Clone, Debug)]
struct Lying {
    entry_id: i64,
    name: SharedString,
    extent: Option<(u32, u32)>,
    picture: Option<Picture>,
}

impl Lying {
    fn new(record: &Record) -> Self {
        // A file that nobody can decode has dimensions in its header, but no picture.
        let known = record.picture.as_ref().map(|picture| picture.natural);
        let extent = record.extent().filter(|_| record.is_awaited).or(known);

        Self {
            entry_id: record.id,
            name: record.name.clone(),
            extent,
            picture: record.picture.clone(),
        }
    }

    /// The size of the picture on a bench with this much room.
    fn extent(&self, room: Size<Pixels>) -> Option<Size<Pixels>> {
        Some(contain(recognizable(self.extent?), room))
    }
}

/// Lets the picture of one record turn into that of the next.
#[derive(Debug, Default)]
pub(super) struct Exchange {
    before: Option<Lying>,
    /// Counts the exchanges, so that each has its own animation.
    serial: u64,
    share: f32,
}

impl Exchange {
    /// Another record is selected. Without the one `before` it is shown at once.
    pub(super) fn begin(&mut self, before: Option<&Record>, cx: &App) {
        self.before = before.filter(|_| !cx.reduce_motion()).map(Lying::new);
        self.serial = self.serial.wrapping_add(1);
        self.share = 0.;
    }

    /// Go on for one frame.
    pub(super) fn advance(&mut self, window: &mut Window, cx: &mut App) {
        if self.before.is_none() {
            return;
        }

        let id = ElementId::NamedInteger("history-exchange".into(), self.serial);

        self.share = motion::pass(id, motion::QUICK, window, cx);

        if self.share >= 1. {
            self.before = None;
        }
    }

    /// How much of the new one can be seen.
    const fn shown(&self) -> f32 {
        if self.before.is_some() {
            self.share
        } else {
            1.
        }
    }
}

impl HistoryPage {
    /// The column beside the list. It keeps its place when nothing is selected.
    pub(super) fn readout(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = column_width(window);
        let content = match self.selected_record() {
            Some(record) => self.selected(record, width, window, cx),
            None if self.body == Body::Empty => div().child(self.destinations(cx)),
            // The page says what is the case, and there is nothing to add.
            None => div(),
        };

        div()
            .flex_none()
            .w(width)
            .h_full()
            .border_l_1()
            .border_color(cx.tk().hairline)
            .child(scrolling_column(
                "record-readout",
                &self.readout,
                content.w_full().p(layout::EDGE),
                cx,
            ))
    }

    /// The upload of this record, while it runs.
    pub(super) fn upload_of(&self, entry_id: i64, cx: &App) -> Option<UploadWork> {
        let state = &self.desktop.read(cx).state;

        match state.work {
            Work::Uploading(upload) if state.uploading_entry() == Some(entry_id) => Some(upload),
            _ => None,
        }
    }

    /// The readout of a small window: page, name, and main actions on one line.
    ///
    /// Nothing in it moves while another record is selected.
    pub(super) fn bar(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let record = self.selected_record()?;
        let t = cx.tk();
        let places = self.places(record, cx);
        let has_both = places.subject.has_file() && record.link().works();
        let copy = places.main_actions(false, cx).map(|actions| {
            let width = if has_both {
                cx.grown(BUTTON) * 2. + px(8.)
            } else {
                cx.grown(BUTTON)
            };

            actions.mt_0().flex_none().w(width)
        });
        // With two things to copy the bar is full. The menu has the rest.
        let other = (!has_both)
            .then(|| self.public_part(&places, cx).into_action())
            .flatten()
            .map(|action| {
                self.short(action, record, cx)
                    .flex_none()
                    .w(cx.grown(BUTTON))
            });
        let has_pages = self.history(cx).page_count() > 1;
        let spoken = self
            .status_words(record, cx)
            .unwrap_or_else(words::on_this_computer);
        let status = self.status(record, cx).unwrap_or_else(|| {
            place_line(Place::Here, words::on_this_computer(), cx).into_any_element()
        });
        let failure = self
            .failure_of(record, cx)
            .map(|failure| words::reason(&failure.reason));
        // There is no room for the reason of a failed upload, but it must not be lost.
        let status = div()
            .id("record-status")
            .test_support()
            .spoken(spoken)
            .child(self.marked(record.id, status, cx))
            .when_some(failure, |status, reason| {
                status
                    .aria_description(reason.clone())
                    .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
            });
        let bar = h_flex()
            .id("record-bar")
            .test_support()
            .flex_none()
            .h(cx.grown(BAR))
            .px(layout::EDGE)
            .gap(px(8.))
            .border_t_1()
            .border_color(t.hairline);

        Some(
            bar.children(has_pages.then(|| self.pager(true, cx).ml(-layout::OUTSET)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_stretch()
                        .child(name_line(record).t_row())
                        .child(status),
                )
                .children(copy)
                .children(other)
                .child(self.more_of_the_record(record, cx)),
        )
    }

    /// The menu names the host, and here is only room for the verb.
    fn short(&self, action: Button, record: &Record, cx: &App) -> Button {
        let subject = record.subject();
        let has_host = self.desktop.read(cx).state.settings.uploader_ready;
        let is_offer = self.upload_of(record.id, cx).is_none() && subject.offers(Verb::Upload);

        if is_offer && has_host {
            action.label(Verb::Upload.label())
        } else {
            action
        }
    }

    fn places<'a>(&'a self, record: &'a Record, cx: &'a App) -> Places<'a> {
        Places {
            subject: record.subject(),
            link: &record.row.link,
            state: record.link(),
            path: &record.row.local_path,
            is_out_of_reach: record.row.is_out_of_reach(),
            is_rescued: false,
            is_recorded: true,
            answers: &self.answers,
            focus: &self.public_focus,
            desktop: self.desktop.read(cx),
        }
    }

    /// The place behind the link: on the way, failed, or as it is now.
    fn public_part(&self, places: &Places<'_>, cx: &App) -> PublicPart {
        if let Some(part) = places.under_way(cx) {
            return part;
        }

        let record = self.selected_record();

        match record.and_then(|record| self.failure_of(record, cx)) {
            Some(failure) => places.failed(UPLOAD_FAILED.into(), failure, cx),
            None => places.settled(cx),
        }
    }

    fn selected(
        &self,
        record: &Record,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let picture = self.bench(record, width - px(1.) - layout::EDGE * 2., window, cx);
        let t = cx.tk();
        let places = self.places(record, cx);
        let upload = places.upload();
        let share = upload.map_or_else(
            || if record.link().works() { 1. } else { 0. },
            |upload| upload.progress,
        );
        let light = upload.and_then(|_| places::light(&places.desktop.state, window, cx));
        let route = Route {
            share,
            color: t.public_fill,
            light,
        };
        let public = places.public(self.public_part(&places, cx), cx);
        let glow = self.glow(record.id);

        v_flex()
            .items_stretch()
            .child(picture)
            .child(self.title(record, cx))
            .child(facts(record, cx))
            .children(places.main_actions(false, cx))
            .children(
                record
                    .row
                    .has_local_file()
                    .then(|| places.here(route, false, cx)),
            )
            .child(
                div()
                    .mx(-layout::OUTSET)
                    .px(layout::OUTSET)
                    .rounded(radius::CONTROL)
                    .when(glow > 0., |place| {
                        place.bg(t.public_fill.opacity(0.14 * glow))
                    })
                    .child(public),
            )
            .child(self.record_actions(record, cx))
    }

    fn title(&self, record: &Record, cx: &App) -> Div {
        let name = record.name.clone();
        let is_long = name.chars().count() > LONG_NAME;
        let whole = name.clone();
        let heading = name_line(record)
            .id("record-name")
            .test_support()
            .role(Role::Heading)
            .aria_label(name)
            .flex_1()
            .min_w_0()
            .t_title()
            .when(is_long, |heading| {
                heading.tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
            });

        h_flex()
            .mt(px(12.))
            .gap(px(8.))
            .child(heading)
            .child(self.more_of_the_record(record, cx))
    }

    /// The button with the menu, on the outer edge of the column.
    fn more_of_the_record(&self, record: &Record, cx: &App) -> Div {
        let menu = self.menu(MENU, record.subject());
        let button = menu.button(cx);

        div()
            .flex_none()
            .mr(-layout::OUTSET)
            .child(menu.below(button, record.name.clone()))
    }

    /// The picture on a bench of its own. A click shows it large, if that is possible now.
    fn bench(
        &self,
        record: &Record,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.tk();
        let height = picture_height(width, window.viewport_size().height);
        let room = size(width - MARGIN * 2., height - MARGIN * 2.);
        let before = self.exchange.before.as_ref().map(|before| {
            layer(1. - self.exchange.shown()).child(sheet(before, room, false, window, cx))
        });
        let lying = Lying::new(record);
        let is_away = self.flights.is_away(record.id, Spot::Readout);
        // In the picture view the eye is on the shelf, not here.
        let has_place = self.view == HistoryView::List && lying.extent.is_some();
        let place = has_place.then(|| self.flights.place(record.id, Spot::Readout));
        let sheet = sheet(&lying, room, is_away, window, cx).children(place);
        let sheet = layer(self.exchange.shown()).child(sheet);

        let state = &self.desktop.read(cx).state;
        let refusal = verbs::refusal(Verb::ShowLarge, record.subject(), state);
        let is_offered = refusal.is_none();
        let label = Verb::ShowLarge.label();
        let bench = div()
            .id("record-bench")
            .test_support()
            .relative()
            .flex_none()
            .w(width)
            .h(height)
            .overflow_hidden()
            .bg(t.bench);
        let ring = theme::focus_outside(&t);
        let bench = bench
            .role(Role::Button)
            .aria_label(label)
            .when_some(
                refusal.clone(),
                StatefulInteractiveElement::aria_description,
            )
            .tooltip(move |window, cx| {
                let tooltip = match &refusal {
                    Some(reason) => Tooltip::new(reason.clone()),
                    None => Tooltip::new(label).action(&ShowLarge, Some(RECORDS)),
                };

                tooltip.build(window, cx)
            });

        let bench = bench.when(is_offered, |bench| {
            bench
                .tab_index(0)
                .cursor_pointer()
                .on_click(cx.listener(|page, _, window, cx| page.open(window, cx)))
                .focus_visible(move |bench| bench.shadow(ring))
        });

        draggable(bench, record, cx).children(before).child(sheet)
    }

    /// Before the first capture: the two places where one can be.
    fn destinations(&self, cx: &App) -> impl IntoElement + use<> {
        let t = cx.tk();
        let desktop = self.desktop.read(cx);
        let config = desktop.config();
        let host = words::host(config);
        let place = words::together(&Promise::of(config).host_and_time(&host));
        let public = if !desktop.state.settings.uploader_ready {
            "Nothing is uploaded until you choose a host.".to_owned()
        } else if config.behavior.auto_upload_captures {
            format!("Every new capture is uploaded to {place}.")
        } else {
            format!("Only what you choose to upload to {place}.")
        };
        let kept = if config.behavior.save_captures {
            "Every capture is saved here first."
        } else {
            "New captures are saved here only if an upload fails. You can change that in \
             Settings."
        };
        let block = |place: Place, name: String, detail: String| {
            h_flex()
                .items_stretch()
                .gap(px(8.))
                .child(
                    v_flex()
                        .flex_none()
                        .w(px(10.))
                        .items_center()
                        .pt(px(5.))
                        .child(glyph(place, cx))
                        .when(place == Place::Here, |rail| {
                            rail.child(div().flex_1().w(px(2.)).mt(px(5.)).bg(t.hairline))
                        }),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_stretch()
                        .child(div().t_row().child(name))
                        .child(div().t_small().text_color(t.ink_2).child(detail))
                        .when(place == Place::Here, |words| words.pb(px(18.))),
                )
        };

        let here = format!("On this {COMPUTER}");
        let spoken = format!("Where captures go. {here}: {kept} Public link: {public}");

        v_flex()
            .id("where-captures-go")
            .test_support()
            .role(Role::Group)
            .aria_label(spoken)
            .items_stretch()
            .child(div().t_section().mb(px(10.)).child("Where captures go"))
            .child(block(Place::Here, here, kept.to_owned()))
            .child(block(Place::Public, "Public link".to_owned(), public))
    }

    /// What concerns the record itself and the file for good.
    ///
    /// The words begin where those of the places above do.
    fn record_actions(&self, record: &Record, cx: &App) -> Div {
        let state = &self.desktop.read(cx).state;
        let subject = record.subject();
        let line = |id: &'static str, verb: Verb| {
            let button = quiet_line(id, verb.icon(), verb.label())
                .on_click(move |_, window, cx| verb.run(subject, window, cx));

            refuse(button, verbs::refusal(verb, subject, state))
        };

        let lines = v_flex()
            .pl(GLYPH - layout::OUTSET)
            .mr(-layout::OUTSET)
            .items_stretch()
            .child(line("remove-record", Verb::RemoveFromHistory))
            .when(record.row.has_local_file(), |actions| {
                actions.child(line("delete-file", Verb::DeleteLocalFile))
            });

        v_flex()
            .mt(px(16.))
            .pt(px(10.))
            .items_stretch()
            .border_t_1()
            .border_color(cx.tk().hairline)
            .child(lines)
    }
}

/// Width of the column beside the list, or nothing in a small window.
pub(super) fn column_width(window: &Window) -> Pixels {
    if layout::is_compact(window) {
        px(0.)
    } else {
        layout::readout_width(window)
    }
}

/// Height of the bench. It never leaves less room for the actions than in a usual window.
fn picture_height(width: Pixels, window: Pixels) -> Pixels {
    /// Of every pixel that the window is higher than usual, the bench gets this share.
    const SHARE: f32 = 0.4;
    /// Height of a new window.
    const USUAL: Pixels = px(680.);
    /// Width to height of most screens.
    const RATIO: f32 = 1.6;

    let spare = window - USUAL;

    (PICTURE + spare * SHARE)
        .min(width / RATIO)
        .max(PICTURE)
        .floor()
}

/// What it is, and when it was made.
fn facts(record: &Record, cx: &App) -> impl IntoElement + use<> {
    let created = format!("Created: {}", record.created);
    let in_full = record.created_in_full.clone();
    let moment = div()
        .id("record-created")
        .truncate()
        .child(created.clone())
        .when(record.created != in_full, |moment| {
            moment.tooltip(move |window, cx| Tooltip::new(in_full.clone()).build(window, cx))
        });

    v_flex()
        .id("record-facts")
        .test_support()
        .role(Role::Group)
        .aria_label(format!("{}. {created}", record.facts))
        .items_stretch()
        .t_small()
        .text_color(cx.tk().ink_2)
        .font_features(tabular())
        .child(div().truncate().child(record.facts.clone()))
        .child(moment)
}

/// The largest extent with these proportions that fits. Nothing is drawn larger than it is.
pub(super) fn contain((width, height): (u32, u32), room: Size<Pixels>) -> Size<Pixels> {
    let natural = size(px(float(width.max(1))), px(float(height.max(1))));
    let share = (room.width / natural.width)
        .min(room.height / natural.height)
        .min(1.);

    size(
        (natural.width * share).max(px(1.)),
        (natural.height * share).max(px(1.)),
    )
}

/// One of two pictures that trade places on the bench.
fn layer(opacity: f32) -> Div {
    h_flex()
        .absolute()
        .inset_0()
        .justify_center()
        .opacity(opacity)
}

/// A picture that lies on the bench, or the icon of a file without one.
///
/// It fades in once, when it is decoded.
fn sheet(
    lying: &Lying,
    room: Size<Pixels>,
    is_away: bool,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let Some(extent) = lying.extent(room) else {
        let color = cx.tk().bench_ink_2;

        return div().child(icon(file_icon(&lying.name)).size(px(36.)).text_color(color));
    };
    let id = ElementId::from(("record-picture", lying.entry_id.unsigned_abs()));
    let has_picture = lying.picture.is_some();
    let was_there = *window
        .use_keyed_state(id.clone(), cx, |_, _| has_picture)
        .read(cx);
    // The file can be deleted while its picture is shown.
    let shown = if was_there && has_picture {
        1.
    } else {
        let id = ElementId::NamedChild(Arc::new(id), "fade".into());

        motion::presence(id, has_picture, motion::REVEAL, window, cx).progress
    };
    let t = cx.tk();
    let picture = lying.picture.clone().filter(|_| !is_away).map(|picture| {
        let mark = picture
            .playtime
            .map(|playtime| play_mark(playtime, true, cx));
        let paint = move |bounds, (), window: &mut Window, _: &mut App| {
            let bounds = window.pixel_snap_bounds(bounds);

            Pose::bench(&picture, bounds).paint(&picture, window);
        };

        div()
            .absolute()
            .inset_0()
            .opacity(shown)
            .child(canvas(|_, _, _| (), paint).size_full())
            .children(mark)
    });

    div()
        .relative()
        .flex_none()
        .w(extent.width)
        .h(extent.height)
        .when(!is_away, |sheet| {
            sheet.bg(t.bench_raised).shadow(sheet_shadow())
        })
        .children(picture)
}
