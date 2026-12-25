//! Where the hand points and what it holds, in whole pixels of one display.
//!
//! The scale of a window cannot move an edge, because everything counts pixels of the display.
//! Only [`Grid`] knows about positions in the window.

use gpui_kit::{Bounds, Pixels, Point, Size, point, px, size};

use crate::ui::{
    number::{float, whole},
    widgets::{
        crosshair::{SLIP, is_tremor},
        loupe::{area_of, pixel_at},
    },
};

/// Edges are handed over as shares of the display, and rounded down there.
///
/// Without this small part of a pixel, some of them would come back one pixel lower.
const INSIDE_THE_PIXEL: f32 = 1. / 64.;

/// The pixels of a display, and the window that shows all of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Grid {
    extent: Size<i32>,
    view: Size<Pixels>,
    /// How many captured pixels are beside each other in one pixel of the display.
    density: f32,
}

impl Grid {
    /// `extent` is the size of the display in the unit of a captured rectangle.
    pub(super) fn new((width, height): (u32, u32), view: Size<Pixels>) -> Self {
        let count = |length: u32| i32::try_from(length).unwrap_or(i32::MAX).max(1);

        Self {
            extent: size(count(width), count(height)),
            view: view.map(|length| length.max(px(1.))),
            density: 1.,
        }
    }

    /// Displays are measured in points on some systems, and captured in finer pixels.
    pub(super) const fn with_density(mut self, density: f32) -> Self {
        self.density = density;
        self
    }

    /// The size of the capture of an area.
    pub(super) fn captured(&self, extent: Size<i32>) -> (u32, u32) {
        let along = |length: i32| {
            let length = whole(float(length) * self.density);

            u32::try_from(length).unwrap_or_default()
        };

        (along(extent.width), along(extent.height))
    }

    pub(super) const fn extent(&self) -> Size<i32> {
        self.extent
    }

    /// The pixel under a position, or the nearest one.
    pub(super) fn pixel(&self, position: Point<Pixels>) -> Point<i32> {
        let window = Bounds::new(Point::default(), self.view);

        pixel_at(position, window, self.extent)
    }

    /// Where these pixels lie in the window.
    pub(super) fn area(&self, pixels: Bounds<i32>) -> Bounds<Pixels> {
        area_of(
            pixels,
            Bounds::new(Point::default(), self.view),
            self.extent,
        )
    }

    /// The middle of a pixel as a share of the display.
    pub(super) fn middle(&self, pixel: Point<i32>) -> [f32; 2] {
        let along = |pixel: i32, count: i32| (float(pixel) + 0.5) / float(count);

        [
            along(pixel.x, self.extent.width),
            along(pixel.y, self.extent.height),
        ]
    }

    /// The pixels of an area that is given in shares of the display.
    pub(super) fn pixels(&self, [x, y, width, height]: [f32; 4]) -> Bounds<i32> {
        let along = |share: f32, count: i32| whole(share * float(count));

        Bounds::new(
            point(along(x, self.extent.width), along(y, self.extent.height)),
            size(
                along(width, self.extent.width),
                along(height, self.extent.height),
            ),
        )
    }

    /// The same area in shares of the display, as the capture expects it.
    pub(super) fn shares(&self, pixels: Bounds<i32>) -> [f32; 4] {
        let start = |pixel: i32, count: i32| (float(pixel) + INSIDE_THE_PIXEL) / float(count);
        let length = |length: i32, count: i32| float(length) / float(count);

        [
            start(pixels.origin.x, self.extent.width),
            start(pixels.origin.y, self.extent.height),
            length(pixels.size.width, self.extent.width),
            length(pixels.size.height, self.extent.height),
        ]
    }

    /// How large one pixel appears in the window.
    fn unit(&self) -> Size<Pixels> {
        size(
            self.view.width / float(self.extent.width),
            self.view.height / float(self.extent.height),
        )
    }

    fn clamp(&self, pixel: Point<i32>) -> Point<i32> {
        point(
            pixel.x.clamp(0, self.extent.width - 1),
            pixel.y.clamp(0, self.extent.height - 1),
        )
    }
}

/// The pixel that the hand points at, and the frame that it draws.
#[derive(Debug, Default)]
pub(super) struct Aim {
    point: Option<Point<i32>>,
    start: Option<Start>,
    /// The last position of the mouse.
    hand: Point<Pixels>,
    /// Where the mouse was when a key took the pixel over.
    rest: Option<Point<Pixels>>,
    carry: Option<Carry>,
}

/// The corner at which a frame begins.
#[derive(Clone, Copy, Debug)]
struct Start {
    pixel: Point<i32>,
    /// Where the button went down. A key needs no button.
    pressed: Option<Point<Pixels>>,
    /// The hand has left the start once, and from then on this is a frame.
    ///
    /// It stays one until it is finished or taken back, however thin it becomes.
    is_drawn: bool,
}

/// A frame that moves as a whole.
#[derive(Clone, Copy, Debug)]
struct Carry {
    hand: Point<i32>,
    start: Point<i32>,
    corner: Point<i32>,
}

impl Aim {
    /// Nothing is aimed at yet, but the hand is already there.
    pub(super) fn new(hand: Point<Pixels>) -> Self {
        Self {
            hand,
            ..Self::default()
        }
    }

    /// The pixel in the middle of the crosshair.
    pub(super) const fn point(&self) -> Option<Point<i32>> {
        self.point
    }

    /// The pixel that a click means: where the button went down, however the hand slips.
    pub(super) fn meant(&self) -> Option<Point<i32>> {
        self.start.map(|start| start.pixel).or(self.point)
    }

    /// Which way the frame opens from the corner where it began.
    pub(super) fn direction(&self) -> Option<Point<i32>> {
        let (start, corner) = (self.start?.pixel, self.point?);
        let sign = |distance: i32| if distance < 0 { -1 } else { 1 };

        Some(point(sign(corner.x - start.x), sign(corner.y - start.y)))
    }

    /// The pixels between both corners, including them. Nothing while a click is possible.
    pub(super) fn frame(&self) -> Option<Bounds<i32>> {
        let start = self.start.filter(|start| start.is_drawn)?.pixel;
        let corner = self.point?;
        let far = (corner - start).map(i32::abs);

        Some(Bounds::new(start.min(&corner), size(far.x + 1, far.y + 1)))
    }

    /// Whether the hand has brought the frame back to where it began.
    ///
    /// Nobody wants to capture that. Keys place single pixels, so they mean what they do.
    pub(super) fn is_taken_back(&self, grid: &Grid) -> bool {
        let Some((frame, start)) = self.frame().zip(self.start) else {
            return false;
        };

        if start.pressed.is_none() || self.rest.is_some() {
            return frame.size == size(1, 1);
        }

        let unit = grid.unit();

        point(
            unit.width * float(frame.size.width - 1),
            unit.height * float(frame.size.height - 1),
        )
        .magnitude()
            <= SLIP
    }

    pub(super) fn follow(&mut self, position: Point<Pixels>, grid: &Grid) {
        let is_near = |place: Point<Pixels>| is_tremor(place, position);

        self.hand = position;

        if self.rest.is_some_and(is_near) {
            return;
        }

        self.rest = None;

        if let Some(start) = &mut self.start {
            start.is_drawn |= !start.pressed.is_some_and(is_near);
        }

        let pixel = grid.pixel(position);

        match self.carry {
            Some(carry) => self.shift(carry, pixel - carry.hand, grid),
            None => self.point = Some(pixel),
        }
    }

    /// Begin a frame under the hand, or go on with one from the keys.
    pub(super) fn press(&mut self, position: Point<Pixels>, grid: &Grid) {
        self.follow(position, grid);
        self.carry = None;

        let begun = self.start.filter(|start| start.pressed.is_none());

        self.start = self.point.map(|pixel| Start {
            pixel: begun.map_or(pixel, |begun| begun.pixel),
            pressed: Some(position),
            is_drawn: begun.is_some(),
        });
    }

    /// Begin a frame with a key, at the pixel in the middle of the crosshair.
    pub(super) fn set_corner(&mut self, grid: &Grid) {
        self.step(Point::default(), grid);
        self.start = self.point.map(|pixel| Start {
            pixel,
            pressed: None,
            is_drawn: true,
        });
    }

    /// Point at another pixel with a key.
    pub(super) fn jump(&mut self, pixel: Point<i32>, grid: &Grid) {
        self.point = Some(grid.clamp(pixel));
        self.rest = Some(self.hand);
    }

    /// Move the pixel, or the whole frame while it is being carried.
    pub(super) fn step(&mut self, by: Point<i32>, grid: &Grid) {
        if let Some((start, corner)) = self.carry.and_then(|_| self.start.zip(self.point)) {
            let carry = Carry {
                hand: grid.pixel(self.hand),
                start: start.pixel,
                corner,
            };

            self.shift(carry, by, grid);
            // The hand goes on from the new place.
            self.carry(grid);
        } else {
            let middle = point(grid.extent.width / 2, grid.extent.height / 2);

            self.point = Some(grid.clamp(self.point.unwrap_or(middle) + by));

            if let Some(start) = &mut self.start {
                start.is_drawn = true;
            }
        }

        self.rest = Some(self.hand);
    }

    /// Let the frame follow the hand as a whole from now on.
    pub(super) fn carry(&mut self, grid: &Grid) {
        self.carry = self.start.zip(self.point).map(|(start, corner)| Carry {
            hand: grid.pixel(self.hand),
            start: start.pixel,
            corner,
        });
    }

    /// Let the hand draw again.
    pub(super) fn put_down(&mut self, grid: &Grid) {
        // At an edge of the display the frame stops, but the hand goes on.
        // Then the corner waits for the next real movement instead of jumping.
        if self.carry.take().is_some() && self.point != Some(grid.pixel(self.hand)) {
            self.rest = Some(self.hand);
        }
    }

    /// Whether a corner is set, by the button or by a key.
    pub(super) const fn is_begun(&self) -> bool {
        self.start.is_some()
    }

    /// Whether the button is down.
    pub(super) fn is_pressed(&self) -> bool {
        self.start.is_some_and(|start| start.pressed.is_some())
    }

    pub(super) const fn is_carrying(&self) -> bool {
        self.carry.is_some()
    }

    /// Whether the last thing that moved the pixel was a key.
    pub(super) const fn is_led_by_keys(&self) -> bool {
        self.rest.is_some()
    }

    /// Give the frame up, whether it is finished or taken back.
    pub(super) fn let_go(&mut self) -> bool {
        self.carry = None;
        self.start.take().is_some()
    }

    /// Keep the frame open for the hand and the keys, although the button is up.
    ///
    /// A click that has drawn nothing is over.
    pub(super) fn keep(&mut self) {
        self.carry = None;
        self.start = self
            .start
            .filter(|start| start.is_drawn)
            .map(|start| Start {
                pressed: None,
                ..start
            });
    }

    /// Move both corners by the same distance, as far as the display allows.
    fn shift(&mut self, carry: Carry, by: Point<i32>, grid: &Grid) {
        let (low, high) = (
            carry.start.min(&carry.corner),
            carry.start.max(&carry.corner),
        );
        let by = point(
            by.x.clamp(-low.x, grid.extent.width - 1 - high.x),
            by.y.clamp(-low.y, grid.extent.height - 1 - high.y),
        );

        if let Some(start) = &mut self.start {
            start.pixel = carry.start + by;
        }

        self.point = Some(carry.corner + by);
    }
}
