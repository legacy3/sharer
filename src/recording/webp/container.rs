//! Append encoded frames to an animated WebP file without keeping any of them.
//!
//! RIFF/VP8X/ANIM/ANMF layout follows Google's WebP Container Specification:
//! <https://developers.google.com/speed/webp/docs/riff_container>.

use std::io::{Read, Seek, SeekFrom, Write};

use anyhow::{Context as _, Result};
use sharer::capture::recording_frame_bytes;

use super::changes::Area;

pub(in crate::recording) const HEADER_BYTES: u64 = 44;
const MAX_FILE_BYTES: u64 = u32::MAX as u64 + 8;
/// What stands in front of the pixels of a frame.
///
/// That is the head of its chunk, its place, and the head of the chunk with its image.
const FRAME_HEADER_BYTES: u64 = 8 + 16 + 8;
/// How long the last frame stays if nobody knows any more how long that was.
const UNKNOWN_MILLISECONDS: u32 = 1_000;

struct FramePosition {
    duration_offset: u64,
    timestamp: i32,
}

pub(super) struct Container<W> {
    output: W,
    dimensions: (u32, u32),
    length: u64,
    max_bytes: u64,
    previous: Option<FramePosition>,
}

impl<W> Container<W>
where
    W: Write + Seek,
{
    pub(super) fn new(mut output: W, dimensions: (u32, u32), max_bytes: u64) -> Result<Self> {
        recording_frame_bytes(dimensions)?;
        anyhow::ensure!(
            max_bytes >= HEADER_BYTES,
            "recording file limit is too small"
        );
        let mut header = [0_u8; 44];

        header[..4].copy_from_slice(b"RIFF");
        header[8..16].copy_from_slice(b"WEBPVP8X");
        header[16..20].copy_from_slice(&10_u32.to_le_bytes());
        header[20] = 0x02; // Animation, and no transparency.
        header[24..27].copy_from_slice(&uint24(dimensions.0 - 1)?);
        header[27..30].copy_from_slice(&uint24(dimensions.1 - 1)?);
        header[30..34].copy_from_slice(b"ANIM");
        header[34..38].copy_from_slice(&6_u32.to_le_bytes());
        // The background is never seen, and the animation repeats without an end.
        output.write_all(&header)?;

        Ok(Self {
            output,
            dimensions,
            length: HEADER_BYTES,
            max_bytes: max_bytes.min(MAX_FILE_BYTES),
            previous: None,
        })
    }

    pub(super) const fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.previous.is_none()
    }

    /// Paint `encoded` over `area`, and leave the rest of the picture as it is.
    ///
    /// Returns false without changing the file if the complete frame does not fit.
    pub(super) fn add_frame(&mut self, encoded: &[u8], area: Area, timestamp: i32) -> Result<bool> {
        anyhow::ensure!(
            !self.is_empty() || area == Area::whole(self.dimensions),
            "the first frame of a recording has to be complete"
        );
        let image = image_chunk(encoded)?;
        let rectangle = rectangle(area, self.dimensions)?;
        let chunk_size = frame_chunk_size(image.len())?;
        let next_length = self
            .length
            .checked_add(u64::from(chunk_size) + 8)
            .context("recording file is too large")?;

        if next_length > self.max_bytes {
            anyhow::ensure!(!self.is_empty(), "recording frame exceeds the file limit");

            return Ok(false);
        }

        // RIFF's size is patched only after recording; reject an impossible size now.
        u32::try_from(next_length - 8).context("recording exceeds the WebP file size limit")?;
        self.finish_previous_frame(timestamp)?;
        self.output.seek(SeekFrom::Start(self.length))?;
        self.output.write_all(b"ANMF")?;
        self.output.write_all(&chunk_size.to_le_bytes())?;
        let mut header = [0_u8; 16];

        header[..12].copy_from_slice(&rectangle);
        header[15] = 0x02; // Do not blend, and do not clear the area for the next frame.
        self.output.write_all(&header)?;
        self.output.write_all(image)?;
        self.previous = Some(FramePosition {
            duration_offset: self.length + 20,
            timestamp,
        });
        self.length = next_length;

        Ok(true)
    }

    /// Close the file. The last frame is shown until `timestamp`.
    pub(super) fn finish(mut self, timestamp: i32) -> Result<(W, u64)> {
        anyhow::ensure!(!self.is_empty(), "recording produced no frames");
        self.finish_previous_frame(timestamp)?;
        write_size(&mut self.output, self.length)?;

        Ok((self.output, self.length))
    }

    fn finish_previous_frame(&mut self, timestamp: i32) -> Result<()> {
        let Some(previous) = &self.previous else {
            return Ok(());
        };
        let duration = timestamp
            .checked_sub(previous.timestamp)
            .and_then(|milliseconds| u32::try_from(milliseconds).ok())
            .filter(|milliseconds| *milliseconds > 0)
            .context("recording timestamps must increase")?;
        let duration_bytes = uint24(duration)?;

        self.output
            .seek(SeekFrom::Start(previous.duration_offset))?;
        self.output.write_all(&duration_bytes)?;

        Ok(())
    }
}

/// Close a file that its writer has left open, after the last complete frame.
///
/// Returns the length of what can be played, or zero if there is no such frame.
pub(in crate::recording) fn repair(file: &mut (impl Read + Write + Seek)) -> Result<u64> {
    let end = file.seek(SeekFrom::End(0))?.min(MAX_FILE_BYTES);
    let mut beginning = [0_u8; 44];

    if end < HEADER_BYTES {
        return Ok(0);
    }

    file.rewind()?;
    file.read_exact(&mut beginning)?;

    if !beginning.starts_with(b"RIFF")
        || &beginning[8..16] != b"WEBPVP8X"
        || &beginning[30..34] != b"ANIM"
    {
        return Ok(0);
    }

    let mut length = HEADER_BYTES;
    let mut last = None;

    while length + FRAME_HEADER_BYTES <= end {
        let mut header = [0_u8; 32];

        file.seek(SeekFrom::Start(length))?;
        file.read_exact(&mut header)?;
        let chunk_size = u64::from(u32::from_le_bytes(header[4..8].try_into()?));
        let image_size = u64::from(u32::from_le_bytes(header[28..].try_into()?));
        let next = length + 8 + chunk_size;

        if !header.starts_with(b"ANMF")
            || &header[24..28] != b"VP8 "
            || image_size == 0
            || image_size.next_multiple_of(2) + 24 != chunk_size
            || next > end
        {
            break;
        }

        last = Some((length + 20, header[20..23] == [0; 3]));
        length = next;
    }

    let Some((duration_offset, is_open)) = last else {
        return Ok(0);
    };

    if is_open {
        file.seek(SeekFrom::Start(duration_offset))?;
        file.write_all(&uint24(UNKNOWN_MILLISECONDS)?)?;
    }

    write_size(file, length)?;

    Ok(length)
}

/// Tell the whole length at the beginning of the file, and stay there.
fn write_size(file: &mut (impl Write + Seek), length: u64) -> Result<()> {
    let size = u32::try_from(length - 8).context("recording exceeds the WebP file size limit")?;

    file.seek(SeekFrom::Start(4))?;
    file.write_all(&size.to_le_bytes())?;
    file.rewind()?;

    Ok(())
}

fn frame_chunk_size(data_length: usize) -> Result<u32> {
    u32::try_from(data_length)
        .ok()
        .and_then(|length| length.checked_add(16))
        .context("encoded recording frame is too large")
}

fn uint24(value: u32) -> Result<[u8; 3]> {
    anyhow::ensure!(value <= 0x00ff_ffff, "recording frame duration is too long");
    let bytes = value.to_le_bytes();

    Ok([bytes[0], bytes[1], bytes[2]])
}

/// Where a frame is painted. The format counts the left and the top edge in steps of two pixels.
fn rectangle(area: Area, dimensions: (u32, u32)) -> Result<[u8; 12]> {
    anyhow::ensure!(
        area.width > 0
            && area.height > 0
            && area.left.is_multiple_of(2)
            && area.top.is_multiple_of(2)
            && u64::from(area.left) + u64::from(area.width) <= u64::from(dimensions.0)
            && u64::from(area.top) + u64::from(area.height) <= u64::from(dimensions.1),
        "a recording frame has no place in its picture"
    );
    let mut rectangle = [0_u8; 12];

    rectangle[..3].copy_from_slice(&uint24(area.left / 2)?);
    rectangle[3..6].copy_from_slice(&uint24(area.top / 2)?);
    rectangle[6..9].copy_from_slice(&uint24(area.width - 1)?);
    rectangle[9..].copy_from_slice(&uint24(area.height - 1)?);

    Ok(rectangle)
}

/// The pixels of a WebP file that has nothing else, together with their chunk header.
fn image_chunk(encoded: &[u8]) -> Result<&[u8]> {
    const INVALID: &str = "encoder returned an invalid WebP frame";

    anyhow::ensure!(
        encoded.get(..4) == Some(b"RIFF") && encoded.get(8..16) == Some(b"WEBPVP8 "),
        INVALID
    );
    let file = u32::from_le_bytes(encoded[4..8].try_into()?);
    let image = u32::from_le_bytes(encoded.get(16..20).context(INVALID)?.try_into()?);
    let length = u64::try_from(encoded.len())?;

    anyhow::ensure!(
        u64::from(file) + 8 == length
            && u64::from(image).next_multiple_of(2) + 20 == length
            && image > 0,
        INVALID
    );

    Ok(&encoded[12..])
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::{Area, Container, frame_chunk_size, image_chunk, uint24};
    use crate::recording::webp::encoder::encode;

    const WHOLE: Area = Area::whole((2, 2));

    fn frame() -> Vec<u8> {
        encode(&[255; 16], 2, WHOLE).unwrap()
    }

    fn container(max_bytes: u64) -> Container<Cursor<Vec<u8>>> {
        Container::new(Cursor::new(Vec::new()), (2, 2), max_bytes).unwrap()
    }

    #[test]
    fn webp_field_arithmetic_rejects_overflow() {
        assert!(frame_chunk_size(usize::MAX).is_err());
        assert!(frame_chunk_size(usize::try_from(u32::MAX).unwrap()).is_err());
        assert_eq!(frame_chunk_size(20).unwrap(), 36);
        assert_eq!(uint24(0x00ff_ffff).unwrap(), [255; 3]);
        assert!(uint24(0x0100_0000).is_err());
    }

    #[test]
    fn malformed_encoder_output_is_rejected() {
        let valid = frame();

        assert_eq!(image_chunk(&valid).unwrap(), &valid[12..]);

        for bytes in [
            b"RIFF".as_slice(),
            b"RIFF\x04\0\0\0WEBPVP8 ",
            b"RIFF\x0c\0\0\0WEBPVP8 \0\0\0\0",
            &valid[..valid.len() - 2],
        ] {
            assert!(image_chunk(bytes).is_err(), "{bytes:?}");
        }
    }

    #[test]
    fn format_ceiling_stops_before_appending_an_unrepresentable_frame() {
        let encoded = frame();
        let mut writer = container(u64::MAX);

        assert!(writer.add_frame(&encoded, WHOLE, 0).unwrap());
        let bytes = writer.output.get_ref().clone();

        // Exercise the size arithmetic without allocating or writing four GiB.
        writer.length = super::MAX_FILE_BYTES - 1;

        assert!(!writer.add_frame(&encoded, WHOLE, 20).unwrap());
        assert_eq!(writer.output.get_ref(), &bytes);
        assert_eq!(writer.previous.as_ref().unwrap().timestamp, 0);
    }

    #[test]
    fn the_first_frame_has_to_fit() {
        let error = container(50).add_frame(&frame(), WHOLE, 0).unwrap_err();

        assert_eq!(error.to_string(), "recording frame exceeds the file limit");
    }

    #[test]
    fn frames_outside_of_the_picture_and_times_that_go_back_are_refused() {
        let encoded = frame();
        let mut writer = container(u64::MAX);
        let corner = Area { left: 2, ..WHOLE };

        // Without a complete first frame, the rest of the picture would be empty.
        assert!(writer.add_frame(&encoded, corner, 100).is_err());
        assert!(writer.add_frame(&encoded, WHOLE, 100).unwrap());
        assert!(writer.add_frame(&encoded, corner, 120).is_err());
        assert!(writer.add_frame(&encoded, WHOLE, 100).is_err());
        assert!(writer.finish(99).is_err());
    }
}
