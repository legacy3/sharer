//! Pictures of light that moves.

use std::time::Duration;

use image::RgbaImage;

use super::{Range, Rendition, Shoulder};
use crate::capture::Lines;

/// Draws a recording in which bright light comes and goes.
///
/// Every picture of it needs other room for the light above white.
/// If each got exactly that, the text beside a video would flicker.
/// So the room changes slowly, as an eye does, and faster for more light than for less.
#[derive(Debug)]
pub(in crate::capture) struct Iris {
    range: Range,
    rendition: Rendition,
    /// The room that the pictures get at the moment.
    given: Shoulder,
    /// The room that the last picture needed. Nothing before the first one.
    needed: Option<Shoulder>,
}

impl Iris {
    pub(in crate::capture) fn new(range: Range) -> Self {
        Self {
            range,
            rendition: Rendition::exact(range.white),
            given: Shoulder::NONE,
            needed: None,
        }
    }

    /// Draw the next picture, which is so much later than the last one.
    pub(in crate::capture) fn draw(&mut self, light: Lines<'_>, passed: Duration) -> RgbaImage {
        if let Some(needed) = self.needed {
            self.give(self.given.toward(needed, passed));

            let (picture, needed) = self.look(light);

            self.needed = Some(needed);

            return picture;
        }

        let (picture, needed) = self.look(light);

        self.needed = Some(needed);

        if needed == self.given {
            return picture;
        }

        // Nothing came before the first picture, so it gets its room at once.
        self.give(needed);

        self.look(light).0
    }

    /// Whether the same light would become the same picture again.
    pub(in crate::capture) fn is_settled(&self) -> bool {
        self.needed == Some(self.given)
    }

    fn give(&mut self, shoulder: Shoulder) {
        self.given = shoulder;
        self.rendition.bend(shoulder);
    }

    fn look(&self, light: Lines<'_>) -> (RgbaImage, Shoulder) {
        let (picture, tally) = self.rendition.draw(light);

        (
            picture,
            tally.shoulder(self.range).unwrap_or(Shoulder::NONE),
        )
    }
}

impl Shoulder {
    /// A step on the way to another shoulder. The first steps are the largest.
    fn toward(self, goal: Self, passed: Duration) -> Self {
        /// The seconds after which a third of the way is left.
        const OPENING: f32 = 0.15;
        const CLOSING: f32 = 0.8;
        /// So little is left that nobody sees the end of the way.
        const ALMOST: f32 = 0.005;

        let seconds = if goal.peak > self.peak || goal.knee < self.knee {
            OPENING
        } else {
            CLOSING
        };
        let step = 1.0 - (-passed.as_secs_f32() / seconds).exp();
        let knee = self.knee + (goal.knee - self.knee) * step;
        let share_of_white =
            self.share_of_white() + (goal.share_of_white() - self.share_of_white()) * step;

        if (goal.knee - knee).abs() < ALMOST
            && (goal.share_of_white() - share_of_white).abs() < ALMOST
        {
            goal
        } else {
            Self {
                knee,
                peak: knee + (1.0 - knee) / share_of_white,
            }
        }
    }

    /// The part of the room above the knee that ends at white.
    ///
    /// White changes evenly with it. It would jump at once if the peak took even steps.
    fn share_of_white(self) -> f32 {
        (1.0 - self.knee) / (self.peak - self.knee)
    }
}

#[cfg(test)]
mod tests;
