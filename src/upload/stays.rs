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

/// Beginnings of files that can tell where, when, and with what they were taken.
const SIGNATURES: [(&[u8], &str); 15] = [
    // Raw photos of most cameras are TIFF files as well.
    (b"II*\0", "TIFF"),
    (b"MM\0*", "TIFF"),
    (b"II+\0", "TIFF"),
    (b"MM\0+", "TIFF"),
    (b"II\xbc", "JPEG XR"),
    (b"IIRO", "ORF"),
    (b"IIU\0", "RW2"),
    (b"FUJIFILM", "RAF"),
    (b"\0\0\0\x0cJXL ", "JPEG XL"),
    (b"\xff\x0a", "JPEG XL"),
    (b"\0\0\0\x0cjP  ", "JPEG 2000"),
    (b"\xff\x4f\xff\x51", "JPEG 2000"),
    (b"8BPS", "PSD"),
    (b"\x1aE\xdf\xa3", "MKV and WebM"),
    (b"\0\0\x01\xba", "MPEG"),
];

/// The name of the format, or nothing for files that carry no such metadata.
pub(super) fn format(header: &[u8; 16]) -> Option<&'static str> {
    SIGNATURES
        .iter()
        .find(|(signature, _)| header.starts_with(signature))
        .map(|(_, name)| *name)
        .or_else(|| boxed_format(header))
        .or_else(|| (header.starts_with(b"RIFF") && &header[8..12] == b"AVI ").then_some("AVI"))
}

/// Formats that consist of boxes, each with its length and then its kind.
fn boxed_format(header: &[u8; 16]) -> Option<&'static str> {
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
        let mut header = [0; 16];
        let count = bytes.len().min(16);

        header[..count].copy_from_slice(&bytes[..count]);
        format(&header)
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
            (b"\x1aE\xdf\xa3\x9fB\x86\x81", "MKV and WebM"),
            (b"RIFF\0\0\x01\0AVI LIST", "AVI"),
        ] {
            assert_eq!(format_of(bytes), Some(name));
        }
    }

    #[test]
    fn texts_sounds_and_archives_are_none_of_them() {
        for bytes in [
            &b"The free lunch is over"[..],
            b"\nWe skip this",
            b"\0\0\0\x20ftypM4A \0\0\0\0",
            b"RIFF\0\0\x01\0WAVEfmt ",
            b"PK\x03\x04\x14\0\0\0",
            b"%PDF-1.7",
            b"II",
            b"",
        ] {
            assert_eq!(format_of(bytes), None);
        }
    }
}
