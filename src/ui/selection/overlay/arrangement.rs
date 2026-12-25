//! Where everything belongs on one display.
//!
//! It is worked out once after every change. Drawing only moves things there.

use std::rc::Rc;

use gpui_kit::{Bounds, Pixels, Point, SharedString, Size, Window, point, px, size};

use crate::ui::{
    selection::{
        Destination, Table,
        aim::{Aim, Grid},
        desk::{Desk, Offer},
        flag::Label,
        hint::Lesson,
        layout::{self, Flag},
        scene,
    },
    theme::Tokens,
    widgets::loupe::Measures,
    words,
};

/// How far the instruction stays away from things that stand still.
const DISTANCE: Pixels = px(12.);

/// What an arrangement depends on.
pub(super) struct View<'a> {
    pub table: &'a Table,
    pub desk: &'a Desk,
    pub screen: usize,
    /// Where the instruction stands.
    pub hint: Option<Bounds<Pixels>>,
    pub lesson: Option<Lesson>,
    pub tokens: &'a Tokens,
    pub window: &'a Window,
}

/// The loupe stands beside the pointer, or else at the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Loupe {
    /// One or minus one per axis.
    pub side: Point<i32>,
    /// The place at the frame. The last one stays known until the loupe has left it.
    pub dock: Option<Bounds<Pixels>>,
    pub is_docked: bool,
}

/// The places of everything that lies on the picture.
pub(super) struct Arrangement {
    /// The pixel in the middle of the crosshair.
    pub pixel: Option<Point<i32>>,
    /// The pixels in the frame, and the corner towards which it opens.
    pub frame: Option<(Bounds<i32>, Point<i32>)>,
    /// What a click would take. It stays known until its outline is gone.
    pub offer: Option<Offer>,
    pub is_offered: bool,
    /// The frame, or what is offered, is too large to be taken.
    pub is_refused: bool,
    /// Counts the outlines, so that none of them begins at an earlier one.
    pub outlines: usize,
    pub flag: Option<(Rc<Label>, Flag)>,
    pub loupe: Loupe,
    pub lesson: Option<Lesson>,
}

impl Arrangement {
    pub(super) fn update(&mut self, view: &View<'_>) {
        let grid = view.desk.grid(view.screen);
        let aim = view.desk.aim_on(view.screen);
        let offer = aim.and_then(|_| view.desk.offer());

        self.pixel = aim.and_then(Aim::point);
        self.frame = aim.and_then(|aim| aim.frame().zip(aim.direction()));

        if offer.is_some() && !self.is_offered {
            self.outlines += 1;
        }

        self.is_offered = offer.is_some();
        self.offer = offer.or_else(|| self.offer.take());

        if self.frame.is_some() || self.is_offered {
            self.is_refused = view.desk.refusal().is_some();
        }

        if let Some(flag) = self.new_flag(view, &grid) {
            self.flag = Some(flag);
        }

        if let Some(pixel) = self.pixel {
            self.place_loupe(pixel, &grid, view);
        }

        self.lesson = view
            .lesson
            .filter(|_| view.hint.is_none_or(|hint| self.is_free(hint, &grid, view)));
    }

    /// The area where the loupe stands, without any movement.
    fn loupe_area(
        &self,
        pointer: Point<Pixels>,
        loupe: Size<Pixels>,
        screen: Bounds<Pixels>,
    ) -> Bounds<Pixels> {
        self.loupe
            .dock
            .filter(|_| self.loupe.is_docked)
            .unwrap_or_else(|| {
                layout::on_display(layout::loupe_area(pointer, self.loupe.side, loupe), screen)
            })
    }

    /// The flag of the frame, or else of what is offered. Nothing if there is neither.
    fn new_flag(&self, view: &View<'_>, grid: &Grid) -> Option<(Rc<Label>, Flag)> {
        let window = view.window;
        let screen = Bounds::new(Point::default(), window.viewport_size());
        let line = scene::line(window);
        let goal = &view.table.goal;
        let refusal = view.desk.refusal();
        let label = |area: Bounds<i32>, name: Option<&SharedString>| {
            let (width, height) = grid.captured(area.size);
            let figure = words::pixels(width, height).into();
            let label = match &refusal {
                Some(reason) => Label::refused(figure, reason, view.tokens, window),
                None => Label::new(figure, name, view.tokens, window),
            };

            label.recording(goal.is_recording())
        };

        if let Some((frame, direction)) = self.frame {
            let is_undone = view
                .desk
                .aim_on(view.screen)
                .is_some_and(|aim| aim.is_pressed() && aim.is_taken_back(grid));
            let label = if is_undone {
                Label::new("Let go to start over".into(), None, view.tokens, window)
            } else {
                let place = match &goal.destination {
                    Destination::Here => None,
                    Destination::Public { host, .. } => Some(format!("Public on {host}").into()),
                };

                label(frame, place.as_ref())
            };
            let outside = scene::snapped(grid.area(frame), window).dilate(line);
            let flag = layout::flag_of_drag(outside, direction, label.size(), screen);

            return Some((Rc::new(label), flag));
        }

        let offer = self.offer.as_ref().filter(|_| self.is_offered)?;
        let label = label(offer.area, Some(&offer.name));
        let outside = scene::snapped(grid.area(offer.area), window).dilate(line);
        let pointer = self
            .pixel
            .map(|pixel| pixel_area(pixel, grid, window).center());
        let flag = layout::flag_of_window(outside, label.size(), screen, pointer, view.hint);

        Some((Rc::new(label), flag))
    }

    fn place_loupe(&mut self, pixel: Point<i32>, grid: &Grid, view: &View<'_>) {
        let window = view.window;
        let screen = Bounds::new(Point::default(), window.viewport_size());
        let measures = Measures::new(window.scale_factor());
        let pointer = pixel_area(pixel, grid, window).center();
        let flag = self.flag.as_ref().map(|(_, flag)| flag.area);
        let side = layout::side_of_loupe(
            pointer,
            self.loupe.side,
            self.frame.map(|(_, direction)| direction),
            measures.size(),
            screen,
            flag,
        );
        // Beside the pointer there may be no room at all, and then it would be pushed back.
        let beside = layout::on_display(layout::loupe_area(pointer, side, measures.size()), screen);
        let is_in_the_way = |frame: &Bounds<Pixels>| {
            frame.intersects(&beside) || flag.is_some_and(|flag| flag.intersects(&beside))
        };
        let dock = self
            .frame
            .map(|(frame, _)| scene::snapped(grid.area(frame), window))
            .filter(is_in_the_way)
            .and_then(|frame| layout::dock_of_loupe(pointer, frame, measures.size(), screen, flag));

        self.loupe = Loupe {
            side,
            dock: dock.or(self.loupe.dock),
            is_docked: dock.is_some(),
        };
    }

    /// Whether the instruction can stand at its place without being in the way.
    fn is_free(&self, hint: Bounds<Pixels>, grid: &Grid, view: &View<'_>) -> bool {
        let window = view.window;
        let pointer = self
            .pixel
            .map(|pixel| pixel_area(pixel, grid, window).center());
        let screen = Bounds::new(Point::default(), window.viewport_size());
        let extent = Measures::new(window.scale_factor()).size();
        let loupe = pointer.map(|pointer| self.loupe_area(pointer, extent, screen));
        let frame = self.frame.map(|(frame, _)| grid.area(frame));
        let flag = self
            .flag
            .as_ref()
            .filter(|_| self.is_offered || frame.is_some())
            .map(|(_, flag)| flag.area);
        let around = hint.dilate(DISTANCE);

        !pointer.is_some_and(|pointer| hint.dilate(layout::PERSONAL_SPACE).contains(&pointer))
            && ![loupe, flag, frame]
                .into_iter()
                .flatten()
                .any(|area| area.intersects(&around))
    }
}

impl Default for Arrangement {
    fn default() -> Self {
        Self {
            pixel: None,
            frame: None,
            offer: None,
            is_offered: false,
            is_refused: false,
            outlines: 0,
            flag: None,
            loupe: Loupe {
                side: point(1, 1),
                dock: None,
                is_docked: false,
            },
            lesson: None,
        }
    }
}

/// Where one pixel lies, on whole pixels of the window.
pub(super) fn pixel_area(pixel: Point<i32>, grid: &Grid, window: &Window) -> Bounds<Pixels> {
    scene::snapped(grid.area(Bounds::new(pixel, size(1, 1))), window)
}
