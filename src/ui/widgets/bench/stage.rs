//! Paints one frame of the bench.

use gpui_kit::{
    AnyElement, App, Axis, Bounds, ContentMask, Hsla, IntoElement, Pixels, Point, Size, Window,
    fill, point, px, size,
};

use super::displays::{Arrangement, Sketch};
use crate::{
    app::picture_file::Picture,
    ui::{
        motion::{self, Flown},
        number::{float, percent, percentage, whole},
        theme::{Palette as _, Tokens, layout},
        widgets::{
            crosshair::{crosshair, device_pixel},
            loupe::{self, Loupe, Measures, Reading},
            paint::{crop_marks, frame, hline, rect, vline},
            pose::Pose,
            ruler::{Band, Flag, Ruler, Scale, Steps, pixel_label},
        },
    },
};

/// Air around the exhibit.
const MARGIN: Pixels = px(24.);
/// Size of the frame around something without a picture.
const FRAME: Size<Pixels> = Size {
    width: px(420.),
    height: px(260.),
};
/// Two flags closer than this would cover each other.
const FLAG_ROOM: f32 = 74.;
/// Share of the measuring after which the extents have their full length.
const EXTENTS_END: f32 = 0.72;
/// How much of the bench covers the still of a recorded region.
const DIMMED: f32 = 0.45;

/// State of all animations at one moment.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    /// How far the picture has come while it is not on the bench yet.
    pub flown: Option<Flown>,
    /// The rulers take the measure: first the extents grow, then the flags settle.
    pub measured: f32,
    /// The share of the width that is public. It grows with the upload.
    pub shared: f32,
    /// The share that was reported last. `shared` is on its way there.
    pub reported: f32,
    /// Changes the shared part to the color of a failure.
    pub failed: f32,
    /// The upload has not reached the end of the ruler yet.
    pub is_sending: bool,
    /// Everything was sent, and the host has answered with a link.
    pub is_public: bool,
    /// How much of the ruler beside the exhibit shows that already.
    pub arrived: f32,
    pub sketch: Option<Sketch>,
    pub pointer: Option<Point<Pixels>>,
    /// The picture steps back, because the region behind it goes on.
    pub dimmed: f32,
    /// How visible the button is that plays the file.
    pub playable: f32,
    pub rulers: Rulers,
}

/// How far each ruler has come out. One that states nothing leaves its room to the bench.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rulers {
    pub top: f32,
    pub left: f32,
}

impl Frame {
    fn extents(&self) -> f32 {
        (self.measured / EXTENTS_END).clamp(0., 1.)
    }

    fn flags(&self) -> f32 {
        ((self.measured - EXTENTS_END) / (1. - EXTENTS_END)).clamp(0., 1.)
    }

    fn shows_progress(&self) -> bool {
        self.is_sending || self.failed > 0. && self.shared > 0.
    }

    /// Whether it matters how far the upload is.
    ///
    /// After a failure with everything sent, the width of the picture says more than 100%.
    fn has_head(&self) -> bool {
        self.shows_progress() && (self.is_sending || percent(self.reported) < 100)
    }
}

/// What the stage draws itself. Words and files are elements that stand on it.
pub(super) enum Content {
    Nothing,
    Idle(Option<Arrangement>),
    Live,
    /// A region of this size that is being recorded, while nothing shows it.
    Recording(Option<(u32, u32)>),
    File,
    Picture {
        picture: Picture,
        /// Filled while the loupe is open.
        loupe: Option<Reading>,
        /// The pixel that keys have chosen for the loupe.
        aimed: Option<Point<i32>>,
        /// Whether its size is the size of the file.
        is_exact: bool,
    },
}

/// The parts of the bench.
#[derive(Clone, Copy, Debug)]
pub(super) struct Areas {
    corner: Bounds<Pixels>,
    top: Bounds<Pixels>,
    left: Bounds<Pixels>,
    /// What the rulers leave free.
    middle: Bounds<Pixels>,
}

impl Areas {
    /// The middle without its margin.
    pub(super) fn inner(&self) -> Bounds<Pixels> {
        self.middle.dilate(-MARGIN)
    }
}

/// Divide the bench between the rulers and what they measure.
///
/// A ruler that is not all out hangs over the edge of the bench, which cuts it off.
pub(super) fn areas(bounds: Bounds<Pixels>, rulers: Rulers) -> Areas {
    let (wide, high) = (layout::RULER_LEFT, layout::RULER_TOP);
    let (x, y) = (
        bounds.left() + (wide * rulers.left).round(),
        bounds.top() + (high * rulers.top).round(),
    );
    let width = (bounds.right() - x).max(px(0.));
    let height = (bounds.bottom() - y).max(px(0.));

    Areas {
        corner: rect(x - wide, y - high, wide, high),
        top: rect(x, y - high, width, high),
        left: rect(x - wide, y, wide, height),
        middle: rect(x, y, width, height),
    }
}

/// What the rulers state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Measure {
    Nothing,
    /// The size of the picture, or of the display.
    Pixels,
    /// How much of something without a picture was sent.
    Percent,
}

/// The bench of one frame with its places worked out.
pub(super) struct Stage {
    frame: Frame,
    areas: Areas,
    content: Content,
    /// Elements that stand on the stage, already laid out.
    pub overlays: Vec<AnyElement>,
    /// Where the exhibit lies.
    place: Bounds<Pixels>,
    /// Size of the exhibit in pixels.
    natural: Size<f32>,
    unit: f32,
    measure: Measure,
}

impl Stage {
    pub(super) fn new(areas: Areas, frame: Frame, content: Content, window: &Window) -> Self {
        let room = areas.inner();
        let middle = |extent: Size<Pixels>| {
            let origin = point(
                room.center().x - extent.width / 2.,
                room.center().y - extent.height / 2.,
            );

            Bounds::new(window.pixel_snap_point(origin), extent)
        };
        let frame_size = FRAME.min(&room.size);
        let (place, natural, measure) = match &content {
            Content::Nothing | Content::Recording(None) => {
                (middle(frame_size), None, Measure::Nothing)
            }

            Content::File | Content::Live => {
                let measure = if frame.shows_progress() {
                    Measure::Percent
                } else {
                    Measure::Nothing
                };

                (middle(frame_size), None, measure)
            }

            Content::Recording(Some(extent)) => {
                let natural = in_pixels(*extent);
                let place = picture_place(natural, room, false, window);

                (place, Some(natural), Measure::Pixels)
            }

            Content::Idle(arrangement) => arrangement.as_ref().map_or_else(
                || (middle(frame_size), None, Measure::Nothing),
                |arrangement| {
                    let measure = if arrangement.pixels.is_some() {
                        Measure::Pixels
                    } else {
                        Measure::Nothing
                    };

                    (arrangement.in_use, arrangement.pixels, measure)
                },
            ),

            Content::Picture {
                picture,
                loupe,
                is_exact,
                ..
            } => {
                let natural = in_pixels(picture.natural);
                let place = picture_place(natural, room, loupe.is_some(), window);
                let measure = if *is_exact {
                    Measure::Pixels
                } else {
                    Measure::Nothing
                };

                (place, Some(natural), measure)
            }
        };
        let natural = natural.unwrap_or_else(|| place.size.map(|length| length / px(1.)));
        let unit = place.size.width / px(1.) / natural.width.max(1.);

        Self {
            frame,
            areas,
            content,
            overlays: Vec::new(),
            place,
            natural,
            unit,
            measure,
        }
    }

    /// Put an element into the middle of `room`.
    pub(super) fn stand(
        &mut self,
        element: impl IntoElement,
        room: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut element = element.into_any_element();
        let extent = super::measure(&mut element, room, window, cx);
        let origin = point(
            room.center().x - extent.width / 2.,
            room.center().y - extent.height / 2.,
        );

        element.prepaint_at(window.pixel_snap_point(origin), window, cx);
        self.overlays.push(element);
    }

    /// Where the pointer can touch the picture.
    pub(super) fn picture_area(&self) -> Bounds<Pixels> {
        if matches!(self.content, Content::Picture { .. }) {
            self.place
        } else {
            Bounds::default()
        }
    }

    pub(super) fn paint(mut self, window: &mut Window, cx: &mut App) {
        let t = cx.tk();

        // Nothing lies below the rulers, so that a bench can fade in over another one.
        window.paint_quad(fill(self.areas.middle, t.bench));
        window.paint_quad(fill(self.areas.corner, t.chassis));
        self.across(&t).paint(&t, window, cx);
        self.down(&t).paint(&t, window, cx);

        let mask = Some(ContentMask {
            bounds: self.areas.middle,
        });

        window.with_content_mask(mask, |window| {
            self.paint_extension_lines(&t, window);
            self.paint_content(&t, window, cx);

            for overlay in &mut self.overlays {
                overlay.paint(window, cx);
            }
        });
    }

    fn paint_content(&self, t: &Tokens, window: &mut Window, cx: &mut App) {
        match &self.content {
            Content::Nothing | Content::File => {}

            Content::Live => {
                let color = if self.frame.is_sending {
                    t.public_fill
                } else {
                    t.local_fill
                };

                crop_marks(self.place, color, window);
            }

            Content::Recording(_) => crop_marks(self.place, t.local_fill, window),

            Content::Idle(None) => crop_marks(self.place, t.bench_line, window),

            Content::Idle(Some(arrangement)) => {
                arrangement.paint(self.frame.sketch, t, window, cx);
            }

            Content::Picture {
                picture,
                loupe,
                aimed,
                ..
            } => {
                if self.frame.flown.is_some() {
                    // It flies above the window. Its place says that it is expected.
                    crop_marks(self.place, self.meaning(t), window);
                } else {
                    self.paint_picture(picture, t, window, cx);

                    if let Some(pixel) = aimed {
                        self.paint_aim(*pixel, picture, window);
                    }
                }

                if let Some(reading) = loupe {
                    let area = dock(self.areas.middle, window);
                    let loupe = Loupe {
                        picture: picture.for_width(f32::MAX),
                        extent: extent(picture),
                        reading,
                    };

                    loupe.paint(area, t, window, cx);
                }
            }
        }
    }

    /// Color of the part that has left, on its way to a failure.
    fn sent_color(&self, t: &Tokens) -> Hsla {
        motion::mix(t.public_fill, t.danger_fill, self.frame.failed)
    }

    /// Color of what the exhibit is as a whole.
    ///
    /// It changes at once. Between the colors of two places lies one that means nothing.
    fn meaning(&self, t: &Tokens) -> Hsla {
        if matches!(self.content, Content::Idle(_)) {
            t.neutral_fill
        } else if self.frame.is_public {
            t.public_fill
        } else {
            t.local_fill
        }
    }

    /// What an extent of this length is measured with. The public place grows over the other.
    fn extent_bands(&self, end: f32, t: &Tokens) -> Vec<Band> {
        let whole = |color| Band {
            range: 0.0..end,
            color,
        };

        if matches!(self.content, Content::Idle(_)) {
            return vec![whole(t.neutral_fill)];
        }

        vec![
            whole(t.local_fill),
            Band {
                range: 0.0..end * self.frame.arrived,
                color: t.public_fill,
            },
        ]
    }

    fn size_flag(&self, at: f32, t: &Tokens) -> Flag {
        Flag {
            at,
            text: pixel_label(at),
            color: self.meaning(t),
            ink: if matches!(self.content, Content::Idle(_)) {
                t.on_neutral
            } else {
                t.on_fill
            },
            presence: self.frame.flags(),
            // It is only set where the extents have ended.
            motion: 0.,
        }
    }

    fn progress_flag(&self, at: f32, t: &Tokens) -> Flag {
        Flag {
            at,
            text: percentage(self.frame.reported).into(),
            color: self.sent_color(t),
            ink: motion::mix(t.on_fill, t.on_danger, self.frame.failed),
            presence: 1.,
            // A failed upload stays where it has stopped.
            motion: 1. - self.frame.failed,
        }
    }

    fn is_measuring(&self) -> bool {
        self.measure == Measure::Pixels
    }

    /// Where the rulers are marked: at the pixel of the keys, or else the pointer.
    fn marker(&self) -> Option<Point<Pixels>> {
        let Content::Picture { picture, aimed, .. } = &self.content else {
            return None;
        };

        aimed.map_or_else(
            || {
                self.frame
                    .pointer
                    .filter(|pointer| self.areas.middle.contains(pointer))
            },
            |pixel| Some(self.area_of(pixel, picture).center()),
        )
    }

    fn area_of(&self, pixel: Point<i32>, picture: &Picture) -> Bounds<Pixels> {
        loupe::area_of(Bounds::new(pixel, size(1, 1)), self.place, extent(picture))
    }

    /// The mouse has its own cursor, and only the keys need this.
    fn paint_aim(&self, pixel: Point<i32>, picture: &Picture, window: &mut Window) {
        let thinnest = device_pixel(window);
        let mut area = self.area_of(pixel, picture);

        area.origin = window.pixel_snap_point(area.origin);
        area.size = area.size.map(|length| length.max(thinnest));

        window.with_content_mask(Some(ContentMask { bounds: self.place }), |window| {
            crosshair(area, self.place, &[], 1., window);
        });
    }

    fn across(&self, t: &Tokens) -> Ruler {
        if self.measure == Measure::Percent {
            return self.percentage(t);
        }

        let width = self.natural.width;
        let end = width * self.frame.extents();
        let head = width * self.frame.shared.min(self.frame.extents());
        let has_head = self.frame.has_head();
        let mut flags = Vec::new();

        if self.is_measuring() {
            let is_crowded = has_head && (width - head) * self.unit < FLAG_ROOM;

            // The size gives way when the head of the upload comes close.
            if !is_crowded {
                flags.push(self.size_flag(end, t));
            }

            if has_head {
                flags.push(self.progress_flag(head, t));
            }
        }

        Ruler {
            axis: Axis::Horizontal,
            bounds: self.areas.top,
            scale: self.pixel_scale(self.place.left()),
            extent: 0.0..width,
            presence: self.presence(),
            bands: vec![
                Band {
                    range: 0.0..end,
                    color: self.meaning(t),
                },
                Band {
                    range: 0.0..head,
                    color: self.sent_color(t),
                },
            ],
            flags,
            marker: self.marker().map(|marker| marker.x),
        }
    }

    /// Progress of something that has no picture, so there is no width to state.
    fn percentage(&self, t: &Tokens) -> Ruler {
        let sent = self.frame.shared * 100.;

        Ruler {
            axis: Axis::Horizontal,
            bounds: self.areas.top,
            scale: Scale {
                origin: self.place.left(),
                unit: self.place.size.width / px(100.),
                steps: Steps::percent(),
                label: pixel_label,
            },
            extent: 0.0..100.,
            presence: 1.,
            bands: vec![Band {
                range: 0.0..sent,
                color: self.sent_color(t),
            }],
            flags: vec![self.progress_flag(sent, t)],
            marker: None,
        }
    }

    fn down(&self, t: &Tokens) -> Ruler {
        let height = self.natural.height;
        let end = height * self.frame.extents();
        let flag = self.is_measuring().then(|| self.size_flag(end, t));

        Ruler {
            axis: Axis::Vertical,
            bounds: self.areas.left,
            scale: self.pixel_scale(self.place.top()),
            extent: 0.0..height,
            presence: self.presence(),
            bands: self.extent_bands(end, t),
            flags: flag.into_iter().collect(),
            marker: self.marker().map(|marker| marker.y),
        }
    }

    fn presence(&self) -> f32 {
        if self.is_measuring() { 1. } else { 0. }
    }

    fn pixel_scale(&self, origin: Pixels) -> Scale {
        Scale {
            origin,
            unit: self.unit,
            steps: Steps::pixels(self.unit),
            label: pixel_label,
        }
    }

    /// Lines from the end of a band to the edge that it measures.
    fn paint_extension_lines(&self, t: &Tokens, window: &mut Window) {
        if !self.is_measuring() {
            return;
        }

        let extents = self.frame.extents();
        let color = self.meaning(t).opacity(0.8);
        let (place, area) = (self.place, self.areas.middle);
        let above = place.top() - area.top();
        let beside = place.left() - area.left();
        let right = place.left() + place.size.width * extents - px(1.);
        let bottom = place.top() + place.size.height * extents - px(1.);

        vline(place.left(), area.top(), above, color, window);
        vline(right, area.top(), above, color, window);
        hline(area.left(), place.top(), beside, color, window);
        hline(area.left(), bottom, beside, color, window);

        // The picture itself stays untouched, whatever happens to its upload.
        if self.frame.has_head() {
            let share = self.frame.shared.min(extents);
            let head = place.left() + place.size.width * share - px(1.);

            vline(head, area.top(), above, self.sent_color(t), window);
        }
    }

    /// The picture is there at once, as a sheet on the bench.
    fn paint_picture(&self, picture: &Picture, t: &Tokens, window: &mut Window, cx: &App) {
        Pose::bench(picture, self.place).paint_sheet(picture, 0., window, cx);

        let dimmed = self.frame.dimmed;

        if dimmed > 0. {
            let place = window.pixel_snap_bounds(self.place);

            window.paint_quad(fill(place, t.bench.opacity(DIMMED * dimmed)));
            frame(place, t.local_fill.opacity(dimmed), window);
        }
    }
}

fn in_pixels((width, height): (u32, u32)) -> Size<f32> {
    size(float(width), float(height))
}

/// One to one where it fits, otherwise the whole picture.
fn picture_place(
    natural: Size<f32>,
    room: Bounds<Pixels>,
    has_loupe: bool,
    window: &Window,
) -> Bounds<Pixels> {
    let mut room = room;

    if has_loupe {
        // The loupe stands beside the picture, never on it.
        room.size.width -= Measures::new(window.scale_factor()).size().width + MARGIN;
    }

    let fit = |room: Pixels, length: f32| room / px(length.max(1.));
    let unit = fit(room.size.width, natural.width)
        .min(fit(room.size.height, natural.height))
        .clamp(0.01, 1. / window.scale_factor());
    let shown = natural.map(|length| px((length * unit).max(1.)));
    let origin = point(
        room.center().x - shown.width / 2.,
        room.center().y - shown.height / 2.,
    );

    Bounds::new(window.pixel_snap_point(origin), shown)
}

/// The place of the loupe: the upper right corner of the bench.
fn dock(middle: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    let size = Measures::new(window.scale_factor()).size();
    let origin = point(middle.right() - MARGIN - size.width, middle.top() + MARGIN);

    Bounds::new(origin, size)
}

/// How many pixels a picture has.
pub(super) fn extent(picture: &Picture) -> Size<i32> {
    let (width, height) = picture.natural;

    size(whole(float(width)), whole(float(height)))
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use gpui_kit::{Empty, TestAppContext};

    use super::*;
    use crate::ui;

    /// A picture whose upload has got this far.
    fn drawn(change: impl Fn(&mut Frame), cx: &mut TestAppContext) -> (Stage, Tokens) {
        cx.update(ui::init);
        let window = cx.open_window(size(px(800.), px(600.)), |_, _| Empty);
        let rulers = Rulers { top: 1., left: 1. };
        let mut frame = Frame {
            flown: None,
            measured: 1.,
            shared: 1.,
            reported: 1.,
            failed: 0.,
            is_sending: false,
            is_public: false,
            arrived: 0.,
            sketch: None,
            pointer: None,
            dimmed: 0.,
            playable: 0.,
            rulers,
        };

        change(&mut frame);
        window
            .update(cx, |_, window, cx| {
                let content = Content::Picture {
                    picture: Picture::sample(320, 240),
                    loupe: None,
                    aimed: None,
                    is_exact: true,
                };
                let areas = areas(rect(px(0.), px(0.), px(800.), px(600.)), rulers);

                (Stage::new(areas, frame, content, window), cx.tk())
            })
            .unwrap()
    }

    #[gpui_kit::test]
    fn what_has_arrived_has_the_color_of_its_place_at_once(cx: &mut TestAppContext) {
        let (sending, t) = drawn(|frame| frame.is_sending = true, cx);
        let colors = |ruler: &Ruler| {
            ruler
                .flags
                .iter()
                .map(|flag| flag.color)
                .collect::<Vec<_>>()
        };

        assert_eq!(colors(&sending.across(&t)), [t.public_fill], "the head");
        assert_eq!(colors(&sending.down(&t)), [t.local_fill]);

        for arrived in [0., 0.5, 1.] {
            let (public, t) = drawn(
                |frame| {
                    frame.is_public = true;
                    frame.arrived = arrived;
                },
                cx,
            );
            let down = public.down(&t);
            let [whole, grown] = &down.bands[..] else {
                panic!("one place grows over the other");
            };

            assert_eq!(colors(&public.across(&t)), [t.public_fill]);
            assert_eq!(colors(&down), [t.public_fill]);
            assert_eq!(whole.color, t.local_fill);
            assert_eq!(
                (grown.color, grown.range.end),
                (t.public_fill, 240. * arrived)
            );
        }
    }
}
