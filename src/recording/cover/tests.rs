use std::io::Cursor;

use super::*;

const VIDEO: &[u8] = b"\0\0\0\x18ftypisom and everything that a player needs";
const EXTENT: (u32, u32) = (3840, 2160);

fn frame((width, height): (u32, u32)) -> DynamicImage {
    let pixels = [200, 90, 30, 255].repeat(width as usize * height as usize);

    reduced(&pixels, (width, height)).unwrap()
}

fn cover() -> Cover {
    Cover::new(&frame((64, 36)), EXTENT, Duration::from_millis(6500)).unwrap()
}

fn covered() -> Vec<u8> {
    let mut file = Cursor::new(VIDEO.to_vec());
    let length = VIDEO.len() as u64;
    let end = append(&mut file, length, u64::MAX, &cover()).unwrap();
    let content = file.into_inner();

    assert_eq!(content.len() as u64, end);
    content
}

#[test]
fn a_cover_is_found_at_the_end_of_the_file() {
    let content = covered();
    let found = read(&mut Cursor::new(&content)).unwrap().unwrap();

    assert_eq!(found.extent, EXTENT);
    assert_eq!(found.duration, Duration::from_millis(6500));
    assert_eq!(found.still, cover().still);

    // A player goes from box to box, and must not lose its way.
    let size = u32::try_from(content.len() - VIDEO.len()).unwrap();
    let head = &content[VIDEO.len()..][..8];

    assert!(content.starts_with(VIDEO));
    assert_eq!(head, [&size.to_be_bytes(), b"uuid".as_slice()].concat());
}

#[test]
fn a_file_without_room_for_a_cover_stays_as_it_is() {
    let mut file = Cursor::new(VIDEO.to_vec());
    let length = VIDEO.len() as u64;

    assert_eq!(
        append(&mut file, length, length + 100, &cover()).unwrap(),
        length
    );
    assert_eq!(file.into_inner(), VIDEO);
}

#[test]
fn other_files_have_no_cover() {
    let whole = covered();
    let changed = |at: usize, byte: u8| {
        let mut content = whole.clone();

        content[at] = byte;
        content
    };
    let foot = whole.len() - FOOT;

    for content in [
        Vec::new(),
        vec![0; FOOT - 1],
        VIDEO.to_vec(),
        whole[..whole.len() - 1].to_vec(),
        // A length that goes beyond the file, beyond every picture, or nowhere.
        changed(foot + 2, 0xff),
        changed(foot, 0xff),
        [[0; 4].as_slice(), &ID].concat(),
        // The type of the box, and the width of the video.
        changed(VIDEO.len() + 4, b'f'),
        [
            &whole[..VIDEO.len() + HEAD + 4],
            &[0; 4],
            &whole[VIDEO.len() + HEAD + 8..],
        ]
        .concat(),
    ] {
        assert!(read(&mut Cursor::new(content)).unwrap().is_none());
    }
}

#[test]
fn a_box_that_is_too_large_for_a_picture_is_not_read() {
    let file = |size: usize| {
        let length = u32::try_from(size).unwrap().to_be_bytes();
        let mut content = [length.as_slice(), b"uuid", &ID, &[1; FACTS]].concat();

        content.resize(size - FOOT, 0);
        content.extend_from_slice(&length);
        content.extend_from_slice(&ID);
        Cursor::new(content)
    };

    assert!(read(&mut file(MOST)).unwrap().is_some());
    assert!(read(&mut file(MOST + 1)).unwrap().is_none());
}

#[test]
fn a_still_picture_keeps_the_proportions_of_the_video() {
    assert_eq!(within_bounds((3840, 2160)), (1600, 900));
    assert_eq!(within_bounds((300, 3000)), (100, 1000));
    assert_eq!(within_bounds((640, 360)), (640, 360));
    assert_eq!(within_bounds((60_000, 2)), (1600, 1));
    assert_eq!(frame((64, 36)).into_rgb8().get_pixel(9, 9).0, [200, 90, 30]);
    assert!(reduced(&[0; 7], (1, 2)).is_none());
}
