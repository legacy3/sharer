//! Bounded, lossless removal of identifying image metadata.

use std::io::{self, BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};

use anyhow::{Context, Result, bail};

use self::xmp::{Lengths, Rest, Role};
use super::{ReadSeek, stays::HEADER_BYTES};

mod exif;
mod video;
mod xmp;

pub use video::RECORDING_COVER_ID;
pub(super) use video::tells_nothing;

const MAX_MPF_IMAGES: usize = 32;
/// Where the TIFF header of an MPF segment begins. The offsets in there count from it.
const MPF_TIFF: usize = 8;
const IO_BUFFER_BYTES: usize = 1024;
/// What libultrahdr writes about itself is shorter than this, with room for longer versions.
const MAX_ENCODER_COMMENT_BYTES: usize = 96;
/// The numbers in two segments of a JPEG file, after which nothing has to follow.
const JFIF_BYTES: usize = 14;
const ADOBE_BYTES: usize = 12;
/// Two markers of a JPEG file: its pixels begin, and it is over.
const JPEG_SCAN: u8 = 0xda;
const JPEG_END: u8 = 0xd9;
/// What describes a gain map in ISO 21496-1, and the curve of one from Apple.
const ISO_GAIN_MAP: &[u8] = b"urn:iso:std:iso:ts:21496:-1\0";
/// The picture that has the gain map writes only a version behind these words.
const ISO_VERSION_BYTES: usize = 4;
const APPLE_CURVE: &[u8] = b"AROT\0\0";
/// The flags in a WebP file that promise EXIF and XMP.
const WEBP_EXIF: u8 = 0x08;
const WEBP_XMP: u8 = 0x04;

/// Keep small container reads and forward skips inside one bounded input buffer.
/// `BufReader::seek(Start(_))` would otherwise discard that buffer for every chunk.
struct BufferedImage<'a> {
    reader: BufReader<&'a mut dyn ReadSeek>,
    position: u64,
}

impl<'a> BufferedImage<'a> {
    fn new(reader: &'a mut dyn ReadSeek) -> Result<Self> {
        reader.seek(SeekFrom::Start(0))?;
        Ok(Self {
            reader: BufReader::with_capacity(IO_BUFFER_BYTES, reader),
            position: 0,
        })
    }
}

impl Read for BufferedImage<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self.reader.read(bytes)?;

        self.position += u64::try_from(count).map_err(io::Error::other)?;
        Ok(count)
    }
}

impl Seek for BufferedImage<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let target = match position {
            SeekFrom::Start(target) => target,

            SeekFrom::Current(offset) => self
                .position
                .checked_add_signed(offset)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid image seek"))?,

            SeekFrom::End(offset) => {
                self.position = self.reader.seek(SeekFrom::End(offset))?;

                return Ok(self.position);
            }
        };
        let distance = i128::from(target) - i128::from(self.position);

        if let Ok(offset) = i64::try_from(distance) {
            self.reader.seek_relative(offset)?;
        } else {
            self.reader.seek(SeekFrom::Start(target))?;
        }

        self.position = target;
        Ok(target)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MetadataFormat {
    Jpeg,
    Png,
    Webp,
    Gif,
}

impl MetadataFormat {
    /// The format that a file claims to have.
    pub(super) fn claimed(mime: &str) -> Option<Self> {
        [Self::Jpeg, Self::Png, Self::Webp, Self::Gif]
            .into_iter()
            .find(|format| format.mime() == mime)
    }

    pub(super) const fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Webp => "WebP",
            Self::Gif => "GIF",
        }
    }
}

pub(super) fn sniff(header: &[u8; HEADER_BYTES]) -> Option<MetadataFormat> {
    if header.starts_with(&[0xff, 0xd8]) {
        Some(MetadataFormat::Jpeg)
    } else if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(MetadataFormat::Png)
    } else if header.starts_with(b"RIFF") && &header[8..12] == b"WEBP" {
        Some(MetadataFormat::Webp)
    } else if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        Some(MetadataFormat::Gif)
    } else {
        None
    }
}

/// The first bytes of a file, and how many there are. Zeros follow if it has less.
pub(super) fn read_header(
    reader: &mut dyn ReadSeek,
    length: u64,
) -> Result<([u8; HEADER_BYTES], usize)> {
    verify_length(reader, length)?;
    let mut header = [0; HEADER_BYTES];
    let count = usize::try_from(length).map_or(HEADER_BYTES, |length| length.min(HEADER_BYTES));

    reader
        .read_exact(&mut header[..count])
        .context("failed to inspect image signature")?;
    reader.seek(SeekFrom::Start(0))?;
    Ok((header, count))
}

/// Copy only changed file/reader payloads to a private, automatically deleted file.
pub(super) fn strip_to_file(
    reader: &mut dyn ReadSeek,
    length: u64,
    format: MetadataFormat,
) -> Result<Option<(std::fs::File, u64)>> {
    let result = {
        let mut buffered = BufferedImage::new(reader)?;

        strip_buffered_to_file(&mut buffered, length, format)
    };
    // Release read-ahead before rewinding the underlying upload source.
    let rewind = reader
        .seek(SeekFrom::Start(0))
        .context("failed to rewind image upload source");

    result.and_then(|output| {
        rewind?;
        Ok(output)
    })
}

fn strip_buffered_to_file(
    reader: &mut dyn ReadSeek,
    length: u64,
    format: MetadataFormat,
) -> Result<Option<(std::fs::File, u64)>> {
    verify_length(reader, length)?;
    let prepared = prepare(reader, length, format)?;

    reader.seek(SeekFrom::Start(0))?;

    if !prepared.changed {
        return Ok(None);
    }

    let output = tempfile::tempfile().context("failed to create private image temporary file")?;
    let mut output = BufWriter::with_capacity(IO_BUFFER_BYTES, output);
    let mut pieces = Pieces::new(format, length);

    while let Some(piece) = pieces.next(reader)? {
        if let Some(bytes) = piece.substitute() {
            output.write_all(bytes)?;
            continue;
        }

        if let Some(mpf) = prepared.mpf.as_ref().filter(|mpf| mpf.start == piece.start) {
            output.write_all(&mpf.bytes)?;
            continue;
        }

        reader.seek(SeekFrom::Start(piece.start))?;

        if matches!(piece.kind, PieceKind::WebpFlags) {
            let mut prefix = read_exact::<9>(reader)?;

            prefix[8] &= !prepared.stale_flags;
            output.write_all(&prefix)?;
            copy_exact(reader, &mut output, piece.end - piece.start - 9)?;
        } else {
            copy_exact(reader, &mut output, piece.end - piece.start)?;
        }
    }

    if format == MetadataFormat::Webp {
        let size = u32::try_from(output.stream_position()?.saturating_sub(8))
            .context("WebP upload is too large")?;

        output.seek(SeekFrom::Start(4))?;
        output.write_all(&size.to_le_bytes())?;
    }

    let output_length = output.seek(SeekFrom::End(0))?;

    output.seek(SeekFrom::Start(0))?;
    reader.seek(SeekFrom::Start(0))?;
    let output = output
        .into_inner()
        .map_err(io::IntoInnerError::into_error)
        .context("failed to finish cleaned image temporary file")?;

    Ok(Some((output, output_length)))
}

pub(super) fn strip_in_place(bytes: &mut Vec<u8>, format: MetadataFormat) -> Result<bool> {
    let length = u64::try_from(bytes.len()).context("image is too large")?;
    // Validate everything, including HDR metadata and MPF references, before changing bytes.
    let prepared = prepare(&mut Cursor::new(bytes.as_slice()), length, format)?;

    if !prepared.changed {
        return Ok(false);
    }

    let mut pieces = Pieces::new(format, length);
    let mut write_position = 0;

    while let Some(piece) = pieces.next(&mut Cursor::new(bytes.as_slice()))? {
        let start = usize::try_from(piece.start)?;
        let end = usize::try_from(piece.end)?;

        if let Some(substitute) = piece.substitute() {
            // It is never longer than the piece, so nothing is overwritten that is still needed.
            bytes[write_position..write_position + substitute.len()].copy_from_slice(substitute);
            write_position += substitute.len();
            continue;
        }

        if let Some(mpf) = prepared.mpf.as_ref().filter(|mpf| mpf.start == piece.start) {
            bytes[write_position..write_position + mpf.bytes.len()].copy_from_slice(&mpf.bytes);
            write_position += mpf.bytes.len();
            continue;
        }

        if matches!(piece.kind, PieceKind::WebpFlags) {
            bytes[start + 8] &= !prepared.stale_flags;
        }

        bytes.copy_within(start..end, write_position);
        write_position += end - start;
    }

    bytes.truncate(write_position);

    if format == MetadataFormat::Webp {
        let size =
            u32::try_from(bytes.len().saturating_sub(8)).context("WebP upload is too large")?;

        bytes[4..8].copy_from_slice(&size.to_le_bytes());
    }

    Ok(true)
}

fn verify_length(reader: &mut dyn ReadSeek, length: u64) -> Result<()> {
    if reader.seek(SeekFrom::End(0))? != length {
        // This says nothing about the image. Another program is still at work.
        return Err(io::Error::other("the file changed while it was read").into());
    }

    reader.seek(SeekFrom::Start(0))?;
    Ok(())
}

fn copy_exact(reader: &mut dyn ReadSeek, writer: &mut impl Write, length: u64) -> Result<()> {
    // A fixed stack buffer keeps heap usage independent of image/chunk size.
    let mut remaining = length;
    let mut buffer = [0; 16 * 1024];

    while remaining > 0 {
        let count = usize::try_from(remaining.min(u64::try_from(buffer.len())?))?;

        reader
            .read_exact(&mut buffer[..count])
            .context("image ended during metadata removal")?;
        writer.write_all(&buffer[..count])?;
        remaining -= u64::try_from(count)?;
    }

    Ok(())
}

fn read_exact<const N: usize>(reader: &mut dyn ReadSeek) -> Result<[u8; N]> {
    let mut bytes = [0; N];

    reader
        .read_exact(&mut bytes)
        .context("image has truncated metadata or container data")?;
    Ok(bytes)
}

enum PieceKind {
    Keep,
    Drop,
    /// These bytes come in its place. They are never more than before.
    Replace(Vec<u8>),
    Mpf,
    WebpFlags,
    JpegEnd,
    /// What an HDR picture says about its gain map, with a clean version if necessary.
    HdrXmp {
        lengths: Lengths,
        clean: Option<Vec<u8>>,
    },
}
struct Piece {
    start: u64,
    end: u64,
    kind: PieceKind,
}

impl Piece {
    /// What comes in its place, or nothing if it stays.
    fn substitute(&self) -> Option<&[u8]> {
        match &self.kind {
            PieceKind::Drop => Some(&[]),
            PieceKind::Replace(bytes)
            | PieceKind::HdrXmp {
                clean: Some(bytes), ..
            } => Some(bytes),
            _ => None,
        }
    }

    /// How many bytes the file has less without it.
    fn removed(&self) -> Result<u64> {
        let length = self.end - self.start;
        let kept = match self.substitute() {
            Some(bytes) => u64::try_from(bytes.len())?,
            None => length,
        };

        length
            .checked_sub(kept)
            .context("clean metadata are longer than before")
    }
}

struct Mpf {
    start: u64,
    bytes: Vec<u8>,
}
struct Prepared {
    changed: bool,
    mpf: Option<Mpf>,
    /// The flags in a WebP file for what is no longer in there.
    stale_flags: u8,
}

fn prepare(reader: &mut dyn ReadSeek, length: u64, format: MetadataFormat) -> Result<Prepared> {
    let mut pieces = Pieces::new(format, length);
    let mut changed = false;
    let mut mpf = None;
    let mut references = ContainerReferences::default();

    while let Some(piece) = pieces.next(reader)? {
        // The file must not become longer anywhere, because it can be cleaned in its own place.
        piece.removed()?;
        changed |= piece.substitute().is_some();
        references.observe(&piece)?;

        if matches!(piece.kind, PieceKind::Mpf) {
            reader.seek(SeekFrom::Start(piece.start))?;
            let mut bytes = vec![0; usize::try_from(piece.end - piece.start)?];

            reader.read_exact(&mut bytes)?;

            if !has_mpf_index(&bytes)? {
                anyhow::ensure!(mpf.is_some(), "JPEG MP Attribute table has no MP Index");
                validate_mpf_attributes(&bytes, references.image_count + 1)?;
                continue;
            }

            anyhow::ensure!(
                mpf.is_none(),
                "multiple JPEG MPF tables cannot be safely rewritten"
            );
            mpf = Some(Mpf {
                start: piece.start,
                bytes,
            });
        }
    }

    // Neither unknown parts of a table can stay nor entries without an image of their own, even if
    // there is nothing else to remove.
    if let Some(mpf) = &mpf {
        let places = mpf.places().unwrap_or_default();

        changed |= validate_mpf_index(&mpf.bytes).is_err();

        for (index, start) in places.iter().enumerate() {
            changed =
                changed || places[..index].contains(start) || is_dropped(reader, length, *start)?;
        }
    }

    if changed {
        references.validate()?;

        if let Some(mpf) = &mut mpf {
            repair_mpf(reader, length, mpf)?;
        }
    }

    let stale_flags = if pieces.has_turn {
        WEBP_XMP
    } else {
        WEBP_EXIF | WEBP_XMP
    };

    Ok(Prepared {
        changed,
        mpf,
        stale_flags,
    })
}

#[derive(Default)]
struct ContainerReferences {
    gainmap_length: Option<u64>,
    unsupported: bool,
    image_count: usize,
    secondary_start: u64,
    secondary_length: u64,
    secondary_changed: bool,
}

impl ContainerReferences {
    fn observe(&mut self, piece: &Piece) -> Result<()> {
        // Whatever lies in front of the gain map belongs to neither of the two images.
        let is_between = self.image_count == 1
            && piece.start == self.secondary_start
            && matches!(piece.kind, PieceKind::Drop);

        if is_between {
            self.secondary_start = piece.end;

            return Ok(());
        }

        // What follows the second image is about neither of them.
        self.secondary_changed |= self.image_count == 1 && piece.substitute().is_some();

        match &piece.kind {
            PieceKind::HdrXmp { lengths, .. } => {
                anyhow::ensure!(
                    self.gainmap_length.is_none() || lengths.gain_map.is_none(),
                    "multiple HDR XMP image-length references cannot be safely rewritten"
                );
                self.gainmap_length = self.gainmap_length.or(lengths.gain_map);
                self.unsupported |= lengths.is_unknown;
            }

            PieceKind::JpegEnd => {
                if self.image_count == 0 {
                    self.secondary_start = piece.end;
                }

                if self.image_count == 1 {
                    self.secondary_length = piece.end - self.secondary_start;
                }

                self.image_count += 1;
            }

            _ => {}
        }

        Ok(())
    }

    fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            !self.unsupported,
            "HDR XMP has unsupported image lengths or padding; metadata cannot be removed without changing structural references"
        );

        if let Some(length) = self.gainmap_length {
            anyhow::ensure!(
                !self.secondary_changed,
                "HDR XMP references the secondary image length; removing secondary-image metadata would invalidate HDR rendering"
            );
            anyhow::ensure!(
                self.image_count == 2 && length == self.secondary_length,
                "HDR XMP gain-map length does not match the supported two-image JPEG container"
            );
        }

        Ok(())
    }
}

/// Goes through an image file, one piece after the other.
struct Pieces {
    format: MetadataFormat,
    position: u64,
    /// Where the picture is over, as far as that is known.
    ///
    /// Phones put films and notes about the photo behind it, and programs fill the last sector.
    end: u64,
    length: u64,
    /// Whether a WebP file keeps EXIF data that say how the picture is turned.
    has_turn: bool,
    /// What the first image of a JPEG file has said about its gain map.
    announced: Announced,
    /// Where the gain map of a JPEG file begins. It is zero as long as there is none.
    gain_map: u64,
    /// Whether another image was in front of the gain map. It is one of those that go.
    has_gap: bool,
}

impl Pieces {
    fn new(format: MetadataFormat, length: u64) -> Self {
        Self {
            format,
            position: 0,
            end: length,
            length,
            has_turn: false,
            announced: Announced::default(),
            gain_map: 0,
            has_gap: false,
        }
    }

    fn next(&mut self, reader: &mut dyn ReadSeek) -> Result<Option<Piece>> {
        if self.position == self.length {
            return Ok(None);
        }

        anyhow::ensure!(
            self.position < self.length,
            "image container length overflow"
        );
        reader.seek(SeekFrom::Start(self.position))?;
        let start = self.position;
        let (end, kind) = if start == 0 {
            (self.header(reader)?, PieceKind::Keep)
        } else if start == self.end {
            (self.length, PieceKind::Drop)
        } else if start < self.gain_map {
            (self.gain_map, PieceKind::Drop)
        } else {
            match self.format {
                MetadataFormat::Jpeg => self.jpeg_piece(reader, start)?,
                MetadataFormat::Gif => self.gif_piece(reader, start)?,
                MetadataFormat::Png => self.png_piece(reader, start)?,
                MetadataFormat::Webp => self.webp_piece(reader, start)?,
            }
        };

        self.position = end;
        Ok(Some(Piece { start, end, kind }))
    }

    /// The length of what comes before the first piece.
    fn header(&mut self, reader: &mut dyn ReadSeek) -> Result<u64> {
        let header_length = match self.format {
            MetadataFormat::Jpeg => 2,
            MetadataFormat::Png => 8,
            MetadataFormat::Webp => 12,
            MetadataFormat::Gif => gif_header(reader)?,
        };

        anyhow::ensure!(self.length >= header_length, "image has a truncated header");

        if self.format == MetadataFormat::Webp {
            let header = read_exact::<12>(reader)?;

            self.end = u64::from(u32::from_le_bytes(header[4..8].try_into()?)) + 8;
            anyhow::ensure!(
                (header_length..=self.length).contains(&self.end),
                "WebP container length is inconsistent"
            );
        }

        Ok(header_length)
    }

    fn png_piece(&mut self, reader: &mut dyn ReadSeek, start: u64) -> Result<(u64, PieceKind)> {
        let chunk = read_exact::<8>(reader)?;
        let size = u64::from(u32::from_be_bytes(chunk[..4].try_into()?));
        let end = checked_end(start, 12, size, self.length)?;
        let kind = match &chunk[4..] {
            b"eXIf" => turn_kind(reader, size, |turn| {
                let chunk = [b"eXIf", turn].concat();

                Ok([
                    &u32::try_from(turn.len())?.to_be_bytes()[..],
                    &chunk,
                    &png_checksum(&chunk).to_be_bytes(),
                ]
                .concat())
            })?,

            b"IEND" => {
                self.end = end;
                PieceKind::Keep
            }

            name if name[0].is_ascii_uppercase() || is_needed_in_png(name) => PieceKind::Keep,

            _ => PieceKind::Drop,
        };

        Ok((end, kind))
    }

    fn webp_piece(&mut self, reader: &mut dyn ReadSeek, start: u64) -> Result<(u64, PieceKind)> {
        let chunk = read_exact::<8>(reader)?;
        let size = u64::from(u32::from_le_bytes(chunk[4..].try_into()?));
        let end = checked_end(start, 8, size + size % 2, self.end)?;
        let kind = match &chunk[..4] {
            b"EXIF" => {
                // Some programs put the same words before it as in a JPEG file.
                let has_header = size >= 6 && read_exact::<6>(reader)? == *exif::HEADER;
                let skipped = if has_header { 6 } else { 0 };

                reader.seek(SeekFrom::Start(start + 8 + skipped))?;
                let kind = turn_kind(reader, size - skipped, |turn| {
                    Ok([b"EXIF", &u32::try_from(turn.len())?.to_le_bytes()[..], turn].concat())
                })?;

                self.has_turn |= !matches!(kind, PieceKind::Drop);
                kind
            }

            b"VP8X" => {
                anyhow::ensure!(size >= 10, "WebP VP8X chunk is truncated");
                PieceKind::WebpFlags
            }

            // Colors, images with what they let through, and animations.
            b"ICCP" | b"ANIM" | b"ANMF" | b"ALPH" | b"VP8 " | b"VP8L" => PieceKind::Keep,

            _ => PieceKind::Drop,
        };

        Ok((end, kind))
    }

    /// One image or extension of a GIF.
    fn gif_piece(&mut self, reader: &mut dyn ReadSeek, start: u64) -> Result<(u64, PieceKind)> {
        let (data, is_needed) = match read_exact::<1>(reader)?[0] {
            0x21 => {
                let is_needed = match read_exact::<1>(reader)?[0] {
                    // How long an image stays, what it lets through, and texts in it.
                    0xf9 | 0x01 => true,

                    // Loops and colors. Everything else is about the file.
                    0xff => matches!(
                        &read_exact::<12>(reader)?[1..],
                        b"NETSCAPE2.0" | b"ANIMEXTS1.0" | b"ICCRGBG1012"
                    ),

                    _ => false,
                };

                (2, is_needed)
            }

            0x2c => {
                let image = read_exact::<9>(reader)?;

                (11 + gif_colors(image[8]), true)
            }

            0x3b => {
                self.end = start + 1;

                return Ok((self.end, PieceKind::Keep));
            }

            _ => bail!("GIF has an unknown block"),
        };
        let mut end = checked_end(start, data, 0, self.length)?;

        loop {
            reader.seek(SeekFrom::Start(end))?;
            let count = u64::from(read_exact::<1>(reader)?[0]);

            end = checked_end(end, 1, count, self.length)?;

            if count == 0 {
                let kind = if is_needed {
                    PieceKind::Keep
                } else {
                    PieceKind::Drop
                };

                return Ok((end, kind));
            }
        }
    }

    fn jpeg_piece(&mut self, reader: &mut dyn ReadSeek, start: u64) -> Result<(u64, PieceKind)> {
        let (marker, after_marker) = jpeg_marker(reader, start)?;

        if marker == JPEG_END {
            // A viewer needs the gain map. Any other image is a second one that nobody sees:
            // cameras put a preview there, which can show what was cut away from the picture.
            let gain_map = if self.gain_map == 0 {
                self.announced.gain_map(reader, after_marker, self.length)?
            } else {
                // Another one belongs to another photo.
                None
            };

            if let Some(gain_map) = gain_map {
                self.gain_map = gain_map;
                self.has_gap = gain_map > after_marker;
            } else {
                self.end = after_marker;
            }

            return Ok((after_marker, PieceKind::JpegEnd));
        }

        let Some(size) = segment_size(reader, marker)? else {
            return Ok((after_marker, PieceKind::Keep));
        };
        let end = checked_end(after_marker, 2, size, self.length)?;
        let kind = match marker {
            JPEG_SCAN => return Ok((scan_end(reader, end, self.length)?, PieceKind::Keep)),

            0xe0..=0xef | 0xfe => {
                let data = read_segment(reader, size)?;
                let kind = note_kind(marker, &data)?;

                if self.gain_map == 0 {
                    self.announced.note(start, marker, &data, &kind)?;
                }

                match kind {
                    // It counts the images, also the one that is gone.
                    PieceKind::Mpf if self.has_gap => PieceKind::Drop,
                    kind => kind,
                }
            }

            _ => PieceKind::Keep,
        };

        anyhow::ensure!(
            !matches!(kind, PieceKind::Mpf) || after_marker == start + 2,
            "padded MPF marker cannot be safely rewritten"
        );

        Ok((end, kind))
    }
}

/// What the first image of a JPEG file says about its gain map.
#[derive(Default)]
struct Announced {
    /// Whether it says that it has one.
    is_hdr: bool,
    /// How long the gain map is.
    length: Option<u64>,
    /// Where the images begin that belong to it.
    places: Vec<u64>,
}

impl Announced {
    /// Remember what a segment of the first image says.
    fn note(&mut self, start: u64, marker: u8, data: &[u8], kind: &PieceKind) -> Result<()> {
        match kind {
            PieceKind::HdrXmp { lengths, .. } => {
                self.is_hdr = true;
                self.length = self.length.or(lengths.gain_map);
            }

            PieceKind::Mpf => {
                let bytes = segment(marker, data)?;

                // A broken table leads to nothing here. Later it is an error.
                self.places = Mpf { start, bytes }.places().unwrap_or_default();
            }

            _ => self.is_hdr |= marker == 0xe2 && data.starts_with(ISO_GAIN_MAP),
        }

        Ok(())
    }

    /// Where the gain map of the first image begins, if it has one.
    ///
    /// Other images can lie before it, for example a preview or how far away everything is.
    /// So can a whole HDR photo, and its gain map shows what is on that photo.
    /// So the first image has to say that it has one. Without that no viewer looks for it.
    /// It can also have lost its own, so the search ends where another HDR photo begins.
    /// Its first image can be as long as the lost gain map was, so the length does not matter.
    fn gain_map(
        &self,
        reader: &mut dyn ReadSeek,
        mut start: u64,
        length: u64,
    ) -> Result<Option<u64>> {
        while let Some(image) = Image::at(reader, start, length)? {
            if image.is_first {
                break;
            }

            // Some programs tell of the gain map only in the picture before it.
            let is_announced = self.length == Some(image.end - start);
            let is_expected = self.is_hdr || self.places.contains(&start);

            if is_announced || (is_expected && image.is_gain_map) {
                return Ok(Some(start));
            }

            start = image.end;
        }

        Ok(None)
    }
}

/// Read the next marker of a JPEG file, and tell where it ends. Any number of `0xff` may lead it.
fn jpeg_marker(reader: &mut dyn ReadSeek, start: u64) -> Result<(u8, u64)> {
    anyhow::ensure!(
        read_exact::<1>(reader)?[0] == 0xff,
        "JPEG has unexpected data outside an image scan"
    );
    let mut marker = read_exact::<1>(reader)?[0];
    let mut end = start + 2;

    while marker == 0xff {
        marker = read_exact::<1>(reader)?[0];
        end += 1;
    }

    Ok((marker, end))
}

/// How many bytes belong to a marker, behind the two that say it. Some stand alone.
fn segment_size(reader: &mut dyn ReadSeek, marker: u8) -> Result<Option<u64>> {
    if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
        return Ok(None);
    }

    anyhow::ensure!(marker != 0, "JPEG has an escaped marker outside a scan");
    let length = u64::from(u16::from_be_bytes(read_exact::<2>(reader)?));

    length
        .checked_sub(2)
        .context("JPEG has an invalid segment length")
        .map(Some)
}

fn is_jpeg(reader: &mut dyn ReadSeek, start: u64, length: u64) -> Result<bool> {
    if start.checked_add(2).is_none_or(|end| end > length) {
        return Ok(false);
    }

    reader.seek(SeekFrom::Start(start))?;
    Ok(read_exact(reader)? == [0xff, 0xd8])
}

/// What decides whether an image in a JPEG file stays.
struct Image {
    end: u64,
    /// Whether it says about itself that it is a gain map.
    is_gain_map: bool,
    /// Whether it says that it is the first image of a photo.
    is_first: bool,
}

impl Image {
    /// Read the image that begins here, if there is one.
    fn at(reader: &mut dyn ReadSeek, start: u64, length: u64) -> Result<Option<Self>> {
        if !is_jpeg(reader, start, length)? {
            return Ok(None);
        }

        let mut position = start + 2;
        let mut is_gain_map = false;
        let mut has_gain_map = false;
        let mut has_table = false;

        loop {
            reader.seek(SeekFrom::Start(position))?;
            let (marker, after_marker) = jpeg_marker(reader, position)?;

            position = after_marker;

            if marker == JPEG_END {
                return Ok(Some(Self {
                    end: position,
                    is_gain_map,
                    // A gain map can tell the version of its description once more.
                    is_first: has_table || (has_gain_map && !is_gain_map),
                }));
            }

            let Some(size) = segment_size(reader, marker)? else {
                continue;
            };

            position = checked_end(after_marker, 2, size, length)?;

            if marker == JPEG_SCAN {
                position = scan_end(reader, position, length)?;
            } else if matches!(marker, 0xe0..=0xef | 0xfe) {
                let data = read_segment(reader, size)?;

                match role(marker, &data)? {
                    Some(Role::GainMap) => is_gain_map = true,
                    Some(Role::Picture) => has_gain_map = true,
                    None => {}
                }

                // A broken table counts, because nobody can tell what it leads to.
                has_table |= marker == 0xe2
                    && data.starts_with(b"MPF\0")
                    && has_mpf_index(&segment(marker, &data)?).unwrap_or(true);
            }
        }
    }
}

/// Which image of an HDR photo has such a segment. Most segments are in any other image as well.
fn role(marker: u8, data: &[u8]) -> Result<Option<Role>> {
    Ok(match marker {
        0xe1 => match data.strip_prefix(xmp::HEADER) {
            Some(packet) => xmp::role(packet)?,
            None => None,
        },

        0xe2 => data.strip_prefix(ISO_GAIN_MAP).map(|numbers| {
            if numbers.len() > ISO_VERSION_BYTES {
                Role::GainMap
            } else {
                Role::Picture
            }
        }),

        0xea if data.starts_with(APPLE_CURVE) => Some(Role::GainMap),

        0xfe if is_gain_map_comment(data) => Some(Role::GainMap),

        _ => None,
    })
}

fn checked_end(start: u64, overhead: u64, data: u64, length: u64) -> Result<u64> {
    let end = start
        .checked_add(overhead)
        .and_then(|end| end.checked_add(data))
        .context("image chunk length overflow")?;

    anyhow::ensure!(end <= length, "image has a truncated chunk or segment");
    Ok(end)
}

/// The length of the header of a GIF, with the colors for all its images.
fn gif_header(reader: &mut dyn ReadSeek) -> Result<u64> {
    let header = read_exact::<13>(reader)?;

    Ok(13 + gif_colors(header[10]))
}

const fn gif_colors(flags: u8) -> u64 {
    if flags & 0x80 == 0 {
        0
    } else {
        3 << ((flags & 7) + 1)
    }
}

fn read_segment(reader: &mut dyn ReadSeek, size: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();

    reader.take(size).read_to_end(&mut data)?;
    anyhow::ensure!(
        u64::try_from(data.len())? == size,
        "image has truncated metadata or container data"
    );

    Ok(data)
}

/// Keep only how a photo is turned, in the frame of its format.
///
/// The reader stands at the beginning of the EXIF data.
fn turn_kind(
    reader: &mut dyn ReadSeek,
    size: u64,
    frame: impl FnOnce(&[u8]) -> Result<Vec<u8>>,
) -> Result<PieceKind> {
    let start = reader.stream_position()?;
    let Some(clean) = exif::turned(reader, size)? else {
        return Ok(PieceKind::Drop);
    };

    reader.seek(SeekFrom::Start(start))?;

    if size == u64::try_from(clean.len())? && read_exact(reader)? == clean {
        return Ok(PieceKind::Keep);
    }

    Ok(PieceKind::Replace(frame(&clean)?))
}

/// Keep only the `clean` part of a segment.
fn clean_kind(marker: u8, data: &[u8], clean: &[u8]) -> Result<PieceKind> {
    Ok(if clean == data {
        PieceKind::Keep
    } else {
        PieceKind::Replace(segment(marker, clean)?)
    })
}

/// Whether viewers need a chunk of a PNG file that they may ignore.
///
/// Such names begin with a small letter. All others are parts of the picture itself.
fn is_needed_in_png(name: &[u8]) -> bool {
    matches!(
        name,
        // What shines through, and the size of a pixel.
        b"tRNS" | b"bKGD" | b"pHYs"
            // Colors, with the names that two of them had in a draft.
            | b"sBIT" | b"cHRM" | b"gAMA" | b"sRGB" | b"iCCP" | b"cICP"
            | b"mDCV" | b"mDCv" | b"cLLI" | b"cLLi"
            // Animations.
            | b"acTL" | b"fcTL" | b"fdAT"
            // The gain map of Android.
            | b"gmAP" | b"gdAT"
    )
}

/// The checksum behind every chunk of a PNG file, for a few bytes.
fn png_checksum(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |checksum, byte| {
        (0..8).fold(checksum ^ u32::from(*byte), |checksum, _| {
            (checksum >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(checksum & 1))
        })
    })
}

/// What stays of a segment that a decoder can do without.
///
/// Any program may write its own. Only those stay that viewers are known to need.
fn note_kind(marker: u8, data: &[u8]) -> Result<PieceKind> {
    let is_needed = match marker {
        0xe0 if data.starts_with(b"JFIF\0") && data.len() >= JFIF_BYTES => {
            // Apple writes with these letters that there are more images behind this one.
            // Anything else is a small picture, which can show what was cut away from the large one.
            let has_more = data[JFIF_BYTES..].starts_with(b"AMPF");
            let more: &[u8] = if has_more { b"AMPF" } else { b"" };
            let clean = [&data[..JFIF_BYTES - 2], &[0, 0], more].concat();

            return clean_kind(marker, data, &clean);
        }

        // How the colors are stored.
        0xee if data.starts_with(b"Adobe") && data.len() >= ADOBE_BYTES => {
            return clean_kind(marker, data, &data[..ADOBE_BYTES]);
        }

        0xe1 => return photo_kind(data),

        0xe2 if data.starts_with(b"MPF\0") => return Ok(PieceKind::Mpf),

        // Colors, and how ISO 21496-1 describes a gain map.
        0xe2 => data.starts_with(b"ICC_PROFILE\0") || data.starts_with(ISO_GAIN_MAP),

        0xea => data.starts_with(APPLE_CURVE),

        0xfe => is_gain_map_comment(data),

        _ => false,
    };

    Ok(if is_needed {
        PieceKind::Keep
    } else {
        PieceKind::Drop
    })
}

/// What stays of EXIF and XMP. A segment has less than 64 KiB.
fn photo_kind(data: &[u8]) -> Result<PieceKind> {
    if let Some(tiff) = data.strip_prefix(exif::HEADER) {
        return turn_kind(&mut Cursor::new(tiff), u64::try_from(tiff.len())?, |turn| {
            segment(0xe1, &[exif::HEADER, turn].concat())
        });
    }

    let Some(packet) = data.strip_prefix(xmp::HEADER) else {
        return Ok(PieceKind::Drop);
    };

    Ok(match xmp::rest(packet)? {
        Rest::Nothing => PieceKind::Drop,

        Rest::All(lengths) => PieceKind::HdrXmp {
            lengths,
            clean: None,
        },

        Rest::Part(xml, lengths) => PieceKind::HdrXmp {
            lengths,
            clean: Some(segment(0xe1, &[xmp::HEADER, xml.as_bytes()].concat())?),
        },
    })
}

fn segment(marker: u8, data: &[u8]) -> Result<Vec<u8>> {
    let length = u16::try_from(data.len() + 2).context("a JPEG segment is too long")?;

    Ok([&[0xff, marker], &length.to_be_bytes()[..], data].concat())
}

/// Whether a comment is the one that libultrahdr puts into every gain map.
///
/// Another part of the file tells the length of the gain map, so it has to stay in there.
/// It says nothing about the user, and a comment with anything else in it is not the one.
fn is_gain_map_comment(comment: &[u8]) -> bool {
    if comment.len() > MAX_ENCODER_COMMENT_BYTES {
        return false;
    }

    let is_version = |text: &str| {
        text.bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    };

    std::str::from_utf8(comment)
        .ok()
        .and_then(|text| text.strip_prefix("Source: google libuhdr v"))
        .and_then(|text| text.strip_suffix(", Attrib: GainMap Image"))
        .and_then(|text| text.split_once(", Coder: libjpeg v"))
        .is_some_and(|(library, coder)| is_version(library) && is_version(coder))
}

fn scan_end(reader: &mut dyn ReadSeek, start: u64, length: u64) -> Result<u64> {
    reader.seek(SeekFrom::Start(start))?;
    let mut buffer = [0; 1024];
    let mut position = start;
    let mut marker_start = None;

    while position < length {
        let count = usize::try_from((length - position).min(u64::try_from(buffer.len())?))?;

        reader.read_exact(&mut buffer[..count])?;

        for (index, byte) in buffer[..count].iter().copied().enumerate() {
            if let Some(candidate) = marker_start {
                match byte {
                    0xff => {}
                    0x00 | 0xd0..=0xd7 => marker_start = None,
                    _ => return Ok(candidate),
                }
            } else if byte == 0xff {
                marker_start = Some(position + u64::try_from(index)?);
            }
        }

        position += u64::try_from(count)?;
    }

    bail!("JPEG image scan has no end marker")
}

fn removed_before(reader: &mut dyn ReadSeek, length: u64, cutoff: u64) -> Result<u64> {
    let mut pieces = Pieces::new(MetadataFormat::Jpeg, length);
    let mut removed = 0;

    while let Some(piece) = pieces.next(reader)? {
        if piece.start >= cutoff {
            break;
        }

        if piece.substitute().is_some() {
            anyhow::ensure!(piece.end <= cutoff, "MPF reference points inside metadata");
            removed += piece.removed()?;
        }
    }

    Ok(removed)
}

/// Whether what begins here is in a part of the file that goes.
fn is_dropped(reader: &mut dyn ReadSeek, length: u64, start: u64) -> Result<bool> {
    let mut pieces = Pieces::new(MetadataFormat::Jpeg, length);

    while let Some(piece) = pieces.next(reader)? {
        if piece.end > start {
            return Ok(matches!(piece.kind, PieceKind::Drop));
        }
    }

    Ok(true)
}

fn jpeg_end(reader: &mut dyn ReadSeek, length: u64, start: u64) -> Result<u64> {
    let image = Image::at(reader, start, length)?
        .context("MPF image reference does not point to a JPEG image")?;

    Ok(image.end)
}

/// Where the entries of an MPF table stand, and how many there are.
fn mpf_entries(bytes: &[u8]) -> Result<(usize, usize, bool)> {
    let (ifd, count, little) = mpf_directory(bytes)?;
    let mut entries = None;

    for index in 0..count {
        let tag = ifd
            .checked_add(2 + index * 12)
            .context("MPF directory overflow")?;

        if read_u16(bytes, tag, little)? == 0xb002 {
            anyhow::ensure!(
                read_u16(bytes, tag + 2, little)? == 7,
                "MPF entry table has an invalid type"
            );
            let size = usize::try_from(read_u32(bytes, tag + 4, little)?)?;

            anyhow::ensure!(
                size % 16 == 0 && size / 16 <= MAX_MPF_IMAGES,
                "MPF image count exceeds the supported safe limit"
            );
            let offset = MPF_TIFF + usize::try_from(read_u32(bytes, tag + 8, little)?)?;

            anyhow::ensure!(
                offset
                    .checked_add(size)
                    .is_some_and(|end| end <= bytes.len()),
                "MPF entry table is truncated"
            );
            entries = Some((offset, size / 16, little));
        }
    }

    entries.context("MPF entry table is missing")
}

impl Mpf {
    /// Where the image of an entry begins in the file. The first one has no offset.
    fn image_start(&self, entry: usize, little: bool) -> Result<u64> {
        let offset = read_u32(&self.bytes, entry + 8, little)?;

        Ok(if offset == 0 {
            0
        } else {
            self.start + u64::try_from(MPF_TIFF)? + u64::from(offset)
        })
    }

    /// Where all the images begin that the table leads to.
    fn places(&self) -> Result<Vec<u64>> {
        let (offset, count, little) = mpf_entries(&self.bytes)?;

        (0..count)
            .map(|index| self.image_start(offset + index * 16, little))
            .collect()
    }
}

/// Write the new places and lengths of the images that stay into the table.
fn repair_mpf(reader: &mut dyn ReadSeek, length: u64, mpf: &mut Mpf) -> Result<()> {
    let (offset, count, little) = mpf_entries(&mpf.bytes)?;
    // This matters only if the table stays. But it can lie on its own directory, so look at it
    // before the first entry is written.
    let is_known = validate_mpf_index(&mpf.bytes);
    let tiff_position = mpf.start + u64::try_from(MPF_TIFF)?;
    let new_tiff = tiff_position - removed_before(reader, length, tiff_position)?;
    let places = mpf.places()?;
    let mut kept = 0;

    for (index, start) in places.iter().copied().enumerate() {
        let entry = offset + index * 16;

        if places[..index].contains(&start) {
            // One entry is enough for an image. Anything could be in the others.
            continue;
        }

        if is_dropped(reader, length, start)? {
            anyhow::ensure!(
                Image::at(reader, start, length)?.is_none_or(|image| !image.is_gain_map),
                "the gain map does not follow the picture"
            );

            continue;
        }

        let end = jpeg_end(reader, length, start)?;
        let new_start = start - removed_before(reader, length, start)?;
        let new_end = end - removed_before(reader, length, end)?;
        let new_offset = if start == 0 {
            0
        } else {
            u32::try_from(
                new_start
                    .checked_sub(new_tiff)
                    .context("MPF image precedes its table")?,
            )?
        };
        let new_entry = offset + kept * 16;

        mpf.bytes.copy_within(entry..entry + 16, new_entry);
        write_u32(
            &mut mpf.bytes,
            new_entry + 4,
            u32::try_from(new_end - new_start)?,
            little,
        );
        write_u32(&mut mpf.bytes, new_entry + 8, new_offset, little);
        kept += 1;
    }

    if kept < 2 {
        // It leads to nothing but the picture itself.
        mpf.bytes.clear();

        return Ok(());
    }

    is_known?;

    if kept < count {
        shorten_mpf(&mut mpf.bytes, kept)?;
    }

    Ok(())
}

/// Leave only the first entries of an MPF table that [`validate_mpf_index`] accepts.
fn shorten_mpf(bytes: &mut [u8], images: usize) -> Result<()> {
    let (offset, count, little) = mpf_entries(bytes)?;
    let (ifd, tags, _) = mpf_directory(bytes)?;

    bytes[offset + images * 16..offset + count * 16].fill(0);

    for entry in 0..images {
        // Here an entry names others by their number, which can be another one now.
        bytes[offset + entry * 16 + 12..][..4].fill(0);
    }

    for tag in (0..tags).map(|index| ifd + 2 + index * 12) {
        match read_u16(bytes, tag, little)? {
            0xb001 => write_u32(bytes, tag + 8, u32::try_from(images)?, little),
            0xb002 => write_u32(bytes, tag + 4, u32::try_from(images * 16)?, little),
            _ => {}
        }
    }

    Ok(())
}

/// Whether an MPF segment has the table of all images.
///
/// Only that of the first image has it. The others only tell their number.
fn has_mpf_index(bytes: &[u8]) -> Result<bool> {
    let (ifd, count, little) = mpf_directory(bytes)?;

    (0..count).try_fold(false, |found, index| {
        let tag = read_u16(bytes, ifd + 2 + index * 12, little)?;

        Ok(found || matches!(tag, 0xb001 | 0xb002))
    })
}

fn mpf_directory(bytes: &[u8]) -> Result<(usize, usize, bool)> {
    anyhow::ensure!(bytes.len() >= MPF_TIFF + 8, "MPF TIFF header is truncated");
    let little = match &bytes[MPF_TIFF..MPF_TIFF + 4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => bail!("MPF TIFF header is invalid"),
    };
    let ifd = MPF_TIFF + usize::try_from(read_u32(bytes, MPF_TIFF + 4, little)?)?;
    let count = usize::from(read_u16(bytes, ifd, little)?);

    anyhow::ensure!(
        ifd.checked_add(2 + count * 12 + 4)
            .is_some_and(|end| end <= bytes.len()),
        "MPF directory is truncated"
    );
    Ok((ifd, count, little))
}

/// Check that the table of all images has only parts that are known.
///
/// It has its version, the number of images and their entries, and around them only zeros.
/// Such zeros are where [`shorten_mpf`] has taken entries away.
/// The entries can still have anything in them.
/// Because of that, [`repair_mpf`] leaves only one for each image that stays.
fn validate_mpf_index(bytes: &[u8]) -> Result<()> {
    let (ifd, count, little) = mpf_directory(bytes)?;
    let (entries, images, _) = mpf_entries(bytes)?;
    let next = ifd + 2 + count * 12;
    let mut seen = Vec::with_capacity(count);

    for index in 0..count {
        let tag = ifd + 2 + index * 12;
        let name = read_u16(bytes, tag, little)?;
        let valid = match name {
            0xb000 => {
                read_u16(bytes, tag + 2, little)? == 7
                    && read_u32(bytes, tag + 4, little)? == 4
                    && &bytes[tag + 8..tag + 12] == b"0100"
            }

            0xb001 => {
                read_u16(bytes, tag + 2, little)? == 4
                    && read_u32(bytes, tag + 4, little)? == 1
                    && usize::try_from(read_u32(bytes, tag + 8, little)?)? == images
            }

            0xb002 => true,

            _ => false,
        };

        anyhow::ensure!(
            valid && !seen.contains(&name),
            "JPEG MP Index table has unsupported fields or values"
        );
        seen.push(name);
    }

    let mut parts = [
        0..MPF_TIFF + 8,
        ifd..next + 4,
        entries..entries + images * 16,
        bytes.len()..bytes.len(),
    ];
    let mut position = 0;

    parts.sort_by_key(|part| part.start);

    for part in parts {
        // There is no such slice if a part begins before the last one ends.
        anyhow::ensure!(
            bytes
                .get(position..part.start)
                .is_some_and(|between| between.iter().all(|byte| *byte == 0)),
            "JPEG MP Index table has unknown contents, or parts that overlap"
        );
        position = part.end;
    }

    anyhow::ensure!(
        read_u32(bytes, next, little)? == 0,
        "JPEG MP Index table leads to another directory"
    );
    Ok(())
}

fn validate_mpf_attributes(bytes: &[u8], image_number: usize) -> Result<()> {
    let (ifd, count, little) = mpf_directory(bytes)?;

    // Only retain the standard version and this image's ordinal. Reject opaque
    // fields, padding and linked directories rather than retaining identifying data.
    anyhow::ensure!(
        image_number > 1
            && image_number <= MAX_MPF_IMAGES
            && ifd == 16
            && count == 2
            && bytes.len() == ifd + 2 + count * 12 + 4
            && read_u32(bytes, ifd + 2 + count * 12, little)? == 0,
        "JPEG MP Attribute table has unsupported fields or directories"
    );
    let mut version = false;
    let mut individual_number = false;

    for index in 0..count {
        let tag = ifd + 2 + index * 12;
        let valid = match read_u16(bytes, tag, little)? {
            0xb000 if !version => {
                version = true;
                read_u16(bytes, tag + 2, little)? == 7
                    && read_u32(bytes, tag + 4, little)? == 4
                    && &bytes[tag + 8..tag + 12] == b"0100"
            }

            0xb101 if !individual_number => {
                individual_number = true;
                read_u16(bytes, tag + 2, little)? == 4
                    && read_u32(bytes, tag + 4, little)? == 1
                    && usize::try_from(read_u32(bytes, tag + 8, little)?)? == image_number
            }

            _ => false,
        };

        anyhow::ensure!(
            valid,
            "JPEG MP Attribute table has unsupported fields or values"
        );
    }

    Ok(())
}

fn read_u16(bytes: &[u8], position: usize, little: bool) -> Result<u16> {
    let bytes: [u8; 2] = bytes
        .get(position..position + 2)
        .context("MPF directory is truncated")?
        .try_into()?;

    Ok(if little {
        u16::from_le_bytes(bytes)
    } else {
        u16::from_be_bytes(bytes)
    })
}

fn read_u32(bytes: &[u8], position: usize, little: bool) -> Result<u32> {
    let bytes: [u8; 4] = bytes
        .get(position..position + 4)
        .context("MPF directory is truncated")?
        .try_into()?;

    Ok(if little {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    })
}

fn write_u32(bytes: &mut [u8], position: usize, value: u32, little: bool) {
    bytes[position..position + 4].copy_from_slice(&if little {
        value.to_le_bytes()
    } else {
        value.to_be_bytes()
    });
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod tests;
