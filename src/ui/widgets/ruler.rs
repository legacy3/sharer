//! The ruler of the bench.
//!
//! The band on its inner edge states where the capture is.
//! Orange is this computer, cyan is public, and neutral is only measured.
//! Every tick states a fact, so without a measured stretch there are none.

use std::ops::{Range, RangeInclusive};

use gpui_kit::{
    App, Axis, Bounds, ContentMask, Corners, FontWeight, Hsla, Pixels, ShapedLine, SharedString,
    Window, fill, point, px,
};

use super::paint::{self, Mark, hline, rect, shape, text, vline};
use crate::ui::{
    motion,
    number::{float, whole},
    theme::{Tokens, radius},
};

/// Thickness of a band.
const BAND: Pixels = px(3.);
/// Long enough to find, and too short to cross the numbers.
const MARKER: Pixels = px(12.);
const FLAG_HEIGHT: Pixels = px(18.);
const LABEL: Pixels = px(11.);
const LABEL_LINE: Pixels = px(14.);
/// Labels closer than this would touch each other.
const LEAST_LABEL_DISTANCE: f32 = 52.;
/// Ticks closer than this come from what rounding has left of an empty room.
const LEAST_TICK_DISTANCE: f32 = 0.01;
/// A label that is closer to a flag than this has gone.
const NEAREST: f32 = 4.;
/// Labels fade over this distance in front of a flag that moves towards them.
const CLEARANCE: f32 = 6.;

/// Distances between ticks in units, chosen so that labels never crowd.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Steps {
    minor: f32,
    /// A labeled tick follows after this many small ones.
    per_label: i32,
}

impl Steps {
    /// Pixels: labels at 1, 2, or 5 times a power of ten.
    pub(crate) fn pixels(unit: f32) -> Self {
        const LABELS: [f32; 10] = [
            10., 20., 50., 100., 200., 500., 1000., 2000., 5000., 10_000.,
        ];

        let label = LABELS
            .into_iter()
            .find(|label| label * unit >= LEAST_LABEL_DISTANCE)
            .unwrap_or(10_000.);
        let per_label = if label / 10. * unit >= 5. { 10 } else { 5 };

        Self {
            minor: label / float(per_label),
            per_label,
        }
    }

    /// Percent: a tick for every second one, a label for every twentieth.
    pub(crate) const fn percent() -> Self {
        Self {
            minor: 2.,
            per_label: 10,
        }
    }
}

/// A colored stretch on the inner edge.
#[derive(Clone, Debug)]
pub(crate) struct Band {
    pub range: Range<f32>,
    pub color: Hsla,
}

/// A label that ends at a point of the scale, such as the size.
#[derive(Clone, Debug)]
pub(crate) struct Flag {
    pub at: f32,
    pub text: SharedString,
    pub color: Hsla,
    pub ink: Hsla,
    /// Zero before it is set, one when it stands.
    pub presence: f32,
    /// Whether it moves, from zero to one.
    ///
    /// Beside one that stands, a label is there or not. A half visible one looks like a fault.
    pub motion: f32,
}

/// How positions on the scale become positions in the window.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scale {
    /// Window position of zero.
    pub origin: Pixels,
    /// Logical pixels per unit.
    pub unit: f32,
    pub steps: Steps,
    pub label: fn(f32) -> SharedString,
}

impl Scale {
    fn at(&self, value: f32) -> Pixels {
        self.origin + px(value * self.unit)
    }
}

/// One ruler for one frame.
#[derive(Debug)]
pub(crate) struct Ruler {
    pub axis: Axis,
    pub bounds: Bounds<Pixels>,
    pub scale: Scale,
    /// The measured stretch. Ticks outside of it recede and carry no labels.
    pub extent: Range<f32>,
    /// Zero while nothing is measured, one when ticks and labels are fully there.
    pub presence: f32,
    pub bands: Vec<Band>,
    pub flags: Vec<Flag>,
    /// Position of the pointer on this axis.
    pub marker: Option<Pixels>,
}

struct PlacedFlag {
    line: ShapedLine,
    area: Bounds<Pixels>,
    color: Hsla,
    presence: f32,
    motion: f32,
}

impl PlacedFlag {
    /// How much it takes away from a label, from zero to one.
    fn cover(&self, label: Bounds<Pixels>) -> f32 {
        self.presence * cover(gap(self.area, label), self.motion)
    }
}

impl Ruler {
    /// Paint the ruler into its bounds.
    pub(crate) fn paint(&self, t: &Tokens, window: &mut Window, cx: &mut App) {
        let mask = Some(ContentMask {
            bounds: self.bounds,
        });

        window.with_content_mask(mask, |window| {
            window.paint_quad(fill(self.bounds, t.chassis));
            self.paint_edge(t, window);

            let flags = self.placed_flags(window);

            if self.presence > 0. {
                self.paint_ticks(&flags, t, window, cx);
            }

            self.paint_bands(window);
            self.paint_marker(t, window);
            self.paint_flags(&flags, window, cx);
        });
    }

    const fn is_horizontal(&self) -> bool {
        matches!(self.axis, Axis::Horizontal)
    }

    /// The edge towards the capture, where the ticks stand.
    fn inner(&self) -> Pixels {
        if self.is_horizontal() {
            self.bounds.bottom()
        } else {
            self.bounds.right()
        }
    }

    fn span(&self) -> Range<Pixels> {
        if self.is_horizontal() {
            self.bounds.left()..self.bounds.right()
        } else {
            self.bounds.top()..self.bounds.bottom()
        }
    }

    fn paint_edge(&self, t: &Tokens, window: &mut Window) {
        let (bounds, inner) = (self.bounds, self.inner() - px(1.));

        if self.is_horizontal() {
            hline(bounds.left(), inner, bounds.size.width, t.hairline, window);
        } else {
            vline(inner, bounds.top(), bounds.size.height, t.hairline, window);
        }
    }

    fn placed_flags(&self, window: &Window) -> Vec<PlacedFlag> {
        let (bounds, inner) = (self.bounds, self.inner());

        self.flags
            .iter()
            .map(|flag| {
                let mark = Mark {
                    size: LABEL,
                    weight: FontWeight::SEMIBOLD,
                    color: flag.ink.opacity(flag.presence),
                };
                let line = shape(flag.text.clone(), mark, window);
                let width = (line.width() + px(10.)).min(bounds.size.width);
                let end = window.pixel_snap(self.scale.at(flag.at));
                // It hangs back from its end, but never in front of zero.
                let start = window
                    .pixel_snap(self.scale.at(self.extent.start))
                    .max(self.span().start);
                // It rises onto the band while it is set.
                let rise = px(4. * (1. - flag.presence));

                let area = if self.is_horizontal() {
                    let x = (end - width).max(start);

                    rect(x, inner - FLAG_HEIGHT + rise, width, FLAG_HEIGHT)
                } else {
                    let y = (end - FLAG_HEIGHT).max(start);

                    rect(inner - width + rise, y, width, FLAG_HEIGHT)
                };

                PlacedFlag {
                    line,
                    area,
                    color: flag.color.opacity(flag.presence),
                    presence: flag.presence,
                    motion: flag.motion,
                }
            })
            .collect()
    }

    /// The small steps of the scale that lie on the ruler, counted from its zero.
    ///
    /// There are none if the window has no room for the picture, because all would be in one place.
    fn steps(&self) -> RangeInclusive<i32> {
        let span = self.span();
        let distance = self.scale.unit * self.scale.steps.minor;

        if !distance.is_finite() || distance < LEAST_TICK_DISTANCE {
            return RangeInclusive::new(0, -1);
        }

        let step_at = |position: Pixels| (position - self.scale.origin) / px(1.) / distance;

        whole(step_at(span.start).floor())..=whole(step_at(span.end).ceil())
    }

    fn paint_ticks(&self, flags: &[PlacedFlag], t: &Tokens, window: &mut Window, cx: &mut App) {
        let Steps { minor, per_label } = self.scale.steps;
        let measured = motion::mix(t.tick_outside, t.tick, self.presence);
        let outside = t.tick_outside.opacity(self.presence);

        for step in self.steps() {
            let value = float(step) * minor;
            let position = window.pixel_snap(self.scale.at(value));
            let is_labeled = step % per_label == 0;
            let is_inside = value >= self.extent.start - 0.01 && value <= self.extent.end + 0.01;

            let length = if is_labeled {
                px(10.)
            } else if per_label % 2 == 0 && step % (per_label / 2) == 0 {
                px(7.)
            } else {
                px(4.)
            };
            let color = if is_inside { measured } else { outside };
            let foot = self.inner() - length - px(1.);

            if self.is_horizontal() {
                vline(position, foot, length, color, window);
            } else {
                hline(foot, position, length, color, window);
            }

            if is_labeled && is_inside && self.presence > 0.02 {
                self.paint_label(value, position, flags, t, window, cx);
            }
        }
    }

    fn paint_bands(&self, window: &mut Window) {
        let (span, inner) = (self.span(), self.inner());

        for band in &self.bands {
            let from = window
                .pixel_snap(self.scale.at(band.range.start))
                .max(span.start);
            let to = window
                .pixel_snap(self.scale.at(band.range.end))
                .min(span.end);

            if to <= from {
                continue;
            }

            let area = if self.is_horizontal() {
                rect(from, inner - BAND, to - from, BAND)
            } else {
                rect(inner - BAND, from, BAND, to - from)
            };

            window.paint_quad(fill(area, band.color));
        }
    }

    fn paint_flags(&self, flags: &[PlacedFlag], window: &mut Window, cx: &mut App) {
        for flag in flags {
            let mut corners = Corners::all(radius::FLAG);

            corners.bottom_right = px(0.);

            // The side that touches the bench stays square.
            if self.is_horizontal() {
                corners.bottom_left = px(0.);
            } else {
                corners.top_right = px(0.);
            }

            paint::rounded(flag.area, corners, flag.color, window);

            let x = flag.area.center().x - flag.line.width() / 2.;
            let origin = point(x, flag.area.top() + px(1.));

            text(&flag.line, origin, px(16.), window, cx);
        }
    }

    fn paint_marker(&self, t: &Tokens, window: &mut Window) {
        let Some(marker) = self.marker else {
            return;
        };
        let start = self.inner() - MARKER;

        if self.is_horizontal() {
            vline(marker, start, MARKER, t.ink, window);
        } else {
            hline(start, marker, MARKER, t.ink, window);
        }
    }

    fn paint_label(
        &self,
        value: f32,
        position: Pixels,
        flags: &[PlacedFlag],
        t: &Tokens,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mark = |presence: f32| Mark {
            size: LABEL,
            weight: FontWeight::NORMAL,
            color: t.ink_2.opacity(presence),
        };
        let words = (self.scale.label)(value);
        let line = shape(words.clone(), mark(1.), window);
        let origin = if self.is_horizontal() {
            point(
                position + px(0.5) - line.width() / 2.,
                self.bounds.top() + px(4.),
            )
        } else {
            point(self.inner() - px(14.) - line.width(), position - px(6.5))
        };
        let area = rect(origin.x, origin.y, line.width(), LABEL_LINE);

        if !area.is_contained_within(&self.bounds) {
            return;
        }

        let covered = flags.iter().map(|flag| flag.cover(area)).fold(0., f32::max);
        let presence = self.presence * (1. - covered);

        if presence > 0.02 {
            let line = shape(words, mark(presence), window);

            text(&line, origin, LABEL_LINE, window, cx);
        }
    }
}

/// How much a flag takes away from a label, from zero to one.
fn cover(gap: f32, motion: f32) -> f32 {
    let fade = CLEARANCE * motion;
    let start = NEAREST + (CLEARANCE - fade) / 2.;

    1. - ((gap - start) / fade.max(f32::EPSILON)).clamp(0., 1.)
}

/// How far two rectangles are apart, in logical pixels.
fn gap(one: Bounds<Pixels>, other: Bounds<Pixels>) -> f32 {
    let across = (one.left() - other.right()).max(other.left() - one.right());
    let down = (one.top() - other.bottom()).max(other.top() - one.bottom());

    (across.max(px(0.)) / px(1.)).hypot(down.max(px(0.)) / px(1.))
}

/// Labels of a scale in pixels.
pub(crate) fn pixel_label(value: f32) -> SharedString {
    whole(value).to_string().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_keep_their_distance_at_every_scale() {
        for unit in [0.1, 0.25, 0.37, 0.5, 0.73, 1., 2., 4.] {
            let steps = Steps::pixels(unit);
            let distance = steps.minor * float(steps.per_label) * unit;

            assert!(distance >= LEAST_LABEL_DISTANCE, "{unit}: {distance}");
        }
    }

    /// A tiling window manager can leave nothing for the picture that is measured.
    #[test]
    fn a_ruler_that_measures_nothing_has_no_ticks() {
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let steps = |unit: f32, steps: Steps| {
                let ruler = Ruler {
                    axis,
                    bounds: rect(px(0.), px(0.), px(500.), px(500.)),
                    scale: Scale {
                        origin: px(100.),
                        unit,
                        steps,
                        label: pixel_label,
                    },
                    extent: 0.0..300.,
                    presence: 1.,
                    bands: Vec::new(),
                    flags: Vec::new(),
                    marker: None,
                };

                ruler.steps()
            };

            // Rounding can leave a little of an empty room, and the ticks would hardly ever end.
            for unit in [0., -0., 1e-7, -1., f32::NAN, f32::INFINITY] {
                assert_eq!(steps(unit, Steps::pixels(unit)).count(), 0, "{unit}");
                assert_eq!(steps(unit, Steps::percent()).count(), 0, "{unit}");
            }

            // A tick after every ten pixels, also in front of zero.
            assert_eq!(steps(1., Steps::pixels(1.)), -10..=40);
            assert_eq!(steps(4., Steps::percent()), -13..=50);
        }
    }

    #[test]
    fn a_label_beside_a_flag_that_stands_is_never_half_visible() {
        let mut gaps = (0..120_u16).map(|tenth| f32::from(tenth) / 10.);

        assert!(gaps.clone().all(|gap| [0., 1.].contains(&cover(gap, 0.))));
        assert!([0., 1.].contains(&cover(NEAREST + CLEARANCE / 2., 0.)));
        assert!(gaps.any(|gap| (0.4..0.6).contains(&cover(gap, 1.))));

        for motion in [0., 0.5, 1.] {
            assert!((cover(0., motion) - 1.).abs() < f32::EPSILON);
            assert!(cover(12., motion).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn the_gap_between_rectangles_is_zero_where_they_touch() {
        let area = |x: f32, y: f32| rect(px(x), px(y), px(10.), px(10.));

        assert!(gap(area(0., 0.), area(5., 5.)).abs() < f32::EPSILON);
        assert!((gap(area(0., 0.), area(13., 14.)) - 5.).abs() < 0.001);
    }
}
