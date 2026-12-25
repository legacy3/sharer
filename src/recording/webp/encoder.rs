//! One picture after the other through the encoder of libwebp.

use std::{
    ffi::{c_int, c_void},
    mem,
};

use anyhow::{Context as _, Result};
use libwebp_sys::{
    WebPConfig, WebPConfigInit, WebPEncode, WebPPicture, WebPPictureFree, WebPPictureImportRGBX,
    WebPPictureInit,
};

use super::changes::Area;

const QUALITY: f32 = 80.0;
/// How long the encoder searches for a smaller file, from 0 to 6.
///
/// The default of 4 takes three times as long.
/// It makes a photo about 5 percent smaller, and a screen not at all.
const EFFORT: c_int = 2;
const PIXEL: usize = 4;

// The bindings leave out the last fields if the features for the version of libwebp are missing.
// Then this does not compile, instead of letting libwebp write beyond the end of the structure.
const _: () = assert!(
    mem::offset_of!(WebPConfig, qmax) + 4 == size_of::<WebPConfig>(),
    "the bindings do not belong to this version of libwebp"
);

/// Encode a part of a frame of `width` RGBA pixels per row. Transparency is ignored.
pub(super) fn encode(pixels: &[u8], width: usize, area: Area) -> Result<Vec<u8>> {
    let stride = width * PIXEL;
    let (columns, rows) = (usize::try_from(area.width)?, usize::try_from(area.height)?);
    let first = usize::try_from(area.top)? * stride + usize::try_from(area.left)? * PIXEL;
    let last = first + (rows.max(1) - 1) * stride + columns * PIXEL;

    anyhow::ensure!(
        columns > 0 && rows > 0 && usize::try_from(area.left)? + columns <= width,
        "the changed part of a recording frame is outside of it"
    );
    let pixels = pixels
        .get(first..last)
        .context("the changed part of a recording frame is outside of it")?;
    let config = config()?;
    let mut encoded = Vec::new();
    let mut picture = Picture::new(area)?;

    picture.fill(pixels, stride)?;
    picture.encode(&config, &mut encoded)?;

    Ok(encoded)
}

#[expect(unsafe_code, reason = "libwebp has a C interface")]
fn config() -> Result<WebPConfig> {
    // SAFETY: the structure consists of numbers, for which zero is valid.
    let mut config: WebPConfig = unsafe { mem::zeroed() };

    // SAFETY: the pointer is valid for this call, which only fills the structure.
    let is_ready = unsafe { WebPConfigInit(&raw mut config) } != 0;

    anyhow::ensure!(is_ready, "failed to initialize the WebP recorder");
    config.quality = QUALITY;
    config.method = EFFORT;

    Ok(config)
}

/// The encoder's own copy of the pixels, in the colors of a video.
struct Picture(WebPPicture);

impl Picture {
    #[expect(unsafe_code, reason = "libwebp has a C interface")]
    fn new(area: Area) -> Result<Self> {
        // SAFETY: the structure consists of numbers, pointers, and optional functions. Zero is
        // valid for all of them.
        let mut picture = Self(unsafe { mem::zeroed() });

        // SAFETY: the pointer is valid for this call, which only fills the structure.
        let is_ready = unsafe { WebPPictureInit(&raw mut picture.0) } != 0;

        anyhow::ensure!(is_ready, "failed to initialize the WebP recorder");
        picture.0.width = c_int::try_from(area.width)?;
        picture.0.height = c_int::try_from(area.height)?;

        Ok(picture)
    }

    #[expect(unsafe_code, reason = "libwebp has a C interface")]
    fn fill(&mut self, pixels: &[u8], stride: usize) -> Result<()> {
        let (width, height) = (
            usize::try_from(self.0.width)?,
            usize::try_from(self.0.height)?,
        );

        anyhow::ensure!(
            pixels.len() >= (height - 1) * stride + width * PIXEL,
            "a recording frame has too few pixels"
        );
        let stride = c_int::try_from(stride)?;
        // SAFETY: `height` rows of `width` pixels are read, each `stride` bytes after the one
        // before. All of them are inside `pixels`, and none are read after this call.
        let result = unsafe { WebPPictureImportRGBX(&raw mut self.0, pixels.as_ptr(), stride) };

        anyhow::ensure!(result != 0, "not enough memory for a recording frame");

        Ok(())
    }

    #[expect(unsafe_code, reason = "libwebp has a C interface")]
    fn encode(&mut self, config: &WebPConfig, output: &mut Vec<u8>) -> Result<()> {
        self.0.writer = Some(append);
        self.0.custom_ptr = (&raw mut *output).cast::<c_void>();
        // SAFETY: both structures are initialized, and the picture has its pixels. `append` is
        // called only during this call, in which nothing else uses `output`.
        let is_encoded = unsafe { WebPEncode(config, &raw mut self.0) } != 0;

        self.0.custom_ptr = std::ptr::null_mut();
        anyhow::ensure!(
            is_encoded,
            "failed to encode a recording frame (libwebp error {})",
            self.0.error_code
        );

        Ok(())
    }
}

impl Drop for Picture {
    #[expect(unsafe_code, reason = "libwebp has a C interface")]
    fn drop(&mut self) {
        // SAFETY: the structure is initialized, and nothing uses its memory after this.
        unsafe { WebPPictureFree(&raw mut self.0) };
    }
}

/// Take the next part of the file from the encoder. Zero stops it.
#[expect(unsafe_code, reason = "libwebp has a C interface")]
extern "C" fn append(data: *const u8, length: usize, picture: *const WebPPicture) -> c_int {
    if length == 0 {
        return 1;
    }

    // SAFETY: libwebp passes the picture that it encodes, whose `custom_ptr` is the output for
    // as long as it does, and `length` bytes that are valid during this call.
    let (output, data) = unsafe {
        (
            &mut *(*picture).custom_ptr.cast::<Vec<u8>>(),
            std::slice::from_raw_parts(data, length),
        )
    };

    if output.try_reserve(length).is_err() {
        return 0;
    }

    output.extend_from_slice(data);

    1
}

#[cfg(test)]
mod tests {
    use super::{Area, encode};

    #[test]
    fn a_part_of_a_frame_is_encoded_with_its_own_pixels() {
        // Four squares of different colors, of which one is taken.
        let (red, blue) = ([200, 0, 0, 255], [0, 0, 200, 0]);
        let mut pixels = Vec::new();

        for half in [[red, red], [red, blue]] {
            for _ in 0..16 {
                pixels.extend(half[0].repeat(16));
                pixels.extend(half[1].repeat(16));
            }
        }

        let area = Area {
            left: 16,
            top: 16,
            width: 16,
            height: 16,
        };
        let encoded = encode(&pixels, 32, area).unwrap();
        let picture = image::load_from_memory(&encoded).unwrap().to_rgba8();

        assert_eq!(picture.dimensions(), (16, 16));

        for pixel in picture.pixels() {
            assert!(pixel[0] < 8 && pixel[1] < 8 && pixel[2] > 190, "{pixel:?}");
            // Transparent pixels of a screen are a lie of the system that captured it.
            assert_eq!(pixel[3], 255);
        }
    }

    #[test]
    fn areas_outside_of_the_frame_are_refused() {
        for (left, top, width, height) in [(0, 0, 3, 2), (1, 0, 2, 2), (0, 1, 2, 2), (0, 0, 0, 2)] {
            let area = Area {
                left,
                top,
                width,
                height,
            };

            assert!(encode(&[255; 16], 2, area).is_err(), "{area:?}");
        }
    }
}
