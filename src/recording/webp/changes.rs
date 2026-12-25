//! Which part of the screen is different from the frame before.

const PIXEL: usize = 4;
/// Pictures are encoded in blocks of this many pixels.
const BLOCK: u32 = 16;
/// How far the encoder smooths across the edge of a block.
const SMOOTHING: u32 = 4;

/// A rectangle of pixels in a frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Area {
    pub(super) left: u32,
    pub(super) top: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl Area {
    pub(super) const fn whole((width, height): (u32, u32)) -> Self {
        Self {
            left: 0,
            top: 0,
            width,
            height,
        }
    }
}

/// The part of a frame that has to be shown again, if any.
///
/// It consists of whole blocks.
/// The rest of a block still has traces of the pixels that have changed.
/// They would stay as a shadow around something that has moved.
pub(super) fn between(before: &[u8], after: &[u8], (width, height): (u32, u32)) -> Option<Area> {
    let stride = usize::try_from(width).ok()? * PIXEL;
    let mut rows = before
        .chunks_exact(stride)
        .zip(after.chunks_exact(stride))
        .zip(0..height)
        .filter(|((before, after), _)| before != after);
    let ((before_first, after_first), top) = rows.next()?;
    let (mut bottom, mut left, mut right) = (top, usize::MAX, 0);

    for ((before, after), row) in std::iter::once(((before_first, after_first), top)).chain(rows) {
        // Most rows differ no further out than the ones above, which comparing tells quickly.
        let outside = left.min(stride);

        if before[..outside] != after[..outside] {
            left = first_difference(before, after)? * PIXEL;
        }

        if before[right..] != after[right..] {
            right = (last_difference(before, after)? + 1) * PIXEL;
        }

        bottom = row;
    }

    let (left, right) = (
        u32::try_from(left / PIXEL).ok()?,
        u32::try_from(right / PIXEL).ok()?,
    );
    let (left, right) = whole_blocks(left, right, width);
    let (top, bottom) = whole_blocks(top, bottom + 1, height);

    Some(Area {
        left,
        top,
        width: right - left,
        height: bottom - top,
    })
}

fn first_difference(before: &[u8], after: &[u8]) -> Option<usize> {
    differences(before, after).position(|is_different| is_different)
}

fn last_difference(before: &[u8], after: &[u8]) -> Option<usize> {
    differences(before, after).rposition(|is_different| is_different)
}

/// Whether each pixel of a row is another one than before.
fn differences(
    before: &[u8],
    after: &[u8],
) -> impl DoubleEndedIterator<Item = bool> + ExactSizeIterator {
    let (before, after) = (before.as_chunks::<PIXEL>().0, after.as_chunks::<PIXEL>().0);

    before
        .iter()
        .zip(after)
        .map(|(before, after)| before != after)
}

/// Extend a range of pixels to the blocks that it reaches into.
fn whole_blocks(start: u32, end: u32, length: u32) -> (u32, u32) {
    (
        start.saturating_sub(SMOOTHING) / BLOCK * BLOCK,
        (end + SMOOTHING).next_multiple_of(BLOCK).min(length),
    )
}

#[cfg(test)]
mod tests {
    use super::{Area, between};

    const SIZE: (u32, u32) = (100, 70);

    fn frame(marks: &[(u32, u32)]) -> Vec<u8> {
        let mut pixels = vec![9; 100 * 70 * 4];

        for (x, y) in marks {
            pixels[usize::try_from((y * SIZE.0 + x) * 4 + 1).unwrap()] = 200;
        }

        pixels
    }

    #[test]
    fn only_what_changed_is_shown_again() {
        let area = |left, top, width, height| {
            Some(Area {
                left,
                top,
                width,
                height,
            })
        };

        for (marks, changed) in [
            (vec![], None),
            (vec![(40, 25)], area(32, 16, 16, 16)),
            // Two corners of a rectangle say where it is, in either order.
            (vec![(40, 25), (70, 57)], area(32, 16, 48, 48)),
            (vec![(70, 25), (40, 57)], area(32, 16, 48, 48)),
            // The encoder smooths across the edge of the block.
            (vec![(33, 25)], area(16, 16, 32, 16)),
            (vec![(45, 25)], area(32, 16, 32, 16)),
            // The last blocks end with the frame.
            (vec![(0, 0)], area(0, 0, 16, 16)),
            (vec![(99, 69)], area(80, 64, 20, 6)),
            (vec![(0, 0), (99, 69)], Some(Area::whole(SIZE))),
        ] {
            assert_eq!(
                between(&frame(&[]), &frame(&marks), SIZE),
                changed,
                "{marks:?}"
            );
            // What disappears has to be painted over in the same place.
            assert_eq!(
                between(&frame(&marks), &frame(&[]), SIZE),
                changed,
                "{marks:?}"
            );
        }
    }
}
