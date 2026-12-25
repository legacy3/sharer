//! Light as Windows composes it for an HDR display, and pictures of it.
//!
//! The numbers are linear half floats with the primaries of sRGB.
//! On an HDR display, 1.0 stands for 80 nits.
//! White, which is what ordinary windows are made of, can be anywhere above that.

use std::{panic::resume_unwind, thread};

use half::f16;
use image::RgbaImage;
#[cfg(any(windows, test))]
use image::{Rgb, RgbImage};
use num_traits::ToPrimitive as _;

use super::{CropBounds, Lines};

#[cfg(any(windows, test))]
mod iris;

#[cfg(windows)]
pub(super) use iris::Iris;

#[cfg(any(windows, test))]
const REFERENCE_NITS: f32 = 80.0;
/// White of a display whose level is unknown. BT.2408 recommends it.
#[cfg(any(windows, test))]
const USUAL_WHITE_NITS: f32 = 203.0;
#[cfg(any(windows, test))]
const BRIGHTEST_WHITE_NITS: f32 = 10_000.0;

/// Programs that draw in 10 bit round white up by less than one percent.
const ROUNDING: f32 = 1.01;
/// Half floats are more exact than this, so anything above it is brighter on purpose.
const HALF_FLOAT_ROUNDING: f32 = 1.001;
/// One of so many pixels may be brighter than what counts as the brightest light.
///
/// A game writes single sparks of thousands of nits that no display can show.
/// The rest of the picture would pay for them with its own brightness.
const PIXELS_PER_SPARK: usize = 10_000;
/// How many of the last bits do not matter when bright pixels are counted. Steps of 1.5 percent stay.
const COARSE_BITS: u32 = 4;
const STEPS: u16 = FIRST_ODD_BITS >> COARSE_BITS;
/// The faintest light that is not black, as a share of white.
///
/// An HDR file stores light as a factor of the picture beside it, and black has no factor.
/// This is a sixteenth of the darkest gray, so no color of an ordinary window is as faint.
const FAINTEST: f32 = 1.0 / 255.0 / 12.92 / 16.0;
/// From these bits on, a half float is infinite, negative, or no number.
const FIRST_ODD_BITS: u16 = 0x7c00;
const BYTES_PER_PIXEL: usize = 8;
/// Starting threads takes longer than drawing a picture that is smaller than this.
const SMALL_PICTURE: usize = 1 << 20;

/// What an HDR display can show. Both are in scRGB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Range {
    /// White of ordinary windows.
    pub(super) white: f32,
    /// The brightest light. Infinite if nobody knows it.
    pub(super) brightest: f32,
}

impl Range {
    /// A display of which only white is known.
    pub(super) const fn from_white(white: f32) -> Self {
        Self {
            white,
            brightest: f32::INFINITY,
        }
    }

    /// What Windows reports: white in thousandths of 80 nits, and the brightest light in nits.
    ///
    /// Not every display says how bright it gets. Some say nonsense, which is below white.
    #[cfg(any(windows, test))]
    pub(super) fn reported(white_level: Option<u32>, brightest_nits: f32) -> Self {
        let range = Self::from_white(white(white_level));
        let brightest = brightest_nits / REFERENCE_NITS;

        if brightest > range.white {
            Self { brightest, ..range }
        } else {
            range
        }
    }
}

/// The light of a rectangle, without gaps between the lines.
#[derive(Debug)]
pub(super) struct HalfFloats {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) bytes: Vec<u8>,
}

impl HalfFloats {
    /// Describe light by the red, green and blue of every pixel.
    pub(super) fn from_fn(width: u32, height: u32, light: impl Fn(u32, u32) -> [f32; 3]) -> Self {
        let bytes = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let [red, green, blue] = light(x, y);

                [red, green, blue, 1.0]
            })
            .flat_map(|channel| f16::from_f32(channel).to_le_bytes())
            .collect();

        Self {
            width,
            height,
            bytes,
        }
    }

    #[cfg(any(windows, test))]
    pub(super) fn new(width: u32, height: u32, bytes: Vec<u8>) -> anyhow::Result<Self> {
        anyhow::ensure!(
            bytes.len() == width as usize * height as usize * BYTES_PER_PIXEL,
            "the picture has another length than its size"
        );

        Ok(Self {
            width,
            height,
            bytes,
        })
    }

    pub(super) fn lines(&self) -> Lines<'_> {
        Lines {
            width: self.width,
            height: self.height,
            bytes: &self.bytes,
            stride: self.width as usize * BYTES_PER_PIXEL,
        }
    }

    /// Keep only a part, and give back the memory of the rest.
    pub(super) fn cut(&mut self, part: CropBounds) {
        let stride = self.width as usize * BYTES_PER_PIXEL;
        let row = part.width as usize * BYTES_PER_PIXEL;

        for line in 0..part.height as usize {
            let start = (part.y as usize + line) * stride + part.x as usize * BYTES_PER_PIXEL;

            self.bytes.copy_within(start..start + row, line * row);
        }

        self.bytes.truncate(row * part.height as usize);
        self.bytes.shrink_to_fit();
        self.width = part.width;
        self.height = part.height;
    }

    /// Turn the numbers into the ones of the encoder, where white is 1.0.
    ///
    /// An HDR file has no nits. Its light is a factor of the white of the display that shows it.
    /// So a window looks like the windows around it, however bright they are there.
    ///
    /// Black becomes the faintest light that is not black.
    /// A file has 256 steps for all factors between its picture and its light.
    /// The factor of black would take most of them.
    #[cfg(any(windows, test))]
    pub(super) fn prepare_for_encoder(&mut self, white: f32) {
        for pixel in self.bytes.as_chunks_mut::<BYTES_PER_PIXEL>().0 {
            for channel in pixel[..6].as_chunks_mut::<2>().0 {
                let light = value(lit(u16::from_le_bytes(*channel))) / white;

                *channel = f16::from_f32(light.max(FAINTEST)).to_le_bytes();
            }
        }
    }

    /// The smallest factor between a picture and its light, over all channels.
    ///
    /// The light has to be ready for the encoder, and the picture has the same size.
    #[cfg(any(windows, test))]
    pub(super) fn lowest_factor(&self, picture: &RgbImage) -> f32 {
        let known = std::array::from_fn::<_, 256, _>(|color| {
            to_linear(color.to_f32().unwrap_or_default() / 255.0)
        });
        let pixels = self.bytes.as_chunks::<BYTES_PER_PIXEL>().0;
        let mut lowest = 1.0_f32;

        for (light, Rgb(colors)) in pixels.iter().zip(picture.pixels()) {
            for (light, color) in light[..6].as_chunks::<2>().0.iter().zip(colors) {
                // Black has no factor.
                if *color > 0 {
                    let light = value(u16::from_le_bytes(*light));

                    lowest = lowest.min(light / known[usize::from(*color)]);
                }
            }
        }

        lowest
    }
}

/// How the light above white fits into a picture. Both are shares of white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shoulder {
    /// Up to here, colors are exact.
    pub(super) knee: f32,
    /// The brightest light that counts. The picture shows it as white.
    pub(super) peak: f32,
}

impl Shoulder {
    /// Colors stay exact for as long as only a little light needs room above them.
    const GENTLE_KNEE: f32 = 0.8;
    /// The lowest knee. Bright light gets a third of all colors, and white keeps the color 219.
    const LOW_KNEE: f32 = 0.35;

    /// Every color up to white is exact, and brighter light becomes white.
    pub(super) const NONE: Self = Self {
        knee: Self::GENTLE_KNEE,
        peak: 1.0,
    };
}

/// The light of a picture that is as bright as white or brighter.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tally {
    /// The bits of the brightest channel, also if it is darker than white.
    brightest: u16,
    pixels: usize,
    /// Pixels that are as bright as white and not brighter: paper.
    white: usize,
    /// Pixels above that. Their first bits say where they are counted.
    above: Vec<usize>,
}

impl Tally {
    fn new() -> Self {
        Self {
            brightest: 0,
            pixels: 0,
            white: 0,
            above: vec![0; usize::from(STEPS)],
        }
    }

    /// The brightest channel, however few pixels have it.
    pub(super) fn brightest(&self) -> f32 {
        value(self.brightest)
    }

    /// The room that a picture needs for the light above white. Nothing if there is none.
    ///
    /// The more of the picture is brighter than white, the more colors that light gets.
    /// A bright sky needs them to have clouds.
    /// A page of text beside it would only turn gray, so every white pixel speaks against it.
    pub(super) fn shoulder(&self, range: Range) -> Option<Shoulder> {
        /// The surplus of bright pixels where the knee begins to sink, and where it ends.
        const FEW: f32 = 0.05;
        const MANY: f32 = 0.5;

        let peak = self.peak()?.min(range.brightest) / range.white;
        let surplus = self.above.iter().sum::<usize>().saturating_sub(self.white);
        let share = surplus.to_f32()? / self.pixels.to_f32()?;
        let need = ((share - FEW) / (MANY - FEW)).clamp(0.0, 1.0);

        Some(Shoulder {
            knee: Shoulder::GENTLE_KNEE + (Shoulder::LOW_KNEE - Shoulder::GENTLE_KNEE) * need,
            peak: peak.max(1.0),
        })
    }

    fn add(&mut self, other: &Self) {
        self.brightest = self.brightest.max(other.brightest);
        self.pixels += other.pixels;
        self.white += other.white;

        for (sum, count) in self.above.iter_mut().zip(&other.above) {
            *sum += count;
        }
    }

    /// The brightest light that is more than a few sparks. Nothing if only sparks are above white.
    fn peak(&self) -> Option<f32> {
        let mut sparks = self.pixels / PIXELS_PER_SPARK;

        for step in (0..STEPS).rev() {
            let count = self.above[usize::from(step)];

            if count > sparks {
                let last = ((step + 1) << COARSE_BITS) - 1;

                return Some(value(self.brightest.min(last)));
            }

            sparks -= count;
        }

        None
    }
}

/// How light becomes the 8 bit colors of sRGB.
///
/// All channels of a bright pixel shrink by the same factor, which keeps the hue.
#[derive(Debug)]
pub(super) struct Rendition {
    white: f32,
    shoulder: Shoulder,
    /// How fast the shoulder flattens. Zero for light that needs none.
    bend: f32,
    /// The color of every half float.
    colors: Box<[u8]>,
    /// The last bits that need no more than a look at `colors`.
    last_exact: u16,
    /// The first and the last bits of white.
    paper: [u16; 2],
}

impl Rendition {
    /// Every color up to white is exact, and brighter light becomes white.
    pub(super) fn exact(white: f32) -> Self {
        Self::with_shoulder(white, Shoulder::NONE)
    }

    /// Only the brightest colors are compressed, so that highlights keep their shape.
    ///
    /// The less the light exceeds white, the less they change.
    pub(super) fn with_shoulder(white: f32, shoulder: Shoulder) -> Self {
        let paper = [white / ROUNDING, white * ROUNDING].map(last_up_to);
        let mut rendition = Self {
            white,
            shoulder,
            bend: 0.0,
            colors: colors(white),
            last_exact: 0,
            paper,
        };

        rendition.bend(shoulder);
        rendition
    }

    /// Make room for other light. White stays where it is.
    pub(super) fn bend(&mut self, shoulder: Shoulder) {
        let Shoulder { knee, peak } = shoulder;

        self.shoulder = shoulder;
        self.bend = 1.0 / (1.0 - knee) - 1.0 / (peak - knee);
        self.last_exact = if peak > 1.0 {
            last_up_to(self.white * knee)
        } else {
            self.paper[1]
        };
    }

    /// Draw the picture, and count the light that is not darker than white.
    pub(super) fn draw(&self, light: Lines<'_>) -> (RgbaImage, Tally) {
        const MOST_THREADS: usize = 8;

        let threads = if light.width as usize * (light.height as usize) < SMALL_PICTURE {
            1
        } else {
            thread::available_parallelism().map_or(1, |threads| threads.get().min(MOST_THREADS))
        };

        self.draw_on(threads, light)
    }

    fn draw_on(&self, threads: usize, light: Lines<'_>) -> (RgbaImage, Tally) {
        let mut picture = RgbaImage::new(light.width, light.height);
        let stride = light.stride.max(1);
        let row = (light.width as usize * 4).max(1);
        let lines = (light.height as usize).div_ceil(threads).max(1);
        let mut bands = light
            .bytes
            .chunks(stride * lines)
            .zip(picture.chunks_mut(row * lines))
            .map(|(light, picture)| light.chunks(stride).zip(picture.chunks_mut(row)));

        let tally = thread::scope(|scope| {
            // This thread takes the first band itself.
            let first = bands.next();
            let others = bands
                .map(|band| scope.spawn(move || self.draw_band(band)))
                .collect::<Vec<_>>();
            let mut tally = first.map_or_else(Tally::new, |band| self.draw_band(band));

            for other in others {
                match other.join() {
                    Ok(other) => tally.add(&other),
                    Err(panic) => resume_unwind(panic),
                }
            }

            tally
        });

        (picture, tally)
    }

    fn draw_band<'a>(&self, lines: impl Iterator<Item = (&'a [u8], &'a mut [u8])>) -> Tally {
        let mut tally = Tally::new();

        for (light, picture) in lines {
            self.draw_line(light, picture, &mut tally);
        }

        tally
    }

    /// Draw one line. What the light has beyond the end of the picture is only a gap.
    fn draw_line(&self, light: &[u8], picture: &mut [u8], tally: &mut Tally) {
        let light = light.as_chunks::<BYTES_PER_PIXEL>().0;
        let picture = picture.as_chunks_mut::<4>().0;
        let [below_white, last_white] = self.paper;

        tally.pixels += picture.len();

        for (&[r0, r1, g0, g1, b0, b1, _, _], pixel) in light.iter().zip(picture) {
            let channels =
                [[r0, r1], [g0, g1], [b0, b1]].map(|bytes| lit(u16::from_le_bytes(bytes)));
            // Bits of half floats have the order of the numbers.
            let largest = channels[0].max(channels[1]).max(channels[2]);
            let [red, green, blue] = if largest <= self.last_exact {
                channels.map(|bits| self.colors[usize::from(bits)])
            } else {
                self.compressed(channels, largest)
            };

            *pixel = [red, green, blue, u8::MAX];
            tally.brightest = tally.brightest.max(largest);

            if largest > last_white {
                tally.above[usize::from(largest >> COARSE_BITS)] += 1;
            } else {
                tally.white += usize::from(largest > below_white);
            }
        }
    }

    fn compressed(&self, channels: [u16; 3], largest: u16) -> [u8; 3] {
        let largest = value(largest);
        let scale = self.curve(largest / self.white) * self.white / largest;

        channels.map(|bits| {
            let bits = f16::from_f32(value(bits) * scale).to_bits();

            self.colors[usize::from(bits)]
        })
    }

    /// What a share of white becomes in the picture if it is above the knee.
    ///
    /// The curve leaves the knee with the slope of the exact colors and ends at the peak.
    fn curve(&self, light: f32) -> f32 {
        let Shoulder { knee, peak } = self.shoulder;
        let above = light.min(peak) - knee;

        knee + above / (1.0 + self.bend * above)
    }
}

/// Whether light needs an HDR file, because something is brighter than 80 nits.
///
/// Ordinary windows are brighter than that on most HDR displays.
/// If white is even darker than 80 nits, everything above it counts.
///
/// The channels alone decide, also those of a color outside of sRGB.
/// Its negative channels are cut off in every file, so it becomes the nearest color of sRGB.
pub(super) fn needs_hdr_file(brightest: f32, white: f32) -> bool {
    brightest > white.min(1.0) * HALF_FLOAT_ROUNDING
}

/// White in scRGB, for the level that Windows reports: thousandths of 80 nits.
#[cfg(any(windows, test))]
fn white(level: Option<u32>) -> f32 {
    level
        .filter(|level| *level > 0)
        .and_then(|level| level.to_f32())
        .map_or(USUAL_WHITE_NITS / REFERENCE_NITS, |level| {
            (level / 1000.0).min(BRIGHTEST_WHITE_NITS / REFERENCE_NITS)
        })
}

/// Black for everything that is no light: negative numbers, infinity, and what is no number.
const fn lit(bits: u16) -> u16 {
    if bits < FIRST_ODD_BITS { bits } else { 0 }
}

fn value(bits: u16) -> f32 {
    f16::from_bits(bits).to_f32()
}

/// The bits of the largest half float that is not above a limit.
fn last_up_to(limit: f32) -> u16 {
    let nearest = f16::from_f32(limit);

    if nearest.to_f32() > limit {
        nearest.to_bits() - 1
    } else {
        nearest.to_bits()
    }
}

fn colors(white: f32) -> Box<[u8]> {
    (0..FIRST_ODD_BITS)
        .map(|bits| {
            let light = (value(bits) / white).min(1.0);
            let color = (to_srgb(light) * 255.0).round().to_u8().unwrap_or_default();

            color.max(u8::from(light >= FAINTEST))
        })
        .collect()
}

fn to_srgb(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(any(windows, test))]
fn to_linear(color: f32) -> f32 {
    if color <= 0.040_45 {
        color / 12.92
    } else {
        ((color + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests;
