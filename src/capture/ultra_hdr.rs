//! JPEG files that hold an ordinary picture and the light that it leaves out.
//!
//! The light is stored as a factor for every channel of every pixel of the picture.
//! A viewer multiplies the colors that it reads from the JPEG, not those that were written.
//! In dark colors the rounding of a JPEG is a large part of the light.
//! So the picture is compressed first, and the factors are made for what a viewer gets from it.

use std::ops::RangeInclusive;

#[cfg(windows)]
use anyhow::Context as _;
use anyhow::Result;
use image::RgbaImage;
#[cfg(windows)]
use image::{GenericImageView, ImageFormat, Rgba, codecs::jpeg::JpegEncoder};
#[cfg(windows)]
use ultrahdr::{CompressedImage, Encoder, ImgLabel, RawImage, sys};

use super::scrgb::{HalfFloats, Range};

/// What the encoder can take on each side.
const PIXELS: RangeInclusive<u32> = 8..=8192;

/// What the encoder calls white. It has no meaning for the file, which only holds factors of white.
#[cfg(windows)]
const ENCODER_WHITE_NITS: f32 = 203.0;
/// Decoders refuse a file whose brightest light is not above white. This is a tenth more.
#[cfg(windows)]
const LOWEST_PEAK_NITS: f32 = 224.0;

/// Down to a quarter of the picture, even steps are fine enough for all light.
#[cfg(windows)]
const LOWEST_FACTOR_FOR_EVEN_STEPS: f32 = 0.25;

/// Write light as an Ultra HDR file. Viewers without HDR show `base`.
///
/// The brightest light of the `range` is the one that a display needs to show all of the file.
/// A darker display shows less of everything above white.
/// The file keeps light that is even brighter, but nothing else becomes darker for it.
pub(super) fn encode(light: HalfFloats, range: Range, base: &RgbaImage) -> Result<Vec<u8>> {
    anyhow::ensure!(
        PIXELS.contains(&light.width) && PIXELS.contains(&light.height),
        "HDR needs between 8 and 8192 pixels on each side"
    );

    write(light, range, base)
}

#[cfg(not(windows))]
fn write(_light: HalfFloats, _range: Range, _base: &RgbaImage) -> Result<Vec<u8>> {
    anyhow::bail!("ShareR only writes HDR files on Windows")
}

#[cfg(windows)]
fn write(mut light: HalfFloats, range: Range, base: &RgbaImage) -> Result<Vec<u8>> {
    let mut base = compress(base).context("failed to compress the SDR rendition")?;

    light.prepare_for_encoder(range.white);
    let gamma = gamma(&light, &base).context("failed to read the SDR rendition again")?;
    let mut base = CompressedImage::from_bytes(
        &mut base,
        sys::uhdr_color_gamut::UHDR_CG_BT_709,
        sys::uhdr_color_transfer::UHDR_CT_SRGB,
        sys::uhdr_color_range::UHDR_CR_FULL_RANGE,
    );
    let (width, height) = (light.width, light.height);
    let peak = range.brightest / range.white * ENCODER_WHITE_NITS;

    let mut raw = RawImage::packed(
        sys::uhdr_img_fmt::UHDR_IMG_FMT_64bppRGBAHalfFloat,
        width,
        height,
        &mut light.bytes,
        sys::uhdr_color_gamut::UHDR_CG_BT_709,
        sys::uhdr_color_transfer::UHDR_CT_LINEAR,
        sys::uhdr_color_range::UHDR_CR_FULL_RANGE,
    )
    .context("failed to describe the HDR frame")?;
    let mut encoder = Encoder::new().context("failed to create the Ultra HDR encoder")?;

    encoder
        .set_raw_image(&mut raw, ImgLabel::UHDR_HDR_IMG)
        .context("failed to provide the HDR frame")?;
    encoder
        .set_compressed_image(&mut base, ImgLabel::UHDR_SDR_IMG)
        .context("failed to provide the SDR rendition")?;
    encoder
        .set_quality(100, ImgLabel::UHDR_GAIN_MAP_IMG)
        .context("failed to configure gain-map quality")?;
    encoder
        .set_gainmap_scale_factor(1)
        .context("failed to configure gain-map size")?;
    encoder
        .set_using_multi_channel_gainmap(true)
        .context("failed to configure the gain map")?;
    encoder
        .set_gainmap_gamma(gamma)
        .context("failed to configure the steps of the gain map")?;
    encoder
        .set_target_display_peak_brightness(peak.clamp(LOWEST_PEAK_NITS, 10_000.0))
        .context("failed to configure HDR peak brightness")?;
    encoder
        .set_output_format(sys::uhdr_codec::UHDR_CODEC_JPG)
        .context("failed to configure Ultra HDR JPEG output")?;
    encoder
        .set_preset(sys::uhdr_enc_preset::UHDR_USAGE_BEST_QUALITY)
        .context("failed to configure HDR encoding quality")?;
    encoder
        .encode()
        .context("failed to encode backwards-compatible Ultra HDR JPEG")?;

    encoder
        .encoded_stream()
        .context("Ultra HDR encoder returned no image")?
        .bytes()
        .map(<[u8]>::to_vec)
        .context("failed to read the encoded Ultra HDR JPEG")
}

/// A picture whose dark colors keep all their channels in a JPEG.
///
/// Its rounding turns the weakest channel of a dark color into black, which has no factor.
/// So weak channels are raised a little. Grays have none, and stay as they are.
#[cfg(windows)]
struct Sturdy<'a>(&'a RgbaImage);

#[cfg(windows)]
impl GenericImageView for Sturdy<'_> {
    type Pixel = Rgba<u8>;

    fn dimensions(&self) -> (u32, u32) {
        self.0.dimensions()
    }

    fn get_pixel(&self, x: u32, y: u32) -> Rgba<u8> {
        /// The rounding rarely takes more than two of 255 steps.
        const SAFE: u8 = 3;

        let Rgba([red, green, blue, alpha]) = *self.0.get_pixel(x, y);
        let least = red.max(green).max(blue).min(SAFE);
        let [red, green, blue] = [red, green, blue].map(|channel| match channel {
            0 => 0,
            _ => channel.max(least),
        });

        Rgba([red, green, blue, alpha])
    }
}

/// How the 256 steps of the factors are spread. Above 1.0 they are finer for bright light.
///
/// The rounding of a JPEG makes the darkest colors far too bright, and small factors correct that.
/// They stretch the range so much that even steps show in a smooth sky.
/// The darkest colors lose nothing that anybody sees when their steps are coarser instead.
#[cfg(windows)]
fn gamma(light: &HalfFloats, base: &[u8]) -> Result<f32> {
    let seen = image::load_from_memory_with_format(base, ImageFormat::Jpeg)?.into_rgb8();
    let is_even = light.lowest_factor(&seen) >= LOWEST_FACTOR_FOR_EVEN_STEPS;

    Ok(if is_even { 1.0 } else { 3.0 })
}

/// Compress a picture as little as a JPEG can, with every pixel of its colors.
#[cfg(windows)]
fn compress(picture: &RgbaImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();

    JpegEncoder::new_with_quality(&mut bytes, 100).encode_image(&Sturdy(picture))?;

    Ok(bytes)
}

#[cfg(all(windows, test))]
mod tests;
