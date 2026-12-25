//! The bench: rulers, the capture in its true proportions, and its measures.
//!
//! The Capture page shows the latest result on it, and the setup shows a sample.
//! One canvas paints rulers and picture together, so that every edge is shared.
//!
//! What lies on the bench is a [`Scene`], and the view around it passes one on every render.
//! The animation follows from the difference between two scenes, so no view has to start it.

mod displays;
mod flight;
mod inspection;
mod play;
mod stage;

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, Context, CursorStyle, Div, ElementId,
    EventEmitter, InteractiveElement as _, IntoElement, MouseMoveEvent, ParentElement as _, Pixels,
    Point, Render, Role, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, Window, canvas, component::v_flex, deferred, div,
    prelude::FluentBuilder as _, px, size,
};
use sharer::capture::DesktopLayout;

use super::{
    drag_out,
    keycaps::{CapSize, KeyCaps},
    place::Place,
    pose::{Course, Pose},
    spoken::text,
    tile::FileTile,
};
use crate::{
    app::picture_file::Picture,
    ui::{
        motion,
        theme::{Palette as _, TypeRoles as _},
    },
};
use displays::{Arrangement, Displays, Sketch};
use flight::Flight;
use inspection::Inspection;
use stage::{Content, Frame, Rulers, Stage};

pub(crate) use {displays::Aim, flight::Arrival};

/// Room around words that stand inside a drawn display.
const AIR: Pixels = px(20.);
/// The longest line of the words on an empty bench. The host in them can have any name.
const LINE: Pixels = px(320.);
/// Below this height a drawn display is only a stripe.
const LEAST_DISPLAY: Pixels = px(72.);

/// The share of the way after which a capture counts as public.
///
/// The spring that follows an upload takes long for the rest, which is hardly to be seen.
const ARRIVAL: f32 = 0.92;

/// How a capture is started, shown while there is none.
#[derive(Clone, Debug)]
pub(crate) struct Invitation {
    pub title: SharedString,
    pub shortcut: Option<SharedString>,
    pub detail: SharedString,
}

/// What lies on the bench.
#[derive(Clone, Debug)]
pub(crate) enum Exhibit {
    /// Nothing yet. The displays of this computer show what could be captured.
    Idle {
        invitation: Invitation,
        /// What the key under the pointer would take.
        aim: Option<Aim>,
        /// Where it would go. The frame has the color of that place.
        goes_to: Place,
        /// The displays and windows to draw.
        layout: Arc<DesktopLayout>,
    },
    /// Something is under way, and there is nothing to see of it.
    Live {
        title: SharedString,
        detail: SharedString,
    },
    /// A region of the screen is being recorded.
    Recording {
        /// The region as it was chosen.
        still: Option<Picture>,
        /// Width and height of a frame in pixels, where they are known in advance.
        extent: Option<(u32, u32)>,
    },
    Picture(Picture),
    /// A file without a picture.
    File {
        name: SharedString,
        detail: SharedString,
        /// How it begins, if it is a text.
        excerpt: Option<SharedString>,
    },
    /// The picture is still being decoded.
    Awaited,
}

/// Where the exhibit is, or how far it has traveled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Travel {
    Here,
    /// The share that has reached the host.
    Sending(f32),
    /// The upload stopped where it was.
    Failed,
    Public,
}

/// Everything the bench needs to know for one frame.
#[derive(Clone, Debug)]
pub(crate) struct Scene {
    /// Stands for the exhibit. Another one is measured anew, the same one only changes.
    pub identity: SharedString,
    pub exhibit: Exhibit,
    pub travel: Travel,
    /// The file on the bench. It can be dragged into other programs.
    pub file: Option<PathBuf>,
    /// How long the file plays, if it does. A button on the picture opens it.
    pub playtime: Option<Duration>,
    /// Whether a click on the bench does something.
    pub is_pressable: bool,
    /// What a screen reader says about the bench.
    pub label: SharedString,
}

/// What the bench asks of the page around it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pressed {
    /// The empty bench was clicked.
    Capture,
    /// The file wants to be seen in motion.
    Play,
}

/// Shows a [`Scene`] and lets changes play out.
#[derive(Debug)]
pub(crate) struct Bench {
    scene: Scene,
    /// Counts the subjects, so that each gets its own animations.
    arrivals: u64,
    /// The arrival that was shown to its end. Coming back to the page does not repeat it.
    settled: Option<u64>,
    /// What was drawn last.
    #[cfg(test)]
    drawn: Option<Frame>,
    /// The picture of the next scene, if another page shows it now.
    expected: Option<Arrival>,
    /// The way of the current exhibit to the bench, if it came from somewhere.
    flight: Option<Flight>,
    /// Counts the flights, so that each has its own animation.
    flights: u64,
    /// Bridges the moment in which the same picture is decoded again.
    last_picture: Option<Picture>,
    /// How far the last upload came. It stays on the ruler when the upload fails.
    last_share: f32,
    /// Which rulers have something to state: the one above, and the one beside.
    rulers: (bool, bool),
    is_hovered: bool,
    /// The loupe, while it is open.
    inspection: Option<Inspection>,
    pointer: Option<Point<Pixels>>,
    /// The color that was copied a moment ago.
    copied: Option<(SharedString, Task<()>)>,
    /// Written while painting, read by the pointer handler.
    picture_area: Rc<Cell<Bounds<Pixels>>>,
    is_sample: bool,
    /// The line below an invitation and how visible it is. It fades when it changes.
    detail: (SharedString, f32),
}

impl Bench {
    /// A bench on which `scene` already lies. It is not measured again.
    pub(crate) fn new(scene: Scene) -> Self {
        let last_picture = match &scene.exhibit {
            Exhibit::Picture(picture) => Some(picture.clone()),
            _ => None,
        };

        Self {
            scene,
            arrivals: 0,
            settled: Some(0),
            #[cfg(test)]
            drawn: None,
            expected: None,
            flight: None,
            flights: 0,
            last_picture,
            last_share: 0.,
            rulers: (true, true),
            is_hovered: false,
            inspection: None,
            pointer: None,
            copied: None,
            picture_area: Rc::new(Cell::new(Bounds::default())),
            is_sample: false,
            detail: (SharedString::default(), 0.),
        }
    }

    /// For places that only explain something: nothing to inspect or to drag.
    pub(crate) const fn into_sample(mut self) -> Self {
        self.is_sample = true;
        self
    }

    /// Set what lies on the bench now. Call it while rendering the view around it.
    pub(crate) fn show(&mut self, scene: Scene) {
        if scene.identity != self.scene.identity {
            self.arrivals = self.arrivals.wrapping_add(1);
            self.flight = None;
            self.last_picture = None;
            self.last_share = 0.;

            if let Some(inspection) = &mut self.inspection {
                inspection.forget();
            }
        }

        // Also the exhibit that lies here already comes back from the page that showed it.
        if let Some(Arrival { picture, from }) = self.expected.take() {
            self.take_off(Flight::from_page(from));
            self.last_picture.get_or_insert(picture);
        }

        match &scene.exhibit {
            Exhibit::Picture(picture)
            | Exhibit::Recording {
                still: Some(picture),
                ..
            } => self.last_picture = Some(picture.clone()),

            Exhibit::Awaited => {}

            Exhibit::Idle { .. }
            | Exhibit::Live { .. }
            | Exhibit::Recording { still: None, .. }
            | Exhibit::File { .. } => {
                self.flight = None;
                self.last_picture = None;
            }
        }

        match scene.travel {
            Travel::Sending(share) => self.last_share = share,
            Travel::Failed => {}
            Travel::Here | Travel::Public => self.last_share = 0.,
        }

        self.scene = scene;
    }

    /// The picture of the next scene is on another page now, and comes from there.
    ///
    /// Without an arrival, one that is still on its way takes its place at once.
    pub(crate) fn expect(&mut self, arrival: Option<Arrival>) {
        if let Some(flight) = &mut self.flight {
            flight.land();
        }

        self.expected = arrival;
    }

    /// The picture on the bench comes from this place, measured from the window.
    ///
    /// Call it after [`Bench::show`]. The picture waits there until somebody can see it.
    /// A picture that is on its way or has landed stays as it is.
    /// One that still waits is put down when its place is not known any more.
    pub(crate) fn receive(&mut self, from: Option<Bounds<Pixels>>, is_visible: bool) {
        let is_new = self.flight.is_none()
            && self.last_picture.is_some()
            && self.settled != Some(self.arrivals);

        if is_new && let Some(from) = from {
            self.take_off(Flight::from_screen(from));
        }

        let Some(flight) = &mut self.flight else {
            return;
        };

        if from.is_none() && flight.is_waiting() {
            flight.land();
        } else if is_visible {
            flight.set_off();
        }
    }

    /// The picture and where it is now, for a page that shows it next.
    pub(crate) fn departure(&self) -> Option<Arrival> {
        let picture = self.last_picture.clone()?;
        let area = self.picture_area.get();
        let at_rest = || (!area.is_empty()).then(|| Course::rest(Pose::bench(&picture, area)));
        // One that is still on its way turns around where it is.
        let from = self
            .flight
            .as_ref()
            .and_then(Flight::painted)
            .or_else(at_rest)?;

        Some(Arrival { picture, from })
    }

    /// The share that the last upload of this exhibit has reached, or zero.
    pub(crate) const fn reached(&self) -> f32 {
        self.last_share
    }

    /// The picture that lies on the bench, also while its file is read again.
    pub(crate) const fn picture(&self) -> Option<&Picture> {
        self.last_picture.as_ref()
    }

    /// Where the picture lies in the window, for something that stands beside it.
    ///
    /// It is known as soon as the bench has been laid out for the frame.
    pub(crate) fn picture_area(&self) -> Rc<Cell<Bounds<Pixels>>> {
        Rc::clone(&self.picture_area)
    }

    fn take_off(&mut self, flight: Flight) {
        self.flights = self.flights.wrapping_add(1);
        self.flight = Some(flight);
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.pointer = Some(event.position);
        self.hand_moved(event.position);

        if self.last_picture.is_some() {
            cx.notify();
        }
    }

    fn hovered(&mut self, is_inside: bool, window: &Window, cx: &mut Context<Self>) {
        self.is_hovered = is_inside;

        // A pressed key ends the hover as well, but the pointer still names a pixel.
        if !is_inside && !self.picture_area.get().contains(&window.mouse_position()) {
            self.pointer = None;
        }

        cx.notify();
    }

    fn pressed(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.scene.is_pressable {
            cx.emit(Pressed::Capture);
        }
    }

    /// What the display in use shows, and how far it has been drawn.
    fn sketch(&self, window: &mut Window, cx: &mut App) -> Option<Sketch> {
        let Exhibit::Idle { aim, goes_to, .. } = self.scene.exhibit else {
            return None;
        };
        let hovered = (self.is_hovered && self.scene.is_pressable).then_some(Aim::Region);
        let wanted = aim.or(hovered);
        // Each has its own animation, so the old one fades while the new one is drawn.
        let mut share = |id: &'static str, aim| {
            motion::presence(id, wanted == Some(aim), motion::REVEAL, window, cx).progress
        };
        let screen = share("bench-aim-screen", Aim::Screen);
        let region = share("bench-aim-region", Aim::Region);

        let fading = if screen > region {
            Aim::Screen
        } else {
            Aim::Region
        };

        let aim = wanted.unwrap_or(fading);

        Some(Sketch {
            aim,
            goes_to,
            share: match aim {
                Aim::Screen => screen,
                Aim::Region => region,
            },
        })
    }

    fn frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Frame {
        let key = |name: &'static str| ElementId::NamedInteger(name.into(), self.arrivals);
        let has_picture = self.last_picture.is_some();
        let flight = ElementId::NamedInteger("bench-flight".into(), self.flights);
        let flown = self
            .flight
            .as_mut()
            .filter(|_| has_picture)
            .and_then(|way| way.advance(flight, window, cx));
        // Extents of something that is not there yet would only flash.
        // While its file is read again, the picture before it is still there.
        let is_awaited = matches!(self.scene.exhibit, Exhibit::Awaited) && !has_picture;
        let is_live = matches!(self.scene.exhibit, Exhibit::Recording { .. });
        let is_idle = matches!(self.scene.exhibit, Exhibit::Idle { .. });
        let is_there = (has_picture || is_live || is_idle) && flight::is_in_reach(flown);
        let measured = if self.settled == Some(self.arrivals) && !is_awaited {
            1.
        } else {
            motion::take_measure(key("bench-measure"), is_there, window, cx)
        };
        let share = match self.scene.travel {
            Travel::Here => 0.,
            Travel::Sending(share) => share,
            Travel::Failed => self.last_share,
            Travel::Public => 1.,
        };
        let is_failed = self.scene.travel == Travel::Failed;
        let is_sending = matches!(self.scene.travel, Travel::Sending(_));
        let shared = motion::follow(key("bench-shared"), share, window, cx).clamp(0., 1.);
        // The meaning changes when the last of it arrives, and not a moment later.
        let is_public = shared > ARRIVAL && self.scene.travel == Travel::Public;

        if let Exhibit::Idle { invitation, .. } = &self.scene.exhibit {
            self.detail = motion::swap("bench-detail", invitation.detail.clone(), window, cx);
        }

        let is_playable = self.scene.playtime.is_some()
            && has_picture
            && flown.is_none()
            && !self.is_sample
            && !self.is_inspecting();
        let mut ease = |name, is_on, duration| {
            motion::ease(key(name), if is_on { 1. } else { 0. }, duration, window, cx)
        };
        let dimmed = ease("bench-dimmed", is_live && is_there, motion::PUSH);
        let playable = ease("bench-playable", is_playable, motion::REVEAL);
        let failed = ease("bench-failed", is_failed, motion::REVEAL);
        let arrived = ease("bench-arrived", is_public, motion::QUICK);

        let frame = Frame {
            flown,
            measured,
            shared,
            reported: share,
            failed,
            is_sending: is_sending || self.scene.travel == Travel::Public && !is_public,
            is_public,
            arrived,
            sketch: self.sketch(window, cx),
            pointer: self.pointer,
            dimmed,
            playable,
            rulers: self.come_out(window, cx),
        };

        #[cfg(test)]
        {
            self.drawn = Some(frame);
        }

        if is_there && measured >= 1. {
            self.settled = Some(self.arrivals);
        }

        frame
    }

    /// Let the rulers come out that have something to state, and take the others back.
    fn come_out(&mut self, window: &mut Window, cx: &mut App) -> Rulers {
        let is_sending = matches!(self.scene.travel, Travel::Sending(_));

        self.rulers = match &self.scene.exhibit {
            _ if self.last_picture.is_some() && self.is_exact() => (true, true),

            Exhibit::Idle { layout, .. } => {
                let is_known = Displays::read(layout, window, cx).pixels().is_some();

                (is_known, is_known)
            }

            Exhibit::Recording { extent, .. } => (extent.is_some(), extent.is_some()),

            // Nobody knows yet what comes, so nothing moves for it.
            Exhibit::Picture(_) | Exhibit::Awaited => self.rulers,

            // Only the share that was sent has a scale.
            Exhibit::Live { .. } | Exhibit::File { .. } => {
                let has_stopped = self.scene.travel == Travel::Failed && self.last_share > 0.;

                (is_sending || has_stopped, false)
            }
        };

        let mut share = |id, is_out| {
            let share = if is_out { 1. } else { 0. };

            motion::ease(id, share, motion::REVEAL, window, cx)
        };

        Rulers {
            top: share("bench-ruler-top", self.rulers.0),
            left: share("bench-ruler-left", self.rulers.1),
        }
    }

    /// Whether the picture says how many pixels its file has.
    const fn is_exact(&self) -> bool {
        !matches!(self.scene.exhibit, Exhibit::Recording { extent: None, .. })
    }

    /// Work out where everything goes, and lay out the elements that stand on the bench.
    fn set_up(
        &self,
        bounds: Bounds<Pixels>,
        frame: Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stage {
        let areas = stage::areas(bounds, frame.rulers);
        let room = areas.inner();

        let mut stage = match (&self.last_picture, &self.scene.exhibit) {
            (Some(picture), _) => {
                let content = Content::Picture {
                    picture: picture.clone(),
                    loupe: self.reading(picture),
                    aimed: self.aimed_pixel(),
                    is_exact: self.is_exact(),
                };

                Stage::new(areas, frame, content, window)
            }

            (
                None,
                Exhibit::Idle {
                    invitation, layout, ..
                },
            ) => {
                let mut words = invite(invitation, &self.detail, cx).into_any_element();
                let extent = measure(&mut words, room, window, cx);
                let displays = Displays::read(layout, window, cx);
                let (arrangement, place) = arrange(room, extent, &displays);
                let mut stage = Stage::new(areas, frame, Content::Idle(arrangement), window);

                words.prepaint_at(place, window, cx);
                stage.overlays.push(words);

                stage
            }

            (None, Exhibit::Live { title, detail }) => {
                let mut stage = Stage::new(areas, frame, Content::Live, window);

                stage.stand(statement(title, detail, cx), room, window, cx);

                stage
            }

            (
                None,
                Exhibit::File {
                    name,
                    detail,
                    excerpt,
                },
            ) => {
                let mut stage = Stage::new(areas, frame, Content::File, window);
                let tile =
                    FileTile::new(name.clone(), detail.clone()).excerpt(excerpt.clone(), room.size);

                stage.stand(tile, room, window, cx);

                stage
            }

            (None, Exhibit::Recording { extent, .. }) => {
                Stage::new(areas, frame, Content::Recording(*extent), window)
            }

            (None, Exhibit::Picture(_) | Exhibit::Awaited) => {
                Stage::new(areas, frame, Content::Nothing, window)
            }
        };

        self.picture_area.set(stage.picture_area());

        if let Some(mut handle) = self.drag_handle(stage.picture_area(), cx) {
            handle.prepaint_as_root(
                stage.picture_area().origin,
                stage.picture_area().size.map(AvailableSpace::Definite),
                window,
                cx,
            );
            stage.overlays.push(handle);
        }

        // It lies above the handle, so that a press on it does not begin to drag.
        if let Some(playtime) = self.scene.playtime.filter(|_| frame.playable > 0.) {
            let mut button = play::button(playtime, frame.playable, cx).into_any_element();
            let extent = measure(&mut button, room, window, cx);
            let place = play::place(stage.picture_area(), extent);

            button.prepaint_at(window.pixel_snap_point(place), window, cx);
            stage.overlays.push(button);
        }

        stage
    }

    /// Lies over the picture, so that it can be dragged out as a file.
    fn drag_handle(&self, area: Bounds<Pixels>, cx: &App) -> Option<AnyElement> {
        let path = self.scene.file.clone()?;
        let picture = self.last_picture.clone().filter(|_| !self.is_sample)?;

        if area.size.width <= px(0.) {
            return None;
        }

        let cursor = if self.is_inspecting() {
            CursorStyle::Crosshair
        } else if drag_out::works(cx) {
            CursorStyle::OpenHand
        } else {
            CursorStyle::Arrow
        };
        let handle = div()
            .id("bench-picture")
            .test_support()
            .size_full()
            .cursor(cursor)
            .bg(cx.tk().bench.opacity(0.));

        Some(drag_out::as_file(handle, path, DraggedCapture(picture), cx).into_any_element())
    }

    /// The picture above the whole window, on its way to its place on the bench.
    fn flying_picture(&self, frame: Frame) -> Option<impl IntoElement> {
        let flown = frame.flown?;
        let picture = self.last_picture.clone()?;
        let flight = self.flight.as_ref()?.clone();
        let target = Rc::clone(&self.picture_area);
        // Deferred, so the bench has already found the place, and nothing cuts the picture.
        let surface = canvas(
            |_, _, _| (),
            move |_, (), window, cx| flight.paint(&picture, target.get(), flown, window, cx),
        );

        Some(deferred(surface.absolute().size_0()))
    }
}

impl EventEmitter<Pressed> for Bench {}

impl Render for Bench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame(window, cx);
        let bench = cx.entity();
        let label = self.scene.label.clone();
        let is_pressable = self.scene.is_pressable;
        let surface = canvas(
            move |bounds, window, cx| {
                bench.update(cx, |bench, cx| bench.set_up(bounds, frame, window, cx))
            },
            |_, stage, window, cx| stage.paint(window, cx),
        )
        .absolute()
        .inset_0()
        .size_full();

        let area = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(surface)
            .children(self.inspect_button(cx))
            .children(self.flying_picture(frame));

        area.id("bench")
            .test_support()
            .when_some(self.inspection.as_ref(), |bench, inspection| {
                bench
                    .track_focus(inspection.focus())
                    .on_key_down(cx.listener(Self::loupe_key))
            })
            .map(|bench| {
                if self.is_inspecting() {
                    bench
                        .role(Role::Application)
                        .aria_label(self.spoken())
                        .aria_description(inspection::KEYS)
                } else if label.is_empty() {
                    bench
                } else {
                    bench.role(Role::Image).aria_label(label)
                }
            })
            .on_mouse_move(cx.listener(Self::pointer_moved))
            .on_hover(cx.listener(|bench, is_inside: &bool, window, cx| {
                bench.hovered(*is_inside, window, cx);
            }))
            .when(is_pressable, |bench| {
                bench.cursor_pointer().on_click(cx.listener(Self::pressed))
            })
    }
}

/// Words on an empty bench: what to do and the shortcut for it.
fn invite(invitation: &Invitation, detail: &(SharedString, f32), cx: &App) -> Div {
    let t = cx.tk();
    let (shown, clarity) = detail.clone();
    let is_changing = shown != invitation.detail;
    // The next line already takes its room, so that nothing moves when it is there.
    let next = is_changing.then(|| {
        div()
            .max_w(LINE)
            .opacity(0.)
            .child(invitation.detail.clone())
    });
    // The old line breaks where it did, however long the next one is.
    let shown = text(shown)
        .max_w(LINE)
        .when(is_changing, |line| {
            line.absolute().top_0().left_1_2().ml(-LINE / 2.).w(LINE)
        })
        .text_color(t.bench_ink_2.opacity(clarity));

    v_flex()
        .items_center()
        .text_center()
        .max_w(LINE)
        .child(
            text(invitation.title.clone())
                .t_title()
                .text_color(t.bench_ink),
        )
        .children(invitation.shortcut.clone().map(|keys| {
            div()
                .mt(px(12.))
                .mb(px(10.))
                .child(KeyCaps::new(keys, CapSize::Large).on_bench())
        }))
        .child(
            div()
                .relative()
                .mt(px(2.))
                .t_body()
                .children(next)
                .child(shown),
        )
}

/// The picture on its way into another program.
#[derive(Clone, Debug)]
struct DraggedCapture(Picture);

impl Render for DraggedCapture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const WIDTH: Pixels = px(120.);

        let physical = WIDTH / px(1.) * window.scale_factor();

        gpui_kit::img(self.0.for_width(physical).clone())
            .w(WIDTH)
            .shadow(cx.tk().float_shadow())
            .opacity(0.9)
    }
}

/// Words in the middle of the bench, over the crop marks of something that runs.
fn statement(title: &SharedString, detail: &SharedString, cx: &App) -> Div {
    let t = cx.tk();

    v_flex()
        .items_center()
        .text_center()
        .max_w(px(300.))
        .child(text(title.clone()).t_title().text_color(t.bench_ink))
        .child(
            text(detail.clone())
                .mt(px(2.))
                .t_body()
                .text_color(t.bench_ink_2),
        )
}

fn measure(
    element: &mut AnyElement,
    room: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Size<Pixels> {
    let available = size(
        AvailableSpace::Definite(room.size.width),
        AvailableSpace::MinContent,
    );

    element.layout_as_root(available, window, cx)
}

/// Displays and words share the bench: inside the drawn frame where it is large enough.
///
/// Otherwise the words stand below the displays, and in a low window they stand alone.
fn arrange(
    room: Bounds<Pixels>,
    words: Size<Pixels>,
    displays: &Displays,
) -> (Option<Arrangement>, Point<Pixels>) {
    let centered = |area: Bounds<Pixels>| Point {
        x: area.center().x - words.width / 2.,
        y: area.center().y - words.height / 2.,
    };
    let framed = words.map(|length| length + AIR * 2.);
    let fits = |area: Bounds<Pixels>| {
        // The frame was made to measure, except for what gets lost in the calculation.
        area.size.width > framed.width - px(1.) && area.size.height > framed.height - px(1.)
    };

    if let Some(arrangement) = displays
        .arrange(room, displays::around(framed))
        .filter(|all| fits(all.region()))
    {
        let place = centered(arrangement.in_use);

        return (Some(arrangement), place);
    }

    let mut above = room;

    above.size.height -= words.height + AIR;

    match displays
        .arrange(above, above.size)
        .filter(|_| above.size.height >= LEAST_DISPLAY)
    {
        Some(arrangement) => {
            // What the displays leave free is above and below both, and not between them.
            let below = Point {
                x: room.center().x - words.width / 2.,
                y: arrangement.bounds().bottom() + AIR,
            };

            (Some(arrangement), below)
        }

        None => (None, centered(room)),
    }
}

#[cfg(test)]
mod tests;
