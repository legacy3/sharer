//! Regions of the desktop as it was when their selection began.

use anyhow::Result;
use image::RgbaImage;

use super::{
    CaptureColorMode, CropBounds, Lines, encode_sdr_png,
    scrgb::{self, HalfFloats, Range, Rendition},
    ultra_hdr,
};
use crate::upload::UploadPayload;

/// Of an ordinary picture.
const BYTES_PER_PIXEL: usize = 4;

/// The light of an HDR display, of which its overlay shows an ordinary picture.
///
/// It takes twice the memory of that picture, so nothing may keep it after the decision.
#[derive(Debug)]
pub struct FrozenLight {
    light: HalfFloats,
    /// What the display can show. In a region that was cut out, what is in the light.
    range: Range,
}

impl FrozenLight {
    /// Draw what the overlay shows. The light stays only if a file can need it.
    pub(super) fn split(light: HalfFloats, range: Range) -> (RgbaImage, Option<Self>) {
        let (picture, tally) = Rendition::exact(range.white).draw(light.lines());
        let light =
            scrgb::needs_hdr_file(tally.brightest(), range.white).then_some(Self { light, range });

        (picture, light)
    }
}

/// A part of a frozen display, in pixels of its picture.
#[derive(Clone, Copy, Debug)]
pub struct ScreenPart {
    pub(super) crop: CropBounds,
    /// The size of the whole picture.
    pub(super) extent: (u32, u32),
}

/// A chosen region or a whole display, ready to become a file.
#[derive(Debug)]
pub struct RegionPixels {
    picture: RgbaImage,
    /// Only what goes into an HDR file.
    light: Option<FrozenLight>,
}

impl RegionPixels {
    /// A picture of a display without HDR.
    pub(super) const fn plain(picture: RgbaImage) -> Self {
        Self {
            picture,
            light: None,
        }
    }

    /// Make the picture of a file, and keep light that the file will hold.
    pub(super) fn develop(light: HalfFloats, range: Range, mode: CaptureColorMode) -> Self {
        let (mut picture, tally) = Rendition::exact(range.white).draw(light.lines());
        let mut brightest = range.white;

        if let Some(shoulder) = tally.shoulder(range) {
            // The first picture was only needed to find out what this region holds.
            drop(picture);
            (picture, _) = Rendition::with_shoulder(range.white, shoulder).draw(light.lines());
            brightest *= shoulder.peak;
        }

        let is_kept = mode == CaptureColorMode::Automatic
            && scrgb::needs_hdr_file(tally.brightest(), range.white);

        Self {
            picture,
            light: is_kept.then_some(FrozenLight {
                light,
                range: Range { brightest, ..range },
            }),
        }
    }

    /// Cut a region out of a frozen display.
    ///
    /// `shown` are the bytes of the picture in the overlay, blue first.
    /// They are not read if there is `light`, which has the same region and more.
    ///
    /// # Errors
    ///
    /// Returns an error if the picture or the light is not the one that the part was made for.
    pub fn cut(
        part: ScreenPart,
        shown: &[u8],
        light: Option<FrozenLight>,
        mode: CaptureColorMode,
    ) -> Result<Self> {
        let Some(FrozenLight { mut light, range }) = light else {
            return Ok(Self::plain(copy_part(part, shown)?));
        };

        anyhow::ensure!(
            (light.width, light.height) == part.extent,
            "the selection belongs to another display"
        );
        light.cut(part.crop);

        Ok(Self::develop(light, range, mode))
    }

    /// What somebody without HDR sees of the region, red first.
    #[must_use]
    pub const fn picture(&self) -> &RgbaImage {
        &self.picture
    }

    /// Write the region as `{stem}.png`, or as `{stem}-hdr.jpg` if it holds more than that.
    ///
    /// The remark says why pixels that need HDR became a PNG all the same.
    ///
    /// # Errors
    ///
    /// Returns an error if not even the PNG can be written.
    pub fn encode(self, stem: &str) -> Result<(UploadPayload, Option<String>)> {
        let Self { picture, light } = self;
        let mut remark = None;

        if let Some(FrozenLight { light, range }) = light {
            match ultra_hdr::encode(light, range, &picture) {
                Ok(bytes) => {
                    let name = format!("{stem}-hdr.jpg");
                    let payload = UploadPayload::from_bytes(bytes, name, "image/jpeg".to_owned());

                    return Ok((payload, None));
                }

                Err(error) => {
                    remark = Some(format!("The screenshot was saved without HDR: {error:#}"));
                }
            }
        }

        let payload = encode_sdr_png(picture, &format!("{stem}.png"))?;

        Ok((payload, remark))
    }
}

/// Copy a part of an overlay.
fn copy_part(ScreenPart { crop, extent }: ScreenPart, shown: &[u8]) -> Result<RgbaImage> {
    let stride = extent.0 as usize * BYTES_PER_PIXEL;

    anyhow::ensure!(
        shown.len() == stride * extent.1 as usize,
        "the selection belongs to another display"
    );
    let start = crop.y as usize * stride + crop.x as usize * BYTES_PER_PIXEL;

    red_first(Lines {
        width: crop.width,
        height: crop.height,
        bytes: &shown[start..],
        stride,
    })
}

/// Copy a picture of opaque pixels that begin with blue.
pub(super) fn red_first(shown: Lines<'_>) -> Result<RgbaImage> {
    let row = shown.width as usize * BYTES_PER_PIXEL;

    anyhow::ensure!(
        shown.stride >= row
            && shown.bytes.len() + shown.stride >= shown.stride * shown.height as usize + row,
        "the picture has another length than its size"
    );
    let mut picture = RgbaImage::new(shown.width, shown.height);

    for (line, copy) in shown
        .bytes
        .chunks(shown.stride.max(1))
        .zip(picture.chunks_mut(row.max(1)))
    {
        let line = line.as_chunks::<BYTES_PER_PIXEL>().0;
        let copy = copy.as_chunks_mut::<BYTES_PER_PIXEL>().0;

        for (&[blue, green, red, _], pixel) in line.iter().zip(copy) {
            *pixel = [red, green, blue, u8::MAX];
        }
    }

    Ok(picture)
}

#[cfg(test)]
mod tests;
