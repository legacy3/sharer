//! How long an animated WebP file plays. The decoder reads only its first frame.

use std::time::Duration;

/// Name and length of a chunk.
const HEADER: usize = 8;
/// Where a chunk has the time of its frame, after place and size.
const TIME: std::ops::Range<usize> = 12..15;

/// Add up the times of all frames, or nothing for a picture that stands still.
///
/// A file that ends too early plays as far as it goes.
pub(super) fn of_webp(bytes: &[u8]) -> Option<Duration> {
    let mut rest = bytes
        .strip_prefix(b"RIFF")
        .and_then(|bytes| bytes.get(4..)?.strip_prefix(b"WEBP"))?;
    let mut milliseconds = 0_u64;

    while let Some((header, body)) = rest.split_at_checked(HEADER) {
        let (name, length) = header.split_at(4);
        let length = little_endian(length);

        if name == b"ANMF"
            && let Some(time) = body.get(TIME)
        {
            milliseconds = milliseconds.saturating_add(little_endian(time));
        }

        // Every chunk is filled up to an even length.
        let Some(next) = usize::try_from(length.next_multiple_of(2))
            .ok()
            .and_then(|length| body.get(length..))
        else {
            break;
        };

        rest = next;
    }

    (milliseconds > 0).then(|| Duration::from_millis(milliseconds))
}

fn little_endian(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |value, byte| value << 8 | u64::from(*byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(name: [u8; 4], body: &[u8]) -> Vec<u8> {
        let length = u32::try_from(body.len()).unwrap().to_le_bytes();
        let padding = vec![0; body.len() % 2];

        [name.as_slice(), length.as_slice(), body, &padding].concat()
    }

    fn frame(milliseconds: u8) -> Vec<u8> {
        let mut body = vec![0; 17];

        body[13] = 1;
        body[12] = milliseconds;
        chunk(*b"ANMF", &body)
    }

    fn file(chunks: &[Vec<u8>]) -> Vec<u8> {
        [b"RIFF\0\0\0\0WEBP".as_slice(), &chunks.concat()].concat()
    }

    #[test]
    fn the_times_of_all_frames_are_added_up() {
        let whole = file(&[chunk(*b"VP8X", &[2; 10]), frame(44), frame(200)]);
        let cut = |bytes: usize| of_webp(&whole[..whole.len() - bytes]);

        assert_eq!(cut(0), Some(Duration::from_millis(756)));
        assert_eq!(cut(2), Some(Duration::from_millis(756)));
        assert_eq!(cut(6), Some(Duration::from_millis(300)));
    }

    #[test]
    fn a_picture_that_stands_still_has_no_time() {
        assert_eq!(of_webp(&file(&[chunk(*b"VP8L", &[1, 2, 3])])), None);
        assert_eq!(of_webp(b"RIFF"), None);
        assert_eq!(of_webp(b"\x89PNG"), None);
    }
}
