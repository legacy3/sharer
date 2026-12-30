//! Photos and videos whose metadata `ShareR` cannot remove.

use std::{
    error::Error as StdError,
    io::{self, ErrorKind},
};

/// A photo or a video that would take its metadata along.
///
/// Its path to a host leads only over somebody who has decided that.
#[derive(Debug, thiserror::Error)]
pub enum MetadataStays {
    /// `ShareR` does not know how to clean such files.
    #[error("ShareR cannot remove metadata from {0} files")]
    Format(&'static str),

    /// It knows how, but this one is damaged or built in an unusual way.
    /// Or only its name says that it is a photo or a video.
    #[error("ShareR cannot remove metadata from this {format} file")]
    File {
        format: &'static str,
        #[source]
        reason: Box<dyn StdError + Send + Sync>,
    },
}

/// Say in words for the user why a file could not be cleaned.
///
/// A drive that fails says nothing about the file, so this error stays as it is.
pub(super) fn explain(format: &'static str, reason: anyhow::Error) -> anyhow::Error {
    let is_about_the_file = reason
        .chain()
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .all(|cause| cause.kind() == ErrorKind::UnexpectedEof);

    if is_about_the_file {
        let reason = reason.into();

        MetadataStays::File { format, reason }.into()
    } else {
        reason
    }
}

/// As much of a file as tells what it is.
///
/// The last of these bytes begins the third packet of a video from a camcorder.
pub(super) const HEADER_BYTES: usize = 4 + 2 * 192 + 1;

/// Beginnings of files that can tell where, when, and with what they were taken.
const SIGNATURES: [(&[u8], &str); 27] = [
    // Raw photos of most cameras are TIFF files as well.
    (b"II*\0", "TIFF"),
    (b"MM\0*", "TIFF"),
    (b"II+\0", "TIFF"),
    (b"MM\0+", "TIFF"),
    (b"II\xbc", "JPEG XR"),
    (b"IIRO", "ORF"),
    (b"IIRS\x08\0", "ORF"),
    (b"MMOR\0", "ORF"),
    (b"IIU\0", "RW2"),
    (b"FUJIFILM", "RAF"),
    (b"II\x1a\0\0\0HEAPCCDR", "CRW"),
    (b"FOVb", "X3F"),
    (b"\0MRM", "MRW"),
    (b"\0\0\0\x0cJXL ", "JPEG XL"),
    (b"\xff\x0a", "JPEG XL"),
    (b"\0\0\0\x0cjP  ", "JPEG 2000"),
    (b"\xff\x4f\xff\x51", "JPEG 2000"),
    (b"8BPS", "PSD"),
    // They begin with a text, so their name alone would not tell them from a source.
    (b"#?RADIANCE", "Radiance HDR"),
    (b"#?RGBE", "Radiance HDR"),
    (b"\x1aE\xdf\xa3", "MKV and WebM"),
    (b"\0\0\x01\xba", "MPEG"),
    (b"\0\0\x01\xb3", "MPEG"),
    (b"\x30\x26\xb2\x75\x8e\x66\xcf\x11", "WMV"),
    (b"FLV\x01", "FLV"),
    (b".RMF\0", "RealMedia"),
    (b"\x06\x0e\x2b\x34\x02\x05\x01\x01", "MXF"),
];

/// The name of the format, or nothing if these bytes are of no such file.
pub(super) fn format(header: &[u8; HEADER_BYTES]) -> Option<&'static str> {
    SIGNATURES
        .iter()
        .find(|(signature, _)| header.starts_with(signature))
        .map(|(_, name)| *name)
        .or_else(|| boxed_format(header))
        .or_else(|| mixed_format(header))
        .or_else(|| is_in_packets(header).then_some("MPEG"))
}

/// What a name promises whose content [`format`] does not know.
pub(super) fn claimed(mime: &str, content: &[u8]) -> Option<MetadataStays> {
    match mime {
        "image/svg+xml" => Some(MetadataStays::Format("SVG")),

        // Programs write no metadata into the first two. The third is the type of sound as well,
        // for example of .mpa and .mod, and `format` knows the videos.
        "image/bmp" | "image/x-icon" | "video/mpeg" => None,

        // The names of videos are those of sources as well, for example of TypeScript, and some
        // pictures are sources themselves, for example .xpm.
        _ if is_text(content) || is_utf_16(content) => None,

        _ => [("image/", "image"), ("video/", "video")]
            .into_iter()
            .find(|(kind, _)| mime.starts_with(kind))
            .map(|(_, format)| MetadataStays::File {
                format,
                reason: "its format is unknown".into(),
            }),
    }
}

/// Formats that hold plain sound as well as videos.
///
/// The streams of an Ogg file say at its beginning what they are, and sound can be the first.
fn mixed_format(header: &[u8; HEADER_BYTES]) -> Option<&'static str> {
    let theora = b"\x80theora";

    if header.starts_with(b"RIFF") && &header[8..12] == b"AVI " {
        Some("AVI")
    } else if header.starts_with(b"OggS")
        && header.windows(theora.len()).any(|bytes| bytes == theora)
    {
        Some("Ogg video")
    } else {
        None
    }
}

/// Whether this is a video of a camcorder, a dashcam, or a television.
///
/// It consists of packets, and each begins with a `G`. Camcorders put the time in front of it.
fn is_in_packets(header: &[u8; HEADER_BYTES]) -> bool {
    [(0, 188), (4, 192)].into_iter().any(|(first, length)| {
        (0..3).all(|packet| header[first + packet * length] == b'G')
            // The lines of a table can have the same letter in the same places.
            && !is_text(&header[..=first + 2 * length])
    })
}

/// A text can hold the escapes that give it colors in a terminal.
fn is_text(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|byte| !byte.is_ascii_control() || byte.is_ascii_whitespace() || *byte == 0x1b)
}

/// Windows `PowerShell` writes such texts, which begin with a mark.
fn is_utf_16(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff")
}

/// Formats that consist of boxes, each with its length and then its kind.
fn boxed_format(header: &[u8; HEADER_BYTES]) -> Option<&'static str> {
    // The length of a first box is no letter, unlike the beginning of a text.
    if header[0].is_ascii_graphic() || header[0].is_ascii_whitespace() {
        return None;
    }

    match &header[4..8] {
        b"ftyp" => match &header[8..12] {
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" => Some("HEIC"),
            b"mif1" | b"msf1" => Some("HEIF"),
            b"avif" | b"avis" => Some("AVIF"),
            b"crx " => Some("CR3"),
            b"qt  " => Some("MOV"),
            // Only sound.
            b"M4A " | b"M4B " | b"M4P " => None,
            _ => Some("MP4"),
        },

        // Old recordings do not name their kind.
        b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot" => Some("MOV"),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format_of(bytes: &[u8]) -> Option<&'static str> {
        let mut header = [0; HEADER_BYTES];
        let count = bytes.len().min(HEADER_BYTES);

        header[..count].copy_from_slice(&bytes[..count]);
        format(&header)
    }

    /// Three packets of a video, each with this much in front of it.
    fn packets(time: &[u8]) -> Vec<u8> {
        [time, b"G\x40\x11\x10", &[0xff; 184]].concat().repeat(3)
    }

    /// The first page of each stream of an Ogg file.
    fn ogg(streams: &[&[u8]]) -> Vec<u8> {
        streams
            .iter()
            .flat_map(|stream| [b"OggS\0\x02", &[0; 22][..], stream].concat())
            .collect()
    }

    #[test]
    fn photos_and_videos_are_known_by_their_bytes() {
        for (bytes, name) in [
            (&b"\0\0\0\x18ftypheic\0\0\0\0"[..], "HEIC"),
            (b"\0\0\0\x1cftypmif1\0\0\0\0", "HEIF"),
            (b"\0\0\0\x1cftypavif\0\0\0\0", "AVIF"),
            (b"\0\0\0\x14ftypqt  \0\0\x02\0", "MOV"),
            (b"\0\0\x05\xa4moov\0\0\0\x6cmvhd", "MOV"),
            (b"\x03\0\0\0mdat\0\0\0\0\0\0\0\0", "MOV"),
            (b"\0\0\0\x20ftypisom\0\0\x02\0", "MP4"),
            (b"II*\0\x08\0\0\0", "TIFF"),
            (b"MM\0*\0\0\0\x08", "TIFF"),
            (b"II\xbc\x01\x08\0\0\0", "JPEG XR"),
            (b"IIRS\x08\0\0\0", "ORF"),
            (b"MMOR\0\0\0\x08", "ORF"),
            (b"II\x1a\0\0\0HEAPCCDR\x02\0", "CRW"),
            (b"FOVb\x03\0\x02\0", "X3F"),
            (b"\0MRM\0\x02\x3b\xe8", "MRW"),
            (b"\x1aE\xdf\xa3\x9fB\x86\x81", "MKV and WebM"),
            (b"RIFF\0\0\x01\0AVI LIST", "AVI"),
            (
                b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9\0\xaa\0\x62\xce\x6c",
                "WMV",
            ),
            (b"FLV\x01\x05\0\0\0\x09", "FLV"),
            (b".RMF\0\0\0\x12\0\0", "RealMedia"),
            (
                b"\x06\x0e\x2b\x34\x02\x05\x01\x01\x0d\x01\x02\x01\x01\x02",
                "MXF",
            ),
            (b"#?RADIANCE\noconv sky.rad\n", "Radiance HDR"),
            (b"#?RGBE\nFORMAT=32-bit_rle_rgbe\n", "Radiance HDR"),
            (b"\0\0\x01\xb3\x04\0\x30\x13", "MPEG"),
            (&ogg(&[b"\x80theora\x03\x02\x01"]), "Ogg video"),
            (
                &ogg(&[b"\x01vorbis\0\0\0\0", b"\x80theora\x03\x02\x01"]),
                "Ogg video",
            ),
            (&packets(b""), "MPEG"),
            (&packets(b"\x0e\xbf\x46\x22"), "MPEG"),
        ] {
            assert_eq!(format_of(bytes), Some(name));
        }
    }

    #[test]
    fn texts_sounds_and_archives_are_none_of_them() {
        // Every second line begins where a packet of a video would begin.
        let table = format!("G{}\n", "x".repeat(92)).repeat(5);

        for bytes in [
            &b"The free lunch is over"[..],
            b"\nWe skip this",
            b"Good morning",
            &b"G".repeat(HEADER_BYTES),
            table.as_bytes(),
            // This one ends soon after the place of a third packet.
            &table.as_bytes()[..380],
            b"MMORPG",
            b"IIRS is an institute",
            b"FLV or WMV",
            // One packet alone could be anything.
            &packets(b"")[..188],
            b"\0\0\0\x20ftypM4A \0\0\0\0",
            b"RIFF\0\0\x01\0WAVEfmt ",
            &ogg(&[b"\x01vorbis\0\0\0\0"]),
            b"PK\x03\x04\x14\0\0\0",
            b"%PDF-1.7",
            b"II",
            b"",
        ] {
            assert_eq!(format_of(bytes), None);
        }
    }
}
