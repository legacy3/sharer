//! All displays together: one hand, one frame, and one decision.
//!
//! The overlays only show what happens here, and they never touch each other.
//! So it does not matter which of them has the keyboard, and which one the mouse.

use std::{collections::BTreeSet, rc::Rc, sync::Arc};

use async_channel::Sender;
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, Global, KeyDownEvent, KeyUpEvent, Pixels, Point,
    RenderImage, SharedString, Size, Subscription, Task, point,
};
use sharer::capture::{CapturedScreen, NormalizedRegion};

use super::{
    Decision, Goal, Table,
    aim::{Aim, Grid},
    hint::Lesson,
};
use crate::ui::{
    motion,
    widgets::{crosshair::is_tremor, loupe},
    words,
};

const WHOLE_DISPLAY: [f32; 4] = [0., 0., 1., 1.];

/// Who moves the crosshair. The instruction follows the one that is at work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Leader {
    Hand,
    Keys,
}

/// What a click would take: a window, or else the whole display.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Offer {
    pub region: [f32; 4],
    pub area: Bounds<i32>,
    pub name: SharedString,
}

/// Somebody has finished a drag since the start, and knows what the hand can do.
#[derive(Debug)]
struct Practiced;

impl Global for Practiced {}

/// The state of a selection.
pub(super) struct Desk {
    table: Rc<Table>,
    decide: Sender<Decision>,
    images: Vec<Arc<RenderImage>>,
    /// Every display in the window that shows it.
    grids: Vec<Grid>,
    /// The display on each open overlay. Some desktops have room for only one of them.
    overlays: Vec<usize>,
    /// The display with the crosshair. The keyboard may belong to another one.
    screen: Option<usize>,
    /// Where the mouse is, while the keys may be at work on another display.
    hand: Option<(usize, Point<Pixels>)>,
    aim: Aim,
    leader: Leader,
    /// Every key that is down, until it is released itself. Only X11 needs them.
    held_keys: BTreeSet<String>,
    /// A frame was drawn, and the first instruction is not needed any more.
    has_begun: bool,
    /// Nothing changes on the screen between the decision and the end of the overlays.
    is_decided: bool,
    /// All that can be seen is about to be recorded.
    is_nothing_left: bool,
    copied: Option<SharedString>,
    fading: Option<Task<()>>,
    _displays: Subscription,
}

impl Desk {
    pub(super) fn new(
        table: Rc<Table>,
        decide: Sender<Decision>,
        images: Vec<Arc<RenderImage>>,
        cx: &Context<Self>,
    ) -> Self {
        let grids = table
            .screens
            .iter()
            .map(|screen| {
                let extent = screen.selector_dimensions();

                Grid::new(extent, Size::default())
            })
            .collect();
        let places = places(cx);
        let desk = cx.weak_entity();
        let displays = cx.observe_displays(move |_, cx| {
            // A display may also report something that does not concern the pictures.
            if places != self::places(cx) {
                let _ = desk.update(cx, |desk, cx| desk.decide(Decision::Interrupted, cx));
            }
        });

        Self {
            table,
            decide,
            images,
            grids,
            overlays: Vec::new(),
            screen: None,
            hand: None,
            aim: Aim::default(),
            leader: Leader::Hand,
            held_keys: BTreeSet::new(),
            has_begun: false,
            is_decided: false,
            is_nothing_left: false,
            copied: None,
            fading: None,
            _displays: displays,
        }
    }

    /// An overlay shows this display now, and not the one `before` any more.
    pub(super) fn show(&mut self, screen: usize, before: Option<usize>, cx: &mut Context<Self>) {
        let left =
            before.and_then(|before| self.overlays.iter().position(|shown| *shown == before));

        if let Some(left) = left {
            self.overlays.swap_remove(left);
        }

        self.overlays.push(screen);

        // What was aimed at before cannot be seen any more.
        if self.screen.is_some_and(|aimed| !self.is_shown(aimed)) {
            self.screen = None;
            self.aim = Aim::default();
        }

        // The mouse is still at the same place of the window.
        if let Some((last, _)) = &mut self.hand
            && !self.overlays.contains(last)
        {
            *last = screen;
        }

        cx.notify();
    }

    pub(super) fn has_other_displays(&self) -> bool {
        self.shown().count() > 1
    }

    /// Wayland compositors do not all tell where their windows are.
    pub(super) fn offers_windows(&self) -> bool {
        self.shown().any(|(_, screen)| screen.offers_windows())
    }

    pub(super) fn goal(&self) -> &Goal {
        &self.table.goal
    }

    /// The window that shows a display has this size and this scale now.
    pub(super) fn fit(&mut self, screen: usize, view: Size<Pixels>, scale: f32) {
        let density = self.table.goal.density(scale);
        let extent = self
            .table
            .screens
            .get(screen)
            .map(CapturedScreen::selector_dimensions);

        if let Some((grid, extent)) = self.grids.get_mut(screen).zip(extent) {
            *grid = Grid::new(extent, view).with_density(density);
        }
    }

    pub(super) fn grid(&self, screen: usize) -> Grid {
        self.grids
            .get(screen)
            .copied()
            .unwrap_or_else(|| Grid::new((1, 1), Size::default()))
    }

    /// The hand, if it is on this display.
    pub(super) fn aim_on(&self, screen: usize) -> Option<&Aim> {
        (self.screen == Some(screen)).then_some(&self.aim)
    }

    pub(super) fn picture(&self, screen: usize) -> Option<&Arc<RenderImage>> {
        self.images.get(screen)
    }

    pub(super) fn take_pictures(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.images)
    }

    pub(super) const fn is_decided(&self) -> bool {
        self.is_decided
    }

    /// The color that was copied a moment ago.
    pub(super) const fn copied(&self) -> Option<&SharedString> {
        self.copied.as_ref()
    }

    /// What a click would take, as long as no frame is drawn.
    pub(super) fn offer(&self) -> Option<Offer> {
        let screen = self.screen?;
        let pixel = self.aim.meant().filter(|_| self.aim.frame().is_none())?;

        self.offer_at(screen, pixel)
    }

    /// Why the frame cannot be taken, or what is offered if there is no frame.
    pub(super) fn refusal(&self) -> Option<SharedString> {
        let area = match self.aim.frame() {
            Some(frame) => frame,
            None => self.offer()?.area,
        };

        self.table
            .goal
            .refusal(self.grid(self.screen?).captured(area.size))
    }

    /// The instruction for the next step, or nothing if nobody needs one.
    pub(super) fn lesson(&self, cx: &App) -> Option<Lesson> {
        if self.is_decided {
            return None;
        }

        match self.leader {
            Leader::Keys if self.aim.is_begun() => Some(Lesson::Draw),

            Leader::Keys => Some(Lesson::Point),

            Leader::Hand if self.aim.frame().is_some() => {
                (!cx.has_global::<Practiced>()).then_some(Lesson::Carry)
            }

            Leader::Hand => (!self.has_begun).then_some(Lesson::Begin),
        }
    }

    /// The state in words, for everybody who moves the crosshair without seeing it.
    pub(super) fn spoken(&self) -> Option<SharedString> {
        let farewell = self.table.goal.farewell.as_ref();

        if let Some(farewell) = farewell.filter(|_| self.is_nothing_left) {
            return Some(farewell.clone());
        }

        if let Some(color) = &self.copied {
            return Some(format!("{color} copied").into());
        }

        let pixel = self.aim.point().filter(|_| self.leader == Leader::Keys)?;
        let place = format!("{}, {}", pixel.x, pixel.y);
        let state = if let Some(frame) = self.aim.frame() {
            let extent = words::pixels(frame.size.width, frame.size.height);

            format!("{extent}, corner at {place}")
        } else {
            let offer = self.offer()?;
            let extent = words::pixels(offer.area.size.width, offer.area.size.height);

            format!("{place}, {}, {extent}", offer.name)
        };

        Some(match self.refusal() {
            Some(reason) => format!("{state}. {reason}").into(),
            None => state.into(),
        })
    }

    /// The mouse is at this position of a display.
    pub(super) fn follow(
        &mut self,
        screen: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.is_decided || !self.is_shown(screen) {
            return;
        }

        // A frame belongs to the display on which it began.
        if self.screen != Some(screen) && self.aim.is_begun() {
            return;
        }

        // On its own display the hand has to move for some pixels before it leads again.
        let is_resting = self
            .hand
            .is_some_and(|(last, place)| last == screen && is_tremor(place, position));

        if self.leader == Leader::Keys && self.screen != Some(screen) && is_resting {
            return;
        }

        self.hand = Some((screen, position));
        self.arrive(screen);
        self.aim.follow(position, &self.grid(screen));

        if !self.aim.is_led_by_keys() {
            self.leader = Leader::Hand;
        }

        self.has_begun |= self.aim.frame().is_some();
        cx.notify();
    }

    pub(super) fn press(&mut self, screen: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.is_decided || !self.is_shown(screen) {
            return;
        }

        self.hand = Some((screen, position));
        self.arrive(screen);
        self.aim.press(position, &self.grid(screen));
        self.leader = Leader::Hand;
        cx.notify();
    }

    pub(super) fn release(
        &mut self,
        screen: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.is_decided || self.screen != Some(screen) || !self.aim.is_pressed() {
            return;
        }

        self.follow(screen, position, cx);

        if self.aim.is_taken_back(&self.grid(screen)) {
            self.aim.let_go();
        } else {
            self.take(cx);
        }
    }

    /// The mouse has left a display. A frame that is being drawn stays.
    pub(super) fn leave(&mut self, screen: usize, cx: &mut Context<Self>) {
        let is_held = self.aim.is_begun() || self.leader == Leader::Keys;

        if self.screen == Some(screen) && !is_held && !self.is_decided {
            self.screen = None;
            self.aim = Aim::default();
            cx.notify();
        }
    }

    /// Take back an unfinished frame first, and leave the selection after that.
    pub(super) fn escape(&mut self, cx: &mut Context<Self>) {
        if self.is_decided {
            return;
        }

        if !self.aim.let_go() {
            self.decide(Decision::Left, cx);
        }

        cx.notify();
    }

    /// Move the crosshair with a key. `home` is the display that has the keyboard.
    pub(super) fn step(&mut self, home: usize, by: Point<i32>, cx: &mut Context<Self>) {
        self.lead(home, cx, |aim, grid| aim.step(by, grid));
    }

    /// Go to the next window, or to the previous one, on any display.
    pub(super) fn visit(&mut self, home: usize, is_forward: bool, cx: &mut Context<Self>) {
        if self.is_decided || self.aim.is_begun() {
            return;
        }

        let stops = self.stops();
        let offered = self.screen.zip(self.offer());
        let current = offered.and_then(|(screen, offer)| {
            stops
                .iter()
                .position(|stop| stop.screen == screen && stop.area == offer.area)
        });
        let next = match current {
            Some(current) if is_forward => (current + 1) % stops.len(),

            Some(current) => (current + stops.len() - 1) % stops.len(),

            None => stops
                .iter()
                .position(|stop| stop.screen == home)
                .unwrap_or_default(),
        };

        if let Some(stop) = stops.get(next).copied() {
            self.arrive(stop.screen);
            self.lead(stop.screen, cx, |aim, grid| aim.jump(stop.pixel, grid));
        }
    }

    /// An overlay has the keyboard now, and these keys were down before.
    ///
    /// The release of any other key went to whoever had the keyboard in the meantime.
    pub(super) fn begin_keys(&mut self, held: &[&str]) {
        self.held_keys = held.iter().map(|key| (*key).to_owned()).collect();
    }

    pub(super) fn key(&mut self, home: usize, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke.key;
        // The X server repeats a key without saying so. The others do say it, and macOS never
        // tells that a key was released that went down together with Command.
        let is_remembered = !self.held_keys.insert(key.clone());
        let is_repeated = event.is_held || (cfg!(target_os = "linux") && is_remembered);

        // One press does one thing. The next step may take something, or leave the selection.
        if self.is_decided || is_repeated {
            return;
        }

        match key.as_str() {
            "escape" => self.escape(cx),
            "enter" => self.enter(home, cx),
            "space" => self.space(home, cx),
            "c" => self.copy_color(cx),
            _ => {}
        }
    }

    pub(super) fn key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<Self>) {
        self.held_keys.remove(&event.keystroke.key);

        if event.keystroke.key == "space"
            && let Some(screen) = self.screen
        {
            self.aim.put_down(&self.grid(screen));
            cx.notify();
        }
    }

    /// End the selection. Only the first decision counts.
    pub(super) fn decide(&mut self, decision: Decision, cx: &mut Context<Self>) {
        self.is_decided = true;
        let _ = self.decide.try_send(decision);

        cx.notify();
    }

    /// The displays that have an overlay. Nobody can choose something on the others.
    fn shown(&self) -> impl Iterator<Item = (usize, &CapturedScreen)> {
        self.table
            .screens
            .iter()
            .enumerate()
            .filter(|(screen, _)| self.is_shown(*screen))
    }

    /// Whether a display has an overlay now.
    ///
    /// A frame that is still on the screen reports the mouse for the display that it shows.
    /// This may be the one that its overlay has just left.
    fn is_shown(&self, screen: usize) -> bool {
        self.overlays.contains(&screen)
    }

    /// The crosshair is on this display now, and so it has left the others.
    fn arrive(&mut self, screen: usize) {
        if self.screen.replace(screen) != Some(screen) {
            self.aim = self
                .hand
                .filter(|(last, _)| *last == screen)
                .map_or_else(Aim::default, |(_, position)| Aim::new(position));
        }
    }

    /// Let the keys do something at the crosshair.
    fn lead(&mut self, home: usize, cx: &mut Context<Self>, work: impl FnOnce(&mut Aim, &Grid)) {
        if self.is_decided {
            return;
        }

        let screen = self.screen.unwrap_or(home);
        let grid = self.grid(screen);

        self.arrive(screen);
        work(&mut self.aim, &grid);

        // During a drag the keys only help the hand.
        if !self.aim.is_pressed() {
            self.leader = Leader::Keys;
        }

        cx.notify();
    }

    /// Take the frame, or else what is offered.
    fn enter(&mut self, home: usize, cx: &mut Context<Self>) {
        let Some(screen) = self.screen else {
            // Nobody takes something that was not outlined before.
            return self.step(home, Point::default(), cx);
        };

        if !self.aim.is_taken_back(&self.grid(screen)) {
            self.take(cx);
        }
    }

    /// Set the first corner, or carry the frame that there is already.
    fn space(&mut self, home: usize, cx: &mut Context<Self>) {
        if !self.aim.is_begun() {
            self.lead(home, cx, Aim::set_corner);
        } else if let Some(screen) = self.screen.filter(|_| !self.aim.is_carrying()) {
            self.aim.carry(&self.grid(screen));
        }
    }

    fn take(&mut self, cx: &mut Context<Self>) {
        // Nobody takes something that cannot be seen.
        let Some(screen) = self.screen.filter(|screen| self.is_shown(*screen)) else {
            return;
        };

        // The flag says why, and a frame waits for somebody to make it smaller.
        if self.refusal().is_some() {
            self.aim.keep();

            return cx.notify();
        }

        let region = match self.aim.frame() {
            Some(frame) => {
                cx.set_global(Practiced);
                self.grid(screen).shares(frame)
            }

            None => self.offer().map_or(WHOLE_DISPLAY, |offer| offer.region),
        };

        // With another display there is room for a window that tells what goes on.
        self.is_nothing_left = self.table.goal.is_recording()
            && self.table.screens.len() == 1
            && region == WHOLE_DISPLAY;
        self.decide(
            Decision::Chosen {
                screen,
                region: NormalizedRegion::new(region),
            },
            cx,
        );
    }

    fn copy_color(&mut self, cx: &mut Context<Self>) {
        let name = self
            .screen
            .zip(self.aim.point())
            .and_then(|(screen, pixel)| {
                loupe::exact_color(self.picture(screen)?, self.grid(screen).extent(), pixel)
            });
        let Some((_, name)) = name else {
            return;
        };

        cx.write_to_clipboard(ClipboardItem::new_string(name.to_string()));
        self.copied = Some(name);
        self.fading = Some(cx.spawn(async move |desk, cx| {
            cx.background_executor().timer(motion::CONFIRM).await;

            let _ = desk.update(cx, |desk, cx| {
                desk.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn offer_at(&self, screen: usize, pixel: Point<i32>) -> Option<Offer> {
        let grid = self.grid(screen);
        let window = self
            .table
            .screens
            .get(screen)?
            .window_target_at(grid.middle(pixel));
        let (region, name) = window.map_or_else(
            || (WHOLE_DISPLAY, "Entire display".into()),
            |(region, title)| (region, words::safe(title)),
        );

        Some(Offer {
            region,
            area: grid.pixels(region),
            name,
        })
    }

    /// One pixel for everything that a click could take, display by display.
    ///
    /// Windows come first, from the upper left on. The display is around all of them.
    fn stops(&self) -> Vec<Stop> {
        let mut stops = Vec::new();

        for (screen, captured) in self.shown() {
            let mut found = stops_on(screen, captured, &self.grid(screen));

            found.sort_by_key(|stop| {
                let origin = stop.area.origin;

                (stop.region == WHOLE_DISPLAY, origin.y, origin.x)
            });
            stops.append(&mut found);
        }

        stops
    }
}

/// Where the crosshair goes to offer one thing.
#[derive(Clone, Copy, Debug)]
struct Stop {
    screen: usize,
    region: [f32; 4],
    area: Bounds<i32>,
    pixel: Point<i32>,
}

/// Look at pixels all over a display, because windows cover each other.
fn stops_on(screen: usize, captured: &CapturedScreen, grid: &Grid) -> Vec<Stop> {
    const SAMPLES: i32 = 48;

    let extent = grid.extent();
    let spread = |index: i32, length: i32| (index * 2 + 1) * length / (SAMPLES * 2);
    let mut stops = Vec::<Stop>::new();

    for index in 0..SAMPLES * SAMPLES {
        let pixel = point(
            spread(index % SAMPLES, extent.width),
            spread(index / SAMPLES, extent.height),
        );
        let region = captured.selection_region_at(grid.middle(pixel));
        let area = grid.pixels(region);
        let far = |pixel: Point<i32>| {
            let far = pixel - area.center();

            far.x.abs() + far.y.abs()
        };

        // The pixel closest to the middle shows best what is meant.
        match stops.iter_mut().find(|stop| stop.area == area) {
            Some(stop) if far(pixel) < far(stop.pixel) => stop.pixel = pixel,

            Some(_) => {}

            None => stops.push(Stop {
                screen,
                region,
                area,
                pixel,
            }),
        }
    }

    stops
}

/// Where the displays are. A capture of them is only true as long as this stays the same.
fn places(cx: &App) -> Vec<Bounds<Pixels>> {
    cx.displays()
        .iter()
        .map(|display| display.bounds())
        .collect()
}
