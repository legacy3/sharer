use super::*;

/// Two gray frames, as `ShareR` and `FFmpeg` write them.
const RECORDING: &[u8] = include_bytes!("../../../../tests/fixtures/recording.mp4");
/// Where phones write down the place.
const PLACE: &[u8] = b"\0\0\0\x1e\xa9xyz\0\x12\x15\xc7+48.1371+011.5754/";

/// The recording after a change in the box at the end of this path.
fn recording_with(path: &[u8], change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut film = RECORDING.to_vec();

    change_box(&mut film, path, change);
    film
}

fn change_box(content: &mut Vec<u8>, path: &[u8], change: impl FnOnce(&mut Vec<u8>)) {
    if path.is_empty() {
        return change(content);
    }

    let (kind, path) = path.split_at(4);
    let mut start = 0;

    while content[start + 4..start + 8] != *kind {
        start += usize::try_from(read_u32(content, start)).unwrap();
    }

    let end = start + usize::try_from(read_u32(content, start)).unwrap();
    // What comes before the boxes in it.
    let head = match kind {
        b"meta" => 4,
        b"stsd" => 8,
        b"avc1" => 78,
        _ => 0,
    };
    let is_last = path.is_empty();
    let head = start + 8 + if is_last { 0 } else { head };
    let mut inside = content[head..end].to_vec();

    change_box(&mut inside, path.strip_prefix(b"/").unwrap_or(path), change);
    let size = u32::try_from(head - start + inside.len()).unwrap();

    content.splice(head..end, inside);
    content[start..start + 4].copy_from_slice(&size.to_be_bytes());
}

/// Where the only box of this kind starts in the recording.
fn start_of(kind: &[u8]) -> usize {
    RECORDING.windows(4).position(|name| name == kind).unwrap() - 4
}

fn read_u32(bytes: &[u8], start: usize) -> u32 {
    u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap())
}

fn tells_nothing(bytes: &[u8]) -> bool {
    let mut file = Cursor::new(bytes);
    let answer = super::tells_nothing(&mut file, u64::try_from(bytes.len()).unwrap()).unwrap();

    assert_eq!(file.position(), 0, "it is sent from here");
    answer
}

#[test]
fn a_recording_tells_nothing_with_and_without_its_cover() {
    assert!(tells_nothing(RECORDING));
    assert!(tells_nothing(&RECORDING[..start_of(b"uuid")]));

    // Large pictures need a longer length.
    let mut large = RECORDING.to_vec();
    let start = start_of(b"mdat");
    let size = u64::from(read_u32(RECORDING, start)) + 8;

    large.splice(
        start..start + 8,
        [b"\0\0\0\x01mdat", size.to_be_bytes().as_slice()].concat(),
    );
    assert!(tells_nothing(&large));
}

#[test]
fn a_recording_from_before_the_colors_were_told_needs_no_question() {
    let older = recording_with(b"moov/trak/mdia/minf/stbl/stsd/avc1", |content| {
        let colors = content.windows(4).position(|kind| kind == b"colr").unwrap() - 4;

        content.truncate(colors);
    });

    assert!(tells_nothing(&older));
}

#[test]
fn a_place_a_time_or_a_device_makes_a_difference() {
    for (path, content) in [
        (&b"moov/mvhd"[..], &[7; 100][..]),
        (b"moov/trak/tkhd", &[7; 84]),
        (b"moov/trak/mdia/mdhd", &[7; 24]),
        (
            b"moov/trak/mdia/hdlr",
            b"\0\0\0\0\0\0\0\0vide\0\0\0\0\0\0\0\0\0\0\0\0Phone Camera\0",
        ),
        (
            b"moov/trak/mdia/hdlr",
            b"\0\0\0\0\0\0\0\0soun\0\0\0\0\0\0\0\0\0\0\0\0SoundHandler\0",
        ),
        (b"moov/udta", PLACE),
        (b"moov/udta/meta", &[0; 2]),
        (b"uuid", b"XMP of a program, or anything else"),
    ] {
        let film = recording_with(path, |old| *old = content.to_vec());

        assert!(!tells_nothing(&film), "{}", path.escape_ascii());
    }
}

#[test]
fn a_name_in_the_place_of_a_version_makes_a_difference() {
    let program = b"moov/udta/meta/ilst/\xa9too/data";
    let picture = b"moov/trak/mdia/minf/stbl/stsd/avc1";

    for (name, is_version) in [
        (&b"Lavf60.16.100"[..], true),
        (b"Lavf63.1.102", true),
        (b"Lavf @Joanne", false),
        (b"Lavf60.16.100 Joanne", false),
        (b"Lavf60.16.100\0", false),
        (b"Lavf60.16.100.7", false),
        (b"Lavf60.16", false),
        (b"Lavf..", false),
        (b"Lavf48.1371.11", false),
        (b"Lavf", false),
        (b"Joanne", false),
    ] {
        let film = recording_with(program, |old| {
            old.truncate(8);
            old.extend_from_slice(name);
        });

        assert_eq!(tells_nothing(&film), is_version, "{}", name.escape_ascii());
    }

    for (field, is_version) in [
        (&b"\x15Lavc60.31.102 libx264\0"[..], true),
        (b"\x14Lavc63.1.102 libx264\0\0", true),
        (b"\x14Lavc63.1.102 libx264\0Joanne", false),
        (b"\x1bLavc63.1.102 libx264 Joanne", false),
        (b"\x14Lavc63.1.102 Joanne \0\0", false),
        (b"\x0cPhone Camera\0\0\0\0\0\0\0\0\0", false),
        (b"\xffLavc60.31.102 libx264\0", false),
        (&[0; 22], false),
    ] {
        let film = recording_with(picture, |old| {
            old[42..42 + field.len()].copy_from_slice(field);
        });

        assert_eq!(tells_nothing(&film), is_version, "{}", field.escape_ascii());
    }
}

#[test]
fn whatever_a_recording_does_not_have_can_tell_anything() {
    let pictures = b"moov/trak/mdia/minf/stbl";
    let elsewhere = b"\0\0\0\0\0\0\0\x01\0\0\0\x1durl \0\0\0\0file:///Joanne\0";

    for (path, content) in [
        (&b"moov/trak/mdia/minf/dinf/dref"[..], &elsewhere[..]),
        (
            &[pictures, &b"/stsd/avc1/colr"[..]].concat(),
            b"prof of a monitor",
        ),
        (&[pictures, &b"/stts"[..]].concat(), &[1; 8]),
        (b"moof/traf/tfhd", b"Joanne"),
    ] {
        let film = recording_with(path, |old| *old = content.to_vec());

        assert!(!tells_nothing(&film), "{}", path.escape_ascii());
    }

    // Most of them come at the end of something that a recording has.
    for path in [
        &b""[..],
        b"ftyp",
        b"moov",
        b"moov/trak",
        b"moov/trak/mdia",
        b"moov/trak/mdia/minf",
        b"moov/trak/mdia/minf/vmhd",
        b"moov/trak/mdia/minf/dinf",
        pictures,
        &[pictures, &b"/stsd"[..]].concat(),
        &[pictures, &b"/stsd/avc1"[..]].concat(),
        &[pictures, &b"/stsd/avc1/avcC"[..]].concat(),
        b"moov/mvex",
        b"moov/mvex/trex",
        b"moov/udta",
        b"moov/udta/meta",
        b"moov/udta/meta/hdlr",
        b"moov/udta/meta/ilst",
        b"moof",
        b"moof/mfhd",
        b"moof/traf",
        b"moof/traf/trun",
        b"uuid",
    ] {
        for more in [PLACE, b"\0\0\0\x08free", b"\0\0\0\x0cskip\0\0\0\0"] {
            let film = recording_with(path, |content| content.extend_from_slice(more));

            assert!(!tells_nothing(&film), "{}", path.escape_ascii());
        }
    }
}

#[test]
fn what_only_claims_to_be_pictures_can_be_anything() {
    let claim = b"\0\0\0\x16mdatJoanne at home".as_slice();
    let [movie, fragment, pictures, cover] =
        [b"moov", b"moof", b"mdat", b"uuid"].map(|kind| start_of(kind));
    let [kind, movie, fragment, pictures, cover] = [
        &RECORDING[..movie],
        &RECORDING[movie..fragment],
        &RECORDING[fragment..pictures],
        &RECORDING[pictures..cover],
        &RECORDING[cover..],
    ];
    let unknown = recording_with(b"moov/trak/mdia/minf/stbl/stsd", |content| {
        content.truncate(8);
    });

    for (index, film) in [
        // Nothing has told of these.
        &[RECORDING, claim][..],
        &[kind, claim],
        &[kind, b"\0\0\0\x08moov", claim],
        &[kind, movie, claim],
        &[kind, movie, b"\0\0\0\x08moof", claim],
        &[kind, movie, fragment, claim, pictures],
        &[kind, movie, fragment, pictures, claim, cover],
        // What tells of them stands right in front of them, and only once.
        &[kind, movie, fragment, pictures, pictures],
        &[kind, movie, fragment, cover, pictures],
        &[kind, movie, pictures, fragment],
        // Nothing has told who has encoded them.
        &[kind, fragment, pictures],
        &[kind, fragment, movie, pictures],
        &[kind, fragment, pictures, movie],
        &[&unknown],
    ]
    .into_iter()
    .enumerate()
    {
        assert!(!tells_nothing(&film.concat()), "film {index}");
    }

    let two = [kind, movie, fragment, pictures, fragment, pictures, cover];

    assert!(tells_nothing(&two.concat()));
}

#[test]
fn pictures_are_as_long_as_their_list_says() {
    let film_with = |list: &[u32], length: usize| {
        let mut film = recording_with(b"moof/traf/trun", |old| {
            *old = list.iter().copied().flat_map(u32::to_be_bytes).collect();
        });

        // The two pictures take 646 and 14 bytes. This is for a list that does not tell it.
        change_box(&mut film, b"moof/traf/tfhd", |old| {
            old[12..16].copy_from_slice(&330_u32.to_be_bytes());
        });
        change_box(&mut film, b"mdat", |old| old.resize(length, 0));
        film
    };

    for list in [
        &[0x201, 2, 0, 646, 14][..],
        &[0x205, 2, 0, 0, 646, 14],
        // How long a picture stays is in front of its size, and what kind it is behind that.
        &[0x301, 2, 0, 512, 646, 512, 14],
        &[0x601, 2, 0, 646, 0, 14, 0],
        &[0x705, 2, 0, 0, 512, 646, 0, 512, 14, 0],
        // All of them have the same size.
        &[0x001, 2, 0],
        &[0x505, 2, 0, 0, 512, 0, 512, 0],
    ] {
        assert!(tells_nothing(&film_with(list, 660)), "{list:x?}");

        for length in [0, 659, 661, 700] {
            assert!(
                !tells_nothing(&film_with(list, length)),
                "{list:x?} {length}"
            );
        }
    }

    for list in [
        &[0x201, 2, 0, 14, 14][..],
        &[0x201, 2, 0, u32::MAX, 661],
        &[0x001, 1, 0],
        &[0x001, u32::MAX, 0],
    ] {
        assert!(!tells_nothing(&film_with(list, 660)), "{list:x?}");
    }

    // Without its beginning, a fragment does not tell how large its pictures are.
    let mut film = film_with(&[0x001, 2, 0], 660);

    change_box(&mut film, b"moof/traf", |old| {
        old.drain(..28);
    });
    assert!(!tells_nothing(&film));
}

#[test]
fn the_picture_behind_a_recording_is_checked_like_any_other() {
    for (start, more) in [
        // Behind the beginning of the picture, and in front of it.
        (30, &b"\xff\xfe\0\x08Joanne"[..]),
        (28, b"Joanne"),
    ] {
        let film = recording_with(b"uuid", |content| {
            content.splice(start..start, more.iter().copied());
        });

        assert!(!tells_nothing(&film), "{}", more.escape_ascii());
    }
}

#[test]
fn what_is_not_built_of_whole_boxes_can_tell_anything() {
    let cut = &RECORDING[..RECORDING.len() - 1];
    // The rest of the file belongs to such a box, whatever it is.
    let endless = b"\0\0\0\0mdat and the rest".as_slice();

    assert!(!tells_nothing(cut));

    for end in [
        endless,
        b"home",
        b"taken at home",
        b"\0\0\0\x01mdat",
        b"\0\0\0\x01mdat\xff\xff\xff\xff\xff\xff\xff\xff",
        b"\0\0\0\x01mdat\0\0\0\0\0\0\0\x0f",
    ] {
        let pictures = &RECORDING[start_of(b"mdat") + 8..start_of(b"uuid")];

        for film in [
            &[RECORDING, end][..],
            // Pictures may be there, but not like this.
            &[&RECORDING[..start_of(b"mdat")], end, pictures],
        ] {
            assert!(!tells_nothing(&film.concat()), "{}", end.escape_ascii());
        }
    }
}
