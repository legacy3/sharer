//! The first frame of an MP4 recording as a still picture in the same file.
//!
//! `ShareR` has no decoder for videos, but its lists show what a recording is about.
//! Players skip a box of a type that they do not know, so the file plays as before.
//! The picture follows the file wherever somebody moves it.

use std::{
    io::{Cursor, Read, Seek, SeekFrom, Write},
    time::Duration,
};

use anyhow::{Result, ensure};
use image::{DynamicImage, ImageBuffer, Rgba, codecs::jpeg::JpegEncoder, imageops};
use num_traits::ToPrimitive as _;
use sharer::upload::RECORDING_COVER_ID as ID;

/// Large enough for the Capture page, and small beside most recordings.
const BOUNDS: (u32, u32) = (1600, 1000);
const QUALITY: u8 = 82;
/// Length, type, and the ID.
const HEAD: usize = 4 + 4 + ID.len();
/// Duration, width, and height.
const FACTS: usize = 3 * 4;
/// The length and the ID once more. The box is looked for from the end.
const FOOT: usize = 4 + ID.len();
/// No picture within the bounds needs more. Other files can claim anything.
const MOST: usize = 8 * 1024 * 1024;

/// What a recording tells about itself without being played.
#[derive(Debug)]
pub(crate) struct Cover {
    /// Width and height of the video.
    pub(crate) extent: (u32, u32),
    pub(crate) duration: Duration,
    /// The first frame as a JPEG. It can be smaller than the video.
    pub(crate) still: Vec<u8>,
}

impl Cover {
    pub(crate) fn new(
        still: &DynamicImage,
        extent: (u32, u32),
        duration: Duration,
    ) -> Result<Self> {
        let mut jpeg = Cursor::new(Vec::new());

        still.write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, QUALITY))?;

        Ok(Self {
            extent,
            duration,
            still: jpeg.into_inner(),
        })
    }
}

/// Reduce the pixels of a frame, which the encoder of the video needs at once.
///
/// Returns nothing for a frame of another size, which cannot be recorded either.
pub(super) fn reduced(frame: &[u8], (width, height): (u32, u32)) -> Option<DynamicImage> {
    let frame = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, frame)?;
    let (across, down) = within_bounds(frame.dimensions());

    // A JPEG has no transparency, and neither has a screen.
    Some(
        DynamicImage::from(imageops::thumbnail(&frame, across, down))
            .into_rgb8()
            .into(),
    )
}

/// Write `cover` behind the first `length` bytes. Returns the new length.
///
/// The file keeps the old length if that would make it longer than `most`.
pub(crate) fn append(
    file: &mut (impl Write + Seek),
    length: u64,
    most: u64,
    cover: &Cover,
) -> Result<u64> {
    let size = HEAD + FACTS + cover.still.len() + FOOT;
    let end = length + u64::try_from(size)?;

    ensure!(size <= MOST, "the picture of the recording is too large");

    if end > most {
        return Ok(length);
    }

    let size = u32::try_from(size)?.to_be_bytes();
    let duration = cover.duration.as_millis().to_u32().unwrap_or(u32::MAX);
    let content = [
        size.as_slice(),
        b"uuid",
        &ID,
        &duration.to_be_bytes(),
        &cover.extent.0.to_be_bytes(),
        &cover.extent.1.to_be_bytes(),
        &cover.still,
        &size,
        &ID,
    ]
    .concat();

    file.seek(SeekFrom::Start(length))?;
    file.write_all(&content)?;

    Ok(end)
}

/// The cover of a file, unless it has none. Only its end is read.
pub(crate) fn read(file: &mut (impl Read + Seek)) -> Result<Option<Cover>> {
    let end = file.seek(SeekFrom::End(0))?;
    let Some(foot) = end.checked_sub(FOOT.try_into()?) else {
        return Ok(None);
    };
    let mut size = [0; 4];
    let mut id = [0; ID.len()];

    file.seek(SeekFrom::Start(foot))?;
    file.read_exact(&mut size)?;
    file.read_exact(&mut id)?;

    let length = usize::try_from(u32::from_be_bytes(size))?;
    let start = end.checked_sub(length.try_into()?);
    let Some(start) = start.filter(|_| id == ID && (HEAD + FACTS + FOOT..=MOST).contains(&length))
    else {
        return Ok(None);
    };
    let mut content = vec![0; length - FOOT];

    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut content)?;

    Ok(understood(&content))
}

/// Take the content of the box apart, without the foot.
fn understood(content: &[u8]) -> Option<Cover> {
    let (head, rest) = content.split_at_checked(HEAD)?;
    let (facts, still) = rest.split_at_checked(FACTS)?;
    let [duration, width, height] = [0, 4, 8].map(|at| {
        facts
            .get(at..at + 4)
            .and_then(|bytes| bytes.try_into().ok())
            .map_or(0, u32::from_be_bytes)
    });

    (head.get(4..8)? == b"uuid" && head.ends_with(&ID) && width > 0 && height > 0).then(|| Cover {
        extent: (width, height),
        duration: Duration::from_millis(duration.into()),
        still: still.to_vec(),
    })
}

/// The size of a picture in the bounds, with its proportions. It never grows.
fn within_bounds((width, height): (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(BOUNDS.0) / f64::from(width))
        .min(f64::from(BOUNDS.1) / f64::from(height))
        .min(1.);
    let length = |side: u32| {
        (f64::from(side) * scale)
            .round()
            .to_u32()
            .unwrap_or(1)
            .max(1)
    };

    (length(width), length(height))
}

#[cfg(test)]
mod tests;
