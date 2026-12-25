//! Whether a JPEG keeps the light of an HDR display in a gain map.
//!
//! Its name can have changed since, and any name can end in "hdr". The head of the file knows.

use std::io::{BufRead, Read as _, Seek};

/// How metadata begins that is written in XML.
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// Its words for a gain map.
const GAIN_MAP: &[u8] = b"http://ns.adobe.com/hdr-gain-map/1.0/";
/// How the metadata of the later standard begins.
const STANDARD: &[u8] = b"urn:iso:std:iso:ts:21496:-1\0";

const START: [u8; 2] = [0xff, 0xd8];
/// Everything after this is pixels.
const START_OF_SCAN: u8 = 0xda;
const XML: u8 = 0xe1;
const PROFILES: u8 = 0xe2;

/// Look at the metadata in front of the pixels. A damaged head has no gain map.
pub(super) fn is_named_in(source: &mut (impl BufRead + Seek)) -> bool {
    search(source).unwrap_or_default()
}

/// Returns nothing where the head ends too early.
fn search(source: &mut (impl BufRead + Seek)) -> Option<bool> {
    if read(source)? != START {
        return Some(false);
    }

    loop {
        let [mark, kind] = read(source)?;

        if mark != 0xff || kind == START_OF_SCAN {
            return Some(false);
        }

        // The length counts itself.
        let length = u16::from_be_bytes(read(source)?).checked_sub(2)?;

        if !matches!(kind, XML | PROFILES) {
            source.seek_relative(length.into()).ok()?;

            continue;
        }

        let mut part = Vec::new();

        source
            .by_ref()
            .take(length.into())
            .read_to_end(&mut part)
            .ok()?;

        if part.starts_with(STANDARD) || part.starts_with(XMP) && contains(&part, GAIN_MAP) {
            return Some(true);
        }
    }
}

fn read<const LENGTH: usize>(source: &mut impl BufRead) -> Option<[u8; LENGTH]> {
    let mut bytes = [0; LENGTH];

    source.read_exact(&mut bytes).ok()?;

    Some(bytes)
}

fn contains(part: &[u8], words: &[u8]) -> bool {
    part.windows(words.len()).any(|window| window == words)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn part(kind: u8, body: &[u8]) -> Vec<u8> {
        let length = u16::try_from(body.len() + 2).unwrap().to_be_bytes();

        [[0xff, kind].as_slice(), &length, body].concat()
    }

    fn head(parts: &[Vec<u8>]) -> bool {
        let bytes = [START.as_slice(), &parts.concat()].concat();

        is_named_in(&mut Cursor::new(bytes))
    }

    #[test]
    fn both_standards_are_known() {
        let other = part(0xe0, b"JFIF\0");
        let words = |words: &[u8]| part(XML, &[XMP, b"<x:xmpmeta ", words, b">"].concat());
        let pixels = part(START_OF_SCAN, &[0; 10]);

        assert!(head(&[other.clone(), words(GAIN_MAP), pixels.clone()]));
        assert!(head(&[other.clone(), part(PROFILES, STANDARD)]));
        assert!(!head(&[other.clone(), words(b"by hand"), pixels.clone()]));
        // What comes after the pixels belongs to another picture, or to nobody.
        assert!(!head(&[other, pixels, words(GAIN_MAP)]));
    }

    #[test]
    fn a_damaged_head_has_no_gain_map() {
        let whole = part(XML, &[XMP, GAIN_MAP].concat());
        let too_short = [0xff, 0xe0, 0, 1].to_vec();

        assert!(!head(&[]));
        assert!(!head(&[whole[..20].to_vec()]));
        assert!(!head(&[too_short, whole]));
        assert!(!is_named_in(&mut Cursor::new(b"\x89PNG\r\n\x1a\n")));
    }
}
