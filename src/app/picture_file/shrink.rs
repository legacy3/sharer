//! Making large pictures smaller, line by line and on several threads.
//!
//! `image` first turns every pixel that its result depends on into four floats.
//! For a 4K display that takes 84 MiB, and it uses only one thread.

use std::thread;

use image::RgbaImage;
use num_traits::ToPrimitive as _;

const CHANNELS: usize = 4;

/// What one pixel of a short line takes from a long one.
struct Share {
    /// The first pixel of the long line that has a weight.
    first: usize,
    weights: Vec<f32>,
}

/// Make a picture smaller. Thin lines survive that at any size.
///
/// The filter is Catmull-Rom, which reaches further the smaller the result is.
pub(super) fn shrink(picture: &RgbaImage, (width, height): (u32, u32)) -> RgbaImage {
    const MOST_THREADS: usize = 8;

    let columns = shares(picture.width(), width);
    let lines = shares(picture.height(), height);
    let threads =
        thread::available_parallelism().map_or(1, |threads| threads.get().min(MOST_THREADS));
    let band = lines.len().div_ceil(threads).max(1);
    let mut small = RgbaImage::new(width, height);

    thread::scope(|scope| {
        for (small, lines) in small
            .chunks_mut(band * columns.len() * CHANNELS)
            .zip(lines.chunks(band))
        {
            let columns = &columns;
            let blend = vec![0.0; picture.width() as usize * CHANNELS];

            scope.spawn(move || draw(picture, small, lines, columns, blend));
        }
    });

    small
}

/// Draw some lines of the small picture. `blend` has room for a line of the large one.
fn draw(
    picture: &RgbaImage,
    small: &mut [u8],
    lines: &[Share],
    columns: &[Share],
    mut blend: Vec<f32>,
) {
    let stride = blend.len();

    for (small, line) in small.chunks_mut(columns.len() * CHANNELS).zip(lines) {
        let sources = picture.as_raw()[line.first * stride..].chunks_exact(stride);

        blend.fill(0.0);

        for (source, weight) in sources.zip(&line.weights) {
            for (sum, channel) in blend.iter_mut().zip(source) {
                *sum += weight * f32::from(*channel);
            }
        }

        let blend = blend.as_chunks::<CHANNELS>().0;

        for (pixel, column) in small.as_chunks_mut::<CHANNELS>().0.iter_mut().zip(columns) {
            let mut color = [0.5; CHANNELS];

            for (source, weight) in blend[column.first..].iter().zip(&column.weights) {
                for (sum, channel) in color.iter_mut().zip(source) {
                    *sum += weight * channel;
                }
            }

            *pixel = color.map(|channel| channel.clamp(0.0, 255.0).to_u8().unwrap_or_default());
        }
    }
}

/// Divide a line of `from` pixels among `to` pixels.
fn shares(from: u32, to: u32) -> Vec<Share> {
    let ratio = f64::from(from) / f64::from(to);

    (0..to)
        .map(|pixel| {
            let center = (f64::from(pixel) + 0.5) * ratio;
            let first = (center - REACH * ratio).to_u32().unwrap_or_default();
            let last = (center + REACH * ratio).ceil().to_u32().unwrap_or(from);
            let weights = (first..last.min(from))
                .map(|source| weight((f64::from(source) + 0.5 - center) / ratio))
                .collect::<Vec<_>>();
            let sum = weights.iter().sum::<f64>();

            Share {
                first: first as usize,
                weights: weights
                    .into_iter()
                    .filter_map(|weight| (weight / sum).to_f32())
                    .collect(),
            }
        })
        .collect()
}

/// How far the filter reaches, in pixels of the small picture.
const REACH: f64 = 2.0;

/// The filter of Catmull and Rom.
fn weight(distance: f64) -> f64 {
    let distance = distance.abs();

    if distance < 1.0 {
        (1.5 * distance - 2.5) * distance * distance + 1.0
    } else if distance < REACH {
        ((2.5 - 0.5 * distance) * distance - 4.0) * distance + 2.0
    } else {
        0.0
    }
}
