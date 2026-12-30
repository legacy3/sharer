//! Pictures in local files, decoded within fixed limits.
//!
//! Files come from anywhere, so input, dimensions, pixels, and output are limited separately.
//! The allocation budget of the decoder is additional best-effort protection.

mod gain_map;
mod playtime;
mod shrink;

use std::{
    fs::File,
    io::{BufRead, BufReader, Cursor, Read, Seek},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result, ensure};
#[cfg(not(unix))]
use cap_std::fs::OpenOptions;
#[cfg(windows)]
use cap_std::fs::OpenOptionsExt as _;
use cap_std::{ambient_authority, fs::Dir};
use gpui_kit::RenderImage;
use image::{
    DynamicImage, Frame, ImageDecoder as _, ImageFormat, ImageReader, Limits, RgbaImage, imageops,
    metadata::Orientation,
};
use num_traits::ToPrimitive as _;
use sharer::{color::to_srgb, upload::UploadPayload};

use self::shrink::shrink;
use super::fault::contained;
use crate::{
    recording::cover::{self, Cover},
    ui::picture::render_image,
};

/// An 8K display full of photos still fits.
pub(super) const MAX_SOURCE_BYTES: u64 = 96 * 1024 * 1024;
/// A scrolled page can be very long. How many pixels it has is limited separately.
const MAX_DIMENSION: u32 = 32_768;
/// Photos of 48 megapixels, which have no alpha.
const MAX_PIXELS: u64 = 48 * 1024 * 1024;
/// An 8K display with alpha needs 127 MiB.
const MAX_DECODED_BYTES: u64 = 144 * 1024 * 1024;
const DECODER_ALLOCATION_BUDGET: u64 = 2 * MAX_DECODED_BYTES;
/// Thumbnails of pictures that need more memory are decoded one after the other.
const SHARED_DECODED_BYTES: u64 = 64 * 1024 * 1024;
/// Enough to recognize every format that is decoded.
const SIGNATURE_BYTES: u64 = 16;
/// The pixels of a JPEG begin within this, unless it is very unusual.
const JPEG_HEAD_BYTES: u64 = 1024 * 1024;

/// A level that is not longer than this has no smaller one.
const SMALLEST_LEVEL: u32 = 64;
const DECODER_FAULT: &str = "the decoder has failed";

/// Shows on any display, and has more light for one that can show it.
pub(crate) const HDR_JPEG: &str = "HDR JPEG";
const VIDEO: &str = "MP4";

/// Pictures that are more than so many widths high are cut in thumbnails.
const CUT_ABOVE: u32 = 3;
/// Height of what is left, in widths.
const CUT_TO: u32 = 2;

/// How much of a picture is wanted.
#[derive(Clone, Copy, Debug)]
enum Part<'a> {
    Whole,
    /// The top is enough if the picture is very tall. Other threads decode such parts as well.
    Top(&'a Turns),
}

/// Threads that decode at the same time take turns with large pictures.
///
/// Otherwise all of them could need that much memory at once.
#[derive(Debug, Default)]
pub(super) struct Turns(Mutex<()>);

impl Turns {
    fn wait(&self) -> MutexGuard<'_, ()> {
        // A decoder that failed has given its memory back.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The largest picture that may come out, in physical pixels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bounds {
    pub width: u32,
    pub height: u32,
}

impl Bounds {
    /// The same bounds for a picture that lies on its side.
    const fn turned(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
        }
    }

    /// Whether half of a picture would still fill the width or the height.
    const fn are_doubled_by(self, (width, height): (u32, u32)) -> bool {
        width / 2 >= self.width || height / 2 >= self.height
    }

    /// The size of a picture in these bounds, with its proportions. It never grows.
    fn fit(self, (width, height): (u32, u32)) -> (u32, u32) {
        if width <= self.width && height <= self.height {
            return (width, height);
        }

        let scale = (f64::from(self.width) / f64::from(width))
            .min(f64::from(self.height) / f64::from(height));
        let length = |side: u32| {
            (f64::from(side) * scale)
                .round()
                .to_u32()
                .unwrap_or(1)
                .max(1)
        };

        (length(width), length(height))
    }
}

/// A decoded picture, no larger than it was asked for.
#[derive(Clone, Debug)]
pub(crate) struct Picture {
    /// Every image has half the size of the one before.
    ///
    /// The renderer looks at four pixels at most.
    /// A single large image would lose the lines of small text when it is drawn much smaller.
    levels: Vec<Arc<RenderImage>>,
    /// Dimensions of the first level in physical pixels.
    pub size: (u32, u32),
    /// Dimensions of the picture in the file, the right way up.
    pub natural: (u32, u32),
    /// Name of the file format, for example "PNG". Empty for pixels without a file.
    pub format: &'static str,
    /// Only the upper part was kept, because the whole picture would be a thin line.
    pub is_cut: bool,
    /// How long the file plays, if it is an animation that tells it.
    pub playtime: Option<Duration>,
}

impl Picture {
    /// Prepare `image` for being drawn at any size.
    fn new(image: RgbaImage, natural: (u32, u32), format: &'static str) -> Self {
        let size = image.dimensions();
        let mut levels = Vec::new();
        let mut level = image;

        while level.width().max(level.height()) > SMALLEST_LEVEL {
            let next = imageops::thumbnail(
                &level,
                level.width().div_ceil(2),
                level.height().div_ceil(2),
            );

            levels.push(render_image(level));
            level = next;
        }

        levels.push(render_image(level));

        Self {
            levels,
            size,
            natural,
            format,
            is_cut: false,
            playtime: None,
        }
    }

    /// The same picture that a file with these pixels becomes, no larger than `bounds`.
    pub(super) fn from_pixels(pixels: &RgbaImage, bounds: Bounds) -> Self {
        let reduced = fitted(pixels, bounds).unwrap_or_else(|| pixels.clone());

        Self::new(reduced, pixels.dimensions(), "")
    }

    /// A picture that ships inside the binary. Nothing if it is damaged.
    pub(crate) fn embedded(bytes: &[u8]) -> Option<Self> {
        let bounds = Bounds {
            width: MAX_DIMENSION,
            height: MAX_DIMENSION,
        };

        match decode(bytes, bounds) {
            Ok(Contents::Picture(picture)) => Some(picture),
            _ => None,
        }
    }

    /// A plain picture of this size, for tests that need one on the screen.
    #[cfg(test)]
    pub(crate) fn sample(width: u32, height: u32) -> Self {
        let gray = image::Rgba([128, 128, 128, 255]);

        Self::new(
            RgbaImage::from_pixel(width, height, gray),
            (width, height),
            "PNG",
        )
    }

    /// A copy for a place of this size, like [`load_thumbnail`] would return it.
    ///
    /// It has pixels of its own, because each picture is taken back from the graphics card alone.
    pub(super) fn copy_for(&self, bounds: Bounds) -> Option<Self> {
        // Nothing was cut off yet, and a thumbnail would only have the top.
        if !self.is_cut && recognizable(self.natural) != self.natural {
            return None;
        }

        let (width, height) = (self.size.0.max(1), self.size.1.max(1));
        let limit = bounds.width.min(
            (u64::from(bounds.height) * u64::from(width) / u64::from(height))
                .to_u32()
                .unwrap_or(u32::MAX),
        );
        let first = self
            .levels
            .iter()
            .rposition(|level| level.size(0).width.0.to_u32() >= Some(limit))
            .unwrap_or_default();
        let levels = self
            .levels
            .iter()
            .skip(first)
            .map(copy)
            .collect::<Option<Vec<_>>>()?;
        let size = levels.first()?.size(0);

        Some(Self {
            levels,
            size: (size.width.0.to_u32()?, size.height.0.to_u32()?),
            ..*self
        })
    }

    /// The image to draw when the picture covers `width` physical pixels.
    pub(crate) fn for_width(&self, width: f32) -> &Arc<RenderImage> {
        let largest = &self.levels[0];

        self.levels
            .iter()
            .rev()
            .find(|level| {
                level
                    .size(0)
                    .width
                    .0
                    .to_f32()
                    .is_some_and(|own| own >= width)
            })
            .unwrap_or(largest)
    }

    /// Dimensions of the part that was kept, in pixels of the file.
    pub(crate) const fn kept(&self) -> (u32, u32) {
        if self.is_cut {
            recognizable(self.natural)
        } else {
            self.natural
        }
    }

    /// Whether the file has more light than an ordinary display can show.
    pub(crate) fn is_hdr(&self) -> bool {
        self.format == HDR_JPEG
    }

    /// Whether the first level still has every pixel of the file.
    pub(crate) const fn is_complete(&self) -> bool {
        self.size.0 == self.natural.0 && self.size.1 == self.natural.1
    }

    /// Take the picture back from the graphics card.
    pub(crate) fn release(self, cx: &mut gpui_kit::App) {
        for image in self.into_images() {
            cx.drop_image(image, None);
        }
    }

    /// Everything the graphics card may have a copy of.
    pub(super) fn into_images(self) -> Vec<Arc<RenderImage>> {
        self.levels
    }
}

/// The same pixels under another name.
fn copy(image: &Arc<RenderImage>) -> Option<Arc<RenderImage>> {
    let size = image.size(0);
    // They are in the order of the renderer already.
    let pixels = RgbaImage::from_raw(
        size.width.0.to_u32()?,
        size.height.0.to_u32()?,
        image.as_bytes(0)?.to_vec(),
    )?;

    Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

/// Dimensions of a picture, or of its top if the whole is a thin line.
pub(crate) const fn recognizable((width, height): (u32, u32)) -> (u32, u32) {
    if height > width.saturating_mul(CUT_ABOVE) {
        (width, width.saturating_mul(CUT_TO))
    } else {
        (width, height)
    }
}

/// Tells a file from what another program has made of it meanwhile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Stamp {
    /// Nothing if something else than a file has its name, such as a link.
    pub file_bytes: Option<u64>,
    /// Not every drive knows it.
    modified: Option<SystemTime>,
}

impl Stamp {
    /// Nothing if there is no file, or if its drive is away. Links are not followed.
    pub(super) fn of(path: &Path) -> Option<Self> {
        let metadata = path.symlink_metadata().ok()?;

        Some(Self {
            file_bytes: metadata.is_file().then_some(metadata.len()),
            modified: metadata.modified().ok(),
        })
    }

    /// The same for a file that is open, whatever has its name by now.
    pub(super) fn of_opened(payload: &UploadPayload) -> Self {
        Self {
            file_bytes: Some(payload.len()),
            modified: payload.modified(),
        }
    }
}

/// What a file tells about its picture without being decoded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Head {
    /// Dimensions of the picture, the right way up.
    pub extent: (u32, u32),
    /// Name of the file format, as the picture will have it.
    pub format: &'static str,
}

impl Head {
    /// What a plain picture of this size tells.
    #[cfg(test)]
    pub(crate) const fn sample(width: u32, height: u32) -> Self {
        Self {
            extent: (width, height),
            format: "PNG",
        }
    }

    /// Whether the file has more light than an ordinary display can show.
    pub(crate) fn is_hdr(self) -> bool {
        self.format == HDR_JPEG
    }
}

/// What a readable file turned out to be.
pub(super) enum Contents {
    Picture(Picture),
    /// The file is not a picture that is decoded here.
    Other {
        file_bytes: u64,
    },
    /// Decoding the picture could take too long or too much memory.
    TooLarge {
        file_bytes: u64,
        /// Its size in pixels, if the head of the file is readable.
        natural: Option<(u32, u32)>,
    },
}

/// Read and decode `path` without following a link or waiting for a pipe.
pub(super) fn load(path: &Path, bounds: Bounds) -> Result<Contents> {
    load_with(path, |bytes| decode(bytes, bounds))
}

/// The same for a small picture that has to be recognized at a glance.
///
/// Of a very tall one only the top is kept: the whole would be a thin line.
pub(super) fn load_thumbnail(path: &Path, bounds: Bounds, turns: &Turns) -> Result<Contents> {
    load_with(path, |bytes| decode_part(bytes, bounds, Part::Top(turns)))
}

fn load_with(path: &Path, decode: impl FnOnce(&[u8]) -> Result<Contents>) -> Result<Contents> {
    let (mut file, file_bytes) = open(path)?;
    let Some(format) = signed_format(&mut file)? else {
        return match cover::read(&mut file)? {
            Some(cover) => contained(|| first_frame(&cover, decode)).context(DECODER_FAULT)?,
            None => Ok(Contents::Other { file_bytes }),
        };
    };

    if file_bytes > MAX_SOURCE_BYTES {
        let head = contained(|| head(file, format));

        return Ok(Contents::TooLarge {
            file_bytes,
            natural: head.and_then(Result::ok).map(|head| head.extent),
        });
    }

    let mut bytes = Vec::new();

    file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= MAX_SOURCE_BYTES,
        "picture source exceeded the read limit"
    );

    // The file comes from anywhere, and the next one may be fine.
    contained(|| decode(&bytes)).context(DECODER_FAULT)?
}

/// The still picture that a recording brings along stands for its video.
fn first_frame(cover: &Cover, decode: impl FnOnce(&[u8]) -> Result<Contents>) -> Result<Contents> {
    Ok(match decode(&cover.still)? {
        Contents::Picture(picture) => Contents::Picture(Picture {
            natural: cover.extent,
            format: VIDEO,
            playtime: Some(cover.duration),
            ..picture
        }),

        other => other,
    })
}

/// Size and format of a picture, without decoding it.
///
/// Only the head of the file is read, so many are measured in the time that one takes to load.
pub(super) fn measure(path: &Path) -> Result<Option<Head>> {
    let (mut file, _) = open(path)?;
    let Some(format) = signed_format(&mut file)? else {
        return Ok(cover::read(&mut file)?.map(|cover| Head {
            extent: cover.extent,
            format: VIDEO,
        }));
    };

    // The thread that asks also reads the archive, and has more to do after a broken file.
    contained(|| head(file, format).map(Some)).context(DECODER_FAULT)?
}

fn head(file: impl Read + Seek, format: ImageFormat) -> Result<Head> {
    if format != ImageFormat::Jpeg {
        return head_in(BufReader::new(file), format);
    }

    let mut bytes = Vec::new();

    // The decoder of a JPEG reads whatever it gets to the end, even if only its size is asked.
    file.take(JPEG_HEAD_BYTES).read_to_end(&mut bytes)?;

    head_in(Cursor::new(bytes), format)
}

fn head_in(mut source: impl BufRead + Seek, format: ImageFormat) -> Result<Head> {
    let name = format_name(format, &mut source);

    source.rewind()?;
    let mut reader = ImageReader::with_format(source, format);

    reader.limits(limits());
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;

    Ok(Head {
        extent: upright(decoder.dimensions(), orientation),
        format: name,
    })
}

/// Open a regular file and tell its size.
fn open(path: &Path) -> Result<(File, u64)> {
    let filename = path.file_name().context("picture file name unavailable")?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let directory = Dir::open_ambient_dir(parent, ambient_authority())?;
    let metadata = directory.symlink_metadata(filename)?;

    ensure!(metadata.is_file(), "picture source is not a regular file");

    #[cfg(unix)]
    let file = File::from(rustix::fs::openat(
        &directory,
        filename,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::CLOEXEC
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::NOFOLLOW,
        rustix::fs::Mode::empty(),
    )?);
    #[cfg(not(unix))]
    let file = {
        let mut options = OpenOptions::new();

        options.read(true);
        #[cfg(windows)]
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
        directory.open_with(filename, &options)?.into_std()
    };
    let opened_metadata = file.metadata()?;

    ensure!(opened_metadata.is_file(), "picture source changed type");

    Ok((file, opened_metadata.len()))
}

/// The format that a file claims in its first bytes. Reading starts over afterwards.
fn signed_format(file: &mut (impl Read + Seek)) -> Result<Option<ImageFormat>> {
    let mut signature = Vec::new();

    file.by_ref()
        .take(SIGNATURE_BYTES)
        .read_to_end(&mut signature)?;
    file.rewind()?;

    Ok(picture_format(&signature))
}

/// Decode the contents of a file. Of an animation only the first frame is read.
pub(super) fn decode(bytes: &[u8], bounds: Bounds) -> Result<Contents> {
    decode_part(bytes, bounds, Part::Whole)
}

fn decode_part(bytes: &[u8], bounds: Bounds, part: Part<'_>) -> Result<Contents> {
    let file_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let Some(format) = picture_format(bytes) else {
        return Ok(Contents::Other { file_bytes });
    };
    let mut limits = limits();
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);

    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    let decoded_bytes = decoder.total_bytes();
    let orientation = decoder.orientation()?;
    let natural = upright((width, height), orientation);

    if width.max(height) > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || decoded_bytes > MAX_DECODED_BYTES
    {
        return Ok(Contents::TooLarge {
            file_bytes,
            natural: Some(natural),
        });
    }

    let _turn = match part {
        Part::Top(turns) if decoded_bytes > SHARED_DECODED_BYTES => Some(turns.wait()),
        Part::Top(_) | Part::Whole => None,
    };

    limits.reserve(decoded_bytes)?;
    decoder.set_limits(limits)?;
    let profile = decoder.icc_profile().ok().flatten();
    let bounds = if is_sideways(orientation) {
        bounds.turned()
    } else {
        bounds
    };
    let mut image = DynamicImage::from_decoder(decoder)?;
    // A picture that lies on its side comes from a camera, and those are not that tall.
    let is_cut = matches!(part, Part::Top(_))
        && orientation == Orientation::NoTransforms
        && height > width.saturating_mul(CUT_ABOVE);

    if is_cut {
        image = image.crop_imm(0, 0, width, width.saturating_mul(CUT_TO));
    }

    // Turn only the reduced picture: turning it before would copy a large decoded buffer.
    let mut reduced = reduce(image, bounds);

    // The window takes every number for sRGB.
    to_srgb(&mut reduced, profile.as_deref());
    let mut reduced = DynamicImage::from(reduced);

    reduced.apply_orientation(orientation);

    Ok(Contents::Picture(Picture {
        is_cut,
        playtime: playtime::of_webp(bytes),
        ..Picture::new(
            reduced.into_rgba8(),
            natural,
            format_name(format, &mut Cursor::new(bytes)),
        )
    }))
}

/// Every size may be told, but only a limited one is decoded.
fn limits() -> Limits {
    let mut limits = Limits::default();

    limits.max_image_width = None;
    limits.max_image_height = None;
    limits.max_alloc = Some(DECODER_ALLOCATION_BUDGET);

    limits
}

/// Width and height of a picture as somebody sees it.
const fn upright((width, height): (u32, u32), orientation: Orientation) -> (u32, u32) {
    if is_sideways(orientation) {
        (height, width)
    } else {
        (width, height)
    }
}

const fn is_sideways(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// Make `image` fit into `bounds` without losing thin lines.
fn reduce(mut image: DynamicImage, bounds: Bounds) -> RgbaImage {
    // Few pixels are left when they get their alpha, which most photos do not have.
    while bounds.are_doubled_by((image.width(), image.height())) {
        image = image.thumbnail_exact(image.width().div_ceil(2), image.height().div_ceil(2));
    }

    let pixels = image.into_rgba8();

    fitted(&pixels, bounds).unwrap_or(pixels)
}

/// The same for pixels that somebody else still needs. Nothing if they fit already.
///
/// Exact halves are fast and need little memory. Only the last step has to interpolate.
fn fitted(pixels: &RgbaImage, bounds: Bounds) -> Option<RgbaImage> {
    let mut halved = None;

    loop {
        let current = halved.as_ref().unwrap_or(pixels);
        let (width, height) = current.dimensions();

        if !bounds.are_doubled_by((width, height)) {
            let smaller = bounds.fit((width, height));

            return if smaller == (width, height) {
                halved
            } else {
                Some(shrink(current, smaller))
            };
        }

        halved = Some(imageops::thumbnail(
            current,
            width.div_ceil(2),
            height.div_ceil(2),
        ));
    }
}

/// The format of a file with this signature, if it is decoded here.
fn picture_format(signature: &[u8]) -> Option<ImageFormat> {
    image::guess_format(signature).ok().filter(|format| {
        matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
        )
    })
}

/// What a format is called where somebody reads it. `source` is the beginning of the file.
fn format_name(format: ImageFormat, source: &mut (impl BufRead + Seek)) -> &'static str {
    match format {
        ImageFormat::Jpeg if gain_map::is_named_in(source) => HDR_JPEG,
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
        _ => "PNG",
    }
}

#[cfg(test)]
mod tests;
