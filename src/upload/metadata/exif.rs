//! How a photo has to be turned. Everything else in EXIF is about the photographer.

use std::io::SeekFrom;

use anyhow::Result;

use super::{ReadSeek, read_exact, read_u16, read_u32};

/// What comes before EXIF data in a JPEG file.
pub(super) const HEADER: &[u8] = b"Exif\0\0";

const ORIENTATION: u16 = 0x0112;
const SHORT: u16 = 3;
/// A camera held as usual. Viewers need no hint for that.
const UPRIGHT: u16 = 1;

/// EXIF data that say only how the photo is turned, if it is.
///
/// Phones do not turn the pixels. Without the hint, the photo would lie on its side.
/// The next `size` bytes of the reader are the EXIF data.
pub(super) fn turned(reader: &mut dyn ReadSeek, size: u64) -> Result<Option<[u8; 26]>> {
    Ok(turn(reader, size)?
        .filter(|turn| (UPRIGHT + 1..=8).contains(turn))
        .map(|turn| {
            // One directory with one short number, which is stored in place of its address.
            let mut clean = *b"MM\0*\0\0\0\x08\0\x01\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0";

            clean[10..12].copy_from_slice(&ORIENTATION.to_be_bytes());
            clean[12..14].copy_from_slice(&SHORT.to_be_bytes());
            clean[18..20].copy_from_slice(&turn.to_be_bytes());

            clean
        }))
}

/// Look for the number where it stands. There is no need to hold the data in memory for that.
fn turn(reader: &mut dyn ReadSeek, size: u64) -> Result<Option<u16>> {
    let start = reader.stream_position()?;
    let mut at = |position: u64| -> Result<Option<[u8; 4]>> {
        if position + 4 > size {
            return Ok(None);
        }

        reader.seek(SeekFrom::Start(start + position))?;
        read_exact(reader).map(Some)
    };
    let little = match at(0)?.as_ref() {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return Ok(None),
    };
    let Some(directory) = at(4)? else {
        return Ok(None);
    };
    let directory = u64::from(read_u32(&directory, 0, little)?);
    let Some(count) = at(directory)? else {
        return Ok(None);
    };

    for index in 0..u64::from(read_u16(&count, 0, little)?) {
        let entry = directory + 2 + index * 12;
        let Some(name) = at(entry)? else {
            break;
        };

        if read_u16(&name, 0, little)? == ORIENTATION {
            let value = at(entry + 8)?
                .filter(|_| read_u16(&name, 2, little).is_ok_and(|kind| kind == SHORT));

            return value.map(|value| read_u16(&value, 0, little)).transpose();
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn turned(tiff: &[u8]) -> Option<[u8; 26]> {
        // They stand somewhere in a file, and what follows is not theirs.
        let mut file = Cursor::new([b"before", tiff, &[0; 40]].concat());

        file.set_position(6);
        super::turned(&mut file, u64::try_from(tiff.len()).unwrap()).unwrap()
    }

    /// EXIF data with a location, and with an orientation if there is one.
    fn told(orientation: Option<u16>, little: bool) -> Vec<u8> {
        let short = |value: u16| {
            if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            }
        };
        let long = |value: u32| {
            if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            }
        };
        let entries = [(0x8825, 4, 1), (ORIENTATION, SHORT, 0)];
        let entries = &entries[..=usize::from(orientation.is_some())];
        let mut data = if little { b"II*\0" } else { b"MM\0*" }.to_vec();

        data.extend_from_slice(&long(8));
        data.extend_from_slice(&short(u16::try_from(entries.len()).unwrap()));

        for (tag, kind, value) in entries {
            data.extend_from_slice(&short(*tag));
            data.extend_from_slice(&short(*kind));
            data.extend_from_slice(&long(1));
            data.extend_from_slice(&short(orientation.filter(|_| *value == 0).unwrap_or(26)));
            data.extend_from_slice(&[0; 2]);
        }

        data.extend_from_slice(&[0; 4]);
        data.extend_from_slice(b"GPSLatitude");

        data
    }

    #[test]
    fn only_the_turn_of_a_photo_stays() {
        for little in [false, true] {
            let clean = turned(&told(Some(6), little)).unwrap();

            assert_eq!(clean[18..20], [0, 6]);
            assert_eq!(turned(&clean), Some(clean));
        }
    }

    #[test]
    fn a_photo_that_is_upright_needs_no_hint() {
        for orientation in [None, Some(1), Some(0), Some(9)] {
            assert_eq!(turned(&told(orientation, false)), None);
        }
    }

    #[test]
    fn odd_data_give_no_hint() {
        let whole = told(Some(3), false);

        for length in 0..32 {
            assert_eq!(turned(&whole[..length]), None, "{length} bytes");
        }

        let mut far_away = whole;

        far_away[4..8].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(turned(&far_away), None);
    }
}
