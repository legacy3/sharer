//! Videos that hold nothing about whoever made them, as the recordings of `ShareR`.

use std::io::{Cursor, SeekFrom};

use anyhow::Result;

use super::{BufferedImage, MetadataFormat, ReadSeek, prepare, read_exact, read_segment};

/// Tells the box with the picture of a recording from the boxes of other programs.
pub const RECORDING_COVER_ID: [u8; 16] = [
    0x6b, 0x1e, 0x0d, 0x92, 0x4f, 0x3a, 0x4c, 0x57, 0x9d, 0x28, 0xe1, 0x70, 0x5a, 0xb3, 0xc6, 0x14,
];

type Kind = [u8; 4];

/// Stands for the file itself, in which the outermost boxes are.
const FILE: Kind = [0; 4];
/// Only the pictures are larger. The first of them can be in a box of its own as well.
const LARGEST: u64 = 8 * 1024 * 1024;
/// What `FFmpeg` writes about the only track of a recording. Phones and cameras name theirs.
const PICTURES: &[u8] = b"\0\0\0\0\0\0\0\0vide\0\0\0\0\0\0\0\0\0\0\0\0VideoHandler\0";
/// The same for the list with the program that wrote the file.
const PROGRAM: &[u8] = b"\0\0\0\0\0\0\0\0mdirappl\0\0\0\0\0\0\0\0\0";
/// The name of that program, before its version. The numbers say that it is a text.
const NAME: &[u8] = b"\0\0\0\x01\0\0\0\0Lavf";

/// One, as the matrix below writes it, and in its last place.
const ONE: u32 = 1 << 16;
const LAST: u32 = 1 << 30;
/// What stands in `mvhd`: no date, no length, and that nothing is turned or moved.
const MOVIE: [u32; 25] = [
    0, 0, 0, 1000, 0, ONE, 0x100_0000, 0, 0, ONE, 0, 0, 0, ONE, 0, 0, 0, LAST, 0, 0, 0, 0, 0, 0, 2,
];
/// The same in `tkhd` for the only track.
const TRACK: [u32; 19] = [
    3, 0, 0, 1, 0, 0, 0, 0, 0, 0, ONE, 0, 0, 0, ONE, 0, 0, 0, LAST,
];

/// What a box holds.
enum Content {
    /// Other boxes, after this many bytes.
    Boxes(u64),
    /// Only bytes that are known.
    Bytes,
    /// The pictures themselves, if the fragment in front of them lists them.
    Pictures,
}

/// What a file has told about its pictures so far.
#[derive(Default)]
struct Told {
    /// Whether it has named the encoder that `ShareR` uses.
    has_encoder: bool,
    /// How large a picture of this fragment is if its list does not say it.
    usual_size: u32,
    /// How many bytes come next that are listed as pictures. Nothing if none may come.
    listed: Option<u64>,
}

impl Told {
    /// Take in a box that is known, or what comes before the boxes in it.
    fn add(&mut self, kind: Kind, bytes: &[u8]) {
        match &kind {
            b"avc1" => self.has_encoder = true,

            b"moof" => {
                self.usual_size = 0;
                self.listed = self.has_encoder.then_some(0);
            }

            b"tfhd" => {
                if let Some([_, _, _, size, ..]) = numbers_in(bytes).as_deref() {
                    self.usual_size = *size;
                }
            }

            b"trun" => {
                let more = numbers_in(bytes).and_then(|list| length_of(&list, self.usual_size));

                self.listed = self
                    .listed
                    .zip(more)
                    .and_then(|(listed, more)| listed.checked_add(more));
            }

            // Pictures would not stand right behind their fragment.
            b"ftyp" | b"moov" | b"uuid" => self.listed = None,

            _ => {}
        }
    }
}

/// The content of a box that `FFmpeg` writes into a recording. Nothing for all others.
fn content(parent: Kind, kind: Kind) -> Option<Content> {
    Some(match (&parent, &kind) {
        (&FILE, b"moov" | b"moof")
        | (b"moov", b"trak" | b"mvex" | b"udta")
        | (b"trak", b"mdia")
        | (b"mdia", b"minf")
        | (b"minf", b"dinf" | b"stbl")
        | (b"meta", b"ilst")
        | (b"ilst", b"\xa9too")
        | (b"moof", b"traf") => Content::Boxes(0),
        // A version and flags come first, and then how many boxes there are.
        (b"udta", b"meta") => Content::Boxes(4),
        (b"stbl", b"stsd") => Content::Boxes(8),
        (b"stsd", b"avc1") => Content::Boxes(78),
        (&FILE, b"ftyp" | b"uuid")
        | (b"moov", b"mvhd")
        | (b"trak", b"tkhd")
        | (b"mdia", b"mdhd" | b"hdlr")
        | (b"minf", b"vmhd")
        | (b"dinf", b"dref")
        | (b"stbl", b"stts" | b"stsc" | b"stsz" | b"stco")
        | (b"avc1", b"avcC" | b"colr")
        | (b"mvex", b"trex")
        | (b"meta", b"hdlr")
        | (b"\xa9too", b"data")
        | (b"moof", b"mfhd")
        | (b"traf", b"tfhd" | b"tfdt" | b"trun") => Content::Bytes,
        (&FILE, b"mdat") => Content::Pictures,
        _ => return None,
    })
}

/// Whether these bytes of a box could be those of a recording.
///
/// They are all of it, or what comes before the boxes in it.
/// They are the same from `FFmpeg` 5.1, the oldest that can make a recording, to 9.0.
fn is_usual(kind: Kind, bytes: &[u8]) -> bool {
    match &kind {
        b"ftyp" => bytes == b"iso5\0\0\x02\0iso5iso6mp41",
        b"hdlr" => bytes == PICTURES || bytes == PROGRAM,
        // The pictures are in this file. A place somewhere else would have a name.
        b"dref" => bytes == b"\0\0\0\0\0\0\0\x01\0\0\0\x0curl \0\0\0\x01",
        b"avc1" => is_kind_of_pictures(bytes),
        b"avcC" => is_setup(bytes),
        // BT.709 with the curve of sRGB. Older recordings do not tell their colors.
        b"colr" => bytes == b"nclx\0\x01\0\x0d\0\x01\0",
        b"data" => bytes.strip_prefix(NAME).is_some_and(is_version),
        b"uuid" => is_cover(bytes),
        _ => has_usual_numbers(kind, bytes),
    }
}

/// Whether a box holds the numbers of a recording, and nothing else.
///
/// Only those can be any number that tell how large the pictures are, and when they are shown.
fn has_usual_numbers(kind: Kind, bytes: &[u8]) -> bool {
    let Some(numbers) = numbers_in(bytes) else {
        return false;
    };
    let numbers = numbers.as_slice();

    match &kind {
        b"mvhd" => numbers == MOVIE,
        // The width and the height follow.
        b"tkhd" => numbers.len() == TRACK.len() + 2 && numbers.starts_with(&TRACK),
        // Into how many parts a second is divided, and that no language is known.
        b"mdhd" => matches!(numbers, [0, 0, 0, _, 0, 0x55c4_0000]),
        b"vmhd" => numbers == [1, 0, 0],
        b"meta" => numbers == [0],
        // There is one kind of pictures. All of them are in the fragments, so the lists are empty.
        b"stsd" => numbers == [0, 1],
        b"stts" | b"stsc" | b"stco" => numbers == [0, 0],
        b"stsz" => numbers == [0, 0, 0],
        b"trex" => numbers == [0, 1, 1, 0, 0, 0],
        // Which fragment it is, how long its pictures stay, how large they are, and when it begins.
        b"mfhd" => matches!(numbers, [0, _]),
        b"tfhd" => matches!(numbers, [0x0002_0038, 1, _, _, 0x0101_0000]),
        b"tfdt" => matches!(numbers, [0x0100_0000, _, _]),
        b"trun" => length_of(numbers, 0).is_some(),
        // Everything else has only other boxes.
        _ => numbers.is_empty(),
    }
}

/// The numbers that these bytes are. Nothing if some are left over.
fn numbers_in(bytes: &[u8]) -> Option<Vec<u32>> {
    let (numbers, []) = bytes.as_chunks::<4>() else {
        return None;
    };

    Some(numbers.iter().copied().map(u32::from_be_bytes).collect())
}

/// How many bytes the pictures take that are in this list of a fragment.
///
/// Returns nothing if it is no such list, or if something stands behind it.
fn length_of(numbers: &[u32], usual_size: u32) -> Option<u64> {
    let [flags, count, list @ ..] = numbers else {
        return None;
    };
    // The flags tell which numbers there are, first for all pictures, and then for each.
    let first = usize::try_from((flags & 0x005).count_ones()).ok()?;
    let each = usize::try_from((flags & 0x700).count_ones()).ok()?;
    let pictures = list.get(first..)?;

    if flags & !0x705 != 0
        || Some(pictures.len()) != each.checked_mul(usize::try_from(*count).ok()?)
    {
        return None;
    }

    if flags & 0x200 == 0 {
        return Some(u64::from(usual_size) * u64::from(*count));
    }

    // How long a picture stays is in front of its size.
    let sizes = pictures.iter().skip(usize::from(flags & 0x100 != 0));

    Some(sizes.step_by(each).copied().map(u64::from).sum())
}

/// Whether this tells the size of the pictures, and the encoder that `ShareR` uses.
fn is_kind_of_pictures(bytes: &[u8]) -> bool {
    bytes.len() == 78
        && bytes.starts_with(b"\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0")
        // The width and the height are in between.
        && bytes[28..42] == *b"\0H\0\0\0H\0\0\0\0\0\0\0\x01"
        && is_encoder(&bytes[42..74])
        && bytes.ends_with(b"\0\x18\xff\xff")
}

/// Whether this is a version of `FFmpeg` like "61.3.100", and nothing else.
fn is_version(text: &[u8]) -> bool {
    let is_number =
        |part: &[u8]| (1..=3).contains(&part.len()) && part.iter().all(u8::is_ascii_digit);

    text.split(|byte| *byte == b'.').count() == 3 && text.split(|byte| *byte == b'.').all(is_number)
}

/// Whether a field has the name of the encoder that `ShareR` asks `FFmpeg` for.
///
/// It begins with the length of the name, and ends with zeros.
fn is_encoder(field: &[u8]) -> bool {
    let Some((length, text)) = field.split_first() else {
        return false;
    };
    let Some((name, rest)) = text.split_at_checked(usize::from(*length)) else {
        return false;
    };

    name.strip_prefix(b"Lavc")
        .and_then(|name| name.strip_suffix(b" libx264"))
        .is_some_and(is_version)
        && rest.iter().all(|byte| *byte == 0)
}

/// Whether this is only what a decoder has to know before the first picture.
fn is_setup(bytes: &[u8]) -> bool {
    /// It takes less than 50 bytes, whatever the size of the pictures is.
    const LONGEST: usize = 64;

    let [1, _, _, _, 0xff, 0xe1, rest @ ..] = bytes else {
        return false;
    };
    // One set of rules is for the whole film, and one for the pictures.
    let end = after_rules(rest, 0x67).and_then(|rest| after_rules(rest.strip_prefix(&[1])?, 0x68));

    // The end says how colors are stored: with 8 bits, and at half the size of the picture.
    bytes.len() <= LONGEST && end == Some(b"\xfd\xf8\xf8\0")
}

/// What follows such a set of rules, which has its length in front.
fn after_rules(bytes: &[u8], kind: u8) -> Option<&[u8]> {
    let (length, rest) = bytes.split_first_chunk()?;
    let (rules, rest) = rest.split_at_checked(u16::from_be_bytes(*length).into())?;

    (rules.first() == Some(&kind)).then_some(rest)
}

/// Whether this is the first picture once more, as `src/recording/cover.rs` writes it.
fn is_cover(bytes: &[u8]) -> bool {
    // The length and the size of the film, and at the end how to find the box from there.
    let still = bytes
        .strip_prefix(&RECORDING_COVER_ID)
        .and_then(|rest| rest.strip_suffix(&RECORDING_COVER_ID))
        .and_then(|rest| rest.get(12..rest.len().checked_sub(4)?));

    // Nothing would have to be removed from it.
    still.is_some_and(|still| {
        u64::try_from(still.len())
            .map_err(Into::into)
            .and_then(|length| prepare(&mut Cursor::new(still), length, MetadataFormat::Jpeg))
            .is_ok_and(|cleaned| !cleaned.changed)
    })
}

/// Whether an MP4 file consists only of what a recording of `ShareR` consists of.
///
/// Such a file tells no place, no time, and no device, whoever made it.
/// Everything that is not known here can tell something.
pub(in crate::upload) fn tells_nothing(reader: &mut dyn ReadSeek, length: u64) -> Result<bool> {
    let result = is_plain(&mut BufferedImage::new(reader)?, length);

    reader.seek(SeekFrom::Start(0))?;
    result
}

fn is_plain(reader: &mut dyn ReadSeek, length: u64) -> Result<bool> {
    // The boxes that are being read, and where they end. The table allows only a few levels.
    let mut open = vec![(FILE, length)];
    let mut told = Told::default();
    let mut position = 0;

    while let Some(&(parent, end)) = open.last() {
        if position == end {
            open.pop();
            continue;
        }

        reader.seek(SeekFrom::Start(position))?;
        let Some((kind, start, next)) = read_box(reader, position, end)? else {
            return Ok(false);
        };
        let (head, has_boxes) = match content(parent, kind) {
            Some(Content::Boxes(head)) => (head, true),

            Some(Content::Bytes) => (next - start, false),

            Some(Content::Pictures) => {
                // Nobody looks into them, so something else must not pass for them.
                if told.listed.take() != Some(next - start) {
                    return Ok(false);
                }

                position = next;
                continue;
            }

            None => return Ok(false),
        };

        if head > LARGEST || head > next - start {
            return Ok(false);
        }

        let bytes = read_segment(reader, head)?;

        if !is_usual(kind, &bytes) {
            return Ok(false);
        }

        told.add(kind, &bytes);
        position = start + head;

        if has_boxes {
            open.push((kind, next));
        }
    }

    Ok(true)
}

/// The kind of the box at `position`, where its content starts, and where it ends.
///
/// Returns nothing if there is no complete box before `end`.
fn read_box(
    reader: &mut dyn ReadSeek,
    position: u64,
    end: u64,
) -> Result<Option<(Kind, u64, u64)>> {
    if end - position < 8 {
        return Ok(None);
    }

    let mut start = position + 8;
    let mut size = u64::from(u32::from_be_bytes(read_exact(reader)?));
    let kind = read_exact(reader)?;

    if size == 1 && end - start >= 8 {
        start += 8;
        size = u64::from_be_bytes(read_exact(reader)?);
    }

    Ok(position
        .checked_add(size)
        .filter(|next| (start..=end).contains(next))
        .map(|next| (kind, start, next)))
}

#[cfg(test)]
mod tests;
