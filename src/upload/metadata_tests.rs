use super::*;
use crate::upload::{MetadataStays, PayloadBody, UploadPayload};

const SDR: &[u8] = include_bytes!("../../tests/fixtures/images/minnie_sdr_with_exif.jpg");
const HDR: &[u8] = include_bytes!("../../tests/fixtures/images/apple_gainmap_new.jpg");

fn payload_bytes(payload: &mut UploadPayload) -> Vec<u8> {
    match &mut payload.body {
        PayloadBody::Bytes(bytes) => bytes.clone(),

        PayloadBody::File { file, .. } => {
            let mut bytes = Vec::new();

            file.read_to_end(&mut bytes).unwrap();
            bytes
        }

        PayloadBody::Reader { reader, .. } => {
            let mut bytes = Vec::new();

            reader.read_to_end(&mut bytes).unwrap();
            bytes
        }
    }
}

fn jpeg_icc_payload(bytes: &[u8]) -> Vec<u8> {
    let mut position = 2;
    let mut profile = Vec::new();

    while position < bytes.len() {
        assert_eq!(bytes[position], 0xff);
        let marker = bytes[position + 1];

        if marker == 0xda || marker == 0xd9 {
            break;
        }

        let size = usize::from(u16::from_be_bytes([
            bytes[position + 2],
            bytes[position + 3],
        ]));
        let data = &bytes[position + 4..position + 2 + size];

        if marker == 0xe2 && data.starts_with(b"ICC_PROFILE\0") {
            profile.extend_from_slice(data);
        }

        position += 2 + size;
    }

    assert_ne!(profile, b"");
    profile
}

fn jpeg_segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xff, marker];

    bytes.extend_from_slice(&u16::try_from(data.len() + 2).unwrap().to_be_bytes());
    bytes.extend_from_slice(data);
    bytes
}

fn jpeg_with_xmp(xml: &str) -> Vec<u8> {
    let mut data = xmp::HEADER.to_vec();

    data.extend_from_slice(xml.as_bytes());
    let mut jpeg = vec![0xff, 0xd8];

    jpeg.extend_from_slice(&jpeg_segment(0xe1, &data));
    jpeg.extend_from_slice(&[0xff, 0xd9]);
    jpeg
}

fn png_chunk(bytes: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
    bytes.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&[0; 4]);
}

#[test]
fn renamed_and_extensionless_images_are_cleaned_for_all_payload_backings() {
    let directory = tempfile::tempdir().unwrap();

    for filename in ["photo.txt", "photo"] {
        let path = directory.path().join(filename);

        std::fs::write(&path, SDR).unwrap();
        let mut payloads = [
            UploadPayload::from_path(&path).unwrap(),
            UploadPayload::from_reader(
                Cursor::new(SDR),
                u64::try_from(SDR.len()).unwrap(),
                filename.into(),
                "application/octet-stream".into(),
            ),
            UploadPayload::from_bytes(SDR.to_vec(), filename.into(), "text/plain".into()),
        ];

        for payload in &mut payloads {
            payload.remove_exif().unwrap();
            assert_eq!(payload.mime, "image/jpeg");
            let stripped = payload_bytes(payload);
            let metadata = metastrip::extract_metadata(&stripped).unwrap();

            assert!(metadata.exif.is_none());
            assert!(metadata.icc_profile.is_some());
            assert_eq!(
                image::load_from_memory(&stripped).unwrap().to_rgba8(),
                image::load_from_memory(SDR).unwrap().to_rgba8()
            );
        }
    }
}

#[test]
fn cleaned_file_and_reader_payloads_stay_streamed_and_source_is_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("image.jpg");

    std::fs::write(&path, HDR).unwrap();
    let mut payloads = [
        UploadPayload::from_path(&path).unwrap(),
        UploadPayload::from_reader(
            Cursor::new(HDR),
            u64::try_from(HDR.len()).unwrap(),
            "image.jpg".into(),
            "image/jpeg".into(),
        ),
    ];
    let mut expected = HDR.to_vec();

    strip_in_place(&mut expected, MetadataFormat::Jpeg).unwrap();

    for payload in &mut payloads {
        payload.remove_exif().unwrap();
        assert!(matches!(payload.body, PayloadBody::Reader { .. }));
        assert_eq!(payload.len(), u64::try_from(expected.len()).unwrap());
        assert_eq!(payload_bytes(payload), expected);
    }

    assert_eq!(std::fs::read(path).unwrap(), HDR);
}

#[test]
fn ordinary_nonimage_payloads_are_unchanged_and_mislabeled_images_fail() {
    let bytes = vec![42; 100_000];
    let mut payload = UploadPayload::from_bytes(
        bytes.clone(),
        "data.bin".into(),
        "application/octet-stream".into(),
    );

    payload.remove_exif().unwrap();
    assert_eq!(payload.bytes().unwrap(), bytes);
    let mut invalid = UploadPayload::from_bytes(bytes, "image.png".into(), "image/png".into());

    assert!(invalid.remove_exif().is_err());
}

#[test]
fn xmp_only_location_iptc_and_comments_are_removed() {
    let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSLatitude="test-location"/></rdf:RDF></x:xmpmeta>"#;
    let mut jpeg = jpeg_with_xmp(xml);

    jpeg.splice(2..2, jpeg_segment(0xed, b"Photoshop 3.0\0IPTC location"));
    jpeg.splice(2..2, jpeg_segment(0xfe, b"author"));
    strip_in_place(&mut jpeg, MetadataFormat::Jpeg).unwrap();
    assert_eq!(jpeg, [0xff, 0xd8, 0xff, 0xd9]);
}

#[test]
fn a_comment_stays_only_if_it_names_nothing_but_the_encoder() {
    let long = [&ENCODER_COMMENT[..24], &[b'1'; 80], &ENCODER_COMMENT[29..]].concat();

    for (comment, stays) in [
        (ENCODER_COMMENT, true),
        (b"", false),
        (b"Source: google libuhdr", false),
        (
            b"Source: google libuhdr v1 of somebody, Coder: libjpeg v80, Attrib: GainMap Image",
            false,
        ),
        (
            b"Source: google libuhdr v1.4.0, Coder: libjpeg v80, Attrib: GainMap Image\0",
            false,
        ),
        (
            b"Source: google libuhdr v1.4.0, Coder: libjpeg v\xff, Attrib: GainMap Image",
            false,
        ),
        (&long, false),
    ] {
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xd9];

        jpeg.splice(2..2, jpeg_segment(0xfe, comment));
        let told = jpeg.clone();

        strip_in_place(&mut jpeg, MetadataFormat::Jpeg).unwrap();
        assert_eq!(jpeg == told, stays, "{}", comment.escape_ascii());
    }
}

#[test]
fn png_text_and_exif_are_removed_while_color_and_image_chunks_survive() {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();

    for kind in [b"eXIf", b"tEXt", b"zTXt", b"iTXt"] {
        png_chunk(&mut png, kind, b"location");
    }

    let mut expected = b"\x89PNG\r\n\x1a\n".to_vec();

    for (kind, data) in [
        (b"iCCP", b"profile".as_slice()),
        (b"cICP", b"color".as_slice()),
        (b"IDAT", b"pixels".as_slice()),
        (b"IEND", b"".as_slice()),
    ] {
        png_chunk(&mut png, kind, data);
        png_chunk(&mut expected, kind, data);
    }

    strip_in_place(&mut png, MetadataFormat::Png).unwrap();
    assert_eq!(png, expected);
}

const COMMENT: &[u8] = b"\x21\xfe\x06author\0";
/// One image of one pixel.
const PIXEL: &[u8] = b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0";

/// A GIF of one pixel and two colors, without its end.
fn gif(blocks: &[&[u8]]) -> Vec<u8> {
    let header = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff";

    [&header[..], &blocks.concat()].concat()
}

#[test]
fn gif_comments_and_xmp_are_removed_and_animations_survive() {
    // XMP lies there as it is. The bytes behind it lead readers of blocks to its end.
    let mut xmp = b"\x21\xff\x0bXMP DataXMP<x:xmpmeta>location</x:xmpmeta>\x01".to_vec();

    xmp.extend((0..=u8::MAX).rev());
    xmp.push(0);
    let looping = b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0";
    let pause = b"\x21\xf9\x04\x04\x0a\0\0\0";
    let end = b"\x3b";
    let clean = gif(&[looping, pause, PIXEL, pause, PIXEL, end]);
    let told = gif(&[
        looping, COMMENT, &xmp, pause, PIXEL, COMMENT, pause, PIXEL, end,
    ]);

    for bytes in [&clean, &told] {
        let length = u64::try_from(bytes.len()).unwrap();
        let mut payloads = [
            UploadPayload::from_bytes(bytes.clone(), "loop".into(), "text/plain".into()),
            UploadPayload::from_reader(
                Cursor::new(bytes.clone()),
                length,
                "loop.gif".into(),
                "image/gif".into(),
            ),
        ];

        for payload in &mut payloads {
            payload.remove_exif().unwrap();
            assert_eq!(payload.mime, "image/gif");
            assert_eq!(payload_bytes(payload), clean);
        }
    }
}

#[test]
fn photos_and_videos_that_keep_their_metadata_are_not_passed_on_silently() {
    let photo = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic with a location";
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("IMG_0001");

    std::fs::write(&path, photo).unwrap();

    for mut payload in [
        UploadPayload::from_path(&path).unwrap(),
        UploadPayload::from_bytes(photo.to_vec(), "photo.jpg".into(), "image/jpeg".into()),
    ] {
        let error = payload.remove_exif().unwrap_err();

        assert!(matches!(
            error.downcast_ref(),
            Some(MetadataStays::Format("HEIC"))
        ));
        assert_eq!(
            error.to_string(),
            "ShareR cannot remove metadata from HEIC files"
        );
        // Whoever uploads it all the same sends all of it.
        assert_eq!(payload_bytes(&mut payload), photo);
    }
}

/// The same content behind a name: as a file, as a reader, and in memory.
fn payloads(directory: &std::path::Path, name: &str, content: &[u8]) -> [UploadPayload; 3] {
    let path = directory.join(name);

    std::fs::write(&path, content).unwrap();
    let file = UploadPayload::from_path(&path).unwrap();
    let mime = file.mime.clone();
    let length = file.len();
    let reader = Cursor::new(content.to_vec());

    [
        file,
        UploadPayload::from_reader(reader, length, name.into(), mime.clone()),
        UploadPayload::from_bytes(content.to_vec(), name.into(), mime),
    ]
}

/// A video in packets, which begin with a `G`. Camcorders put the time in front of each.
fn packets(time: &[u8]) -> Vec<u8> {
    [time, b"G\x40\x11\x10", &[0xff; 184]].concat().repeat(4)
}

#[test]
fn a_video_or_photo_is_known_by_its_content_or_else_by_its_name() {
    let directory = tempfile::tempdir().unwrap();
    let camcorder = packets(b"\x0e\xbf\x46\x22");
    let shifted = [&b"\x10"[..], &packets(b"")].concat();
    let windows_media = b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9";
    let real_media = b".RMF\0\0\0\x12";
    let drawing = br#"<svg inkscape:export-filename="/home/somebody/plan.png"/>"#;
    // More text than ShareR reads to find out what a file is.
    let light = [
        b"#?RADIANCE\n",
        &b"hdrgen /home/somebody/IMG_0001.JPG\n".repeat(20)[..],
        b"LATLONG= 48.2 16.3\n",
    ]
    .concat();
    let theora = [b"OggS\0\x02", &[0; 22][..], b"\x80theora\x03\x02\x01"].concat();

    for (name, content, words) in [
        ("00001.MTS", &camcorder[..], "MPEG files"),
        ("00001", &camcorder, "MPEG files"),
        ("dashcam.ts", &packets(b""), "MPEG files"),
        ("dashcam.txt", &packets(b""), "MPEG files"),
        ("clip.wmv", windows_media, "WMV files"),
        ("clip.txt", windows_media, "WMV files"),
        ("clip.rm", real_media, "RealMedia files"),
        // The names of other sounds do not make one out of a video.
        ("clip.mp3", windows_media, "WMV files"),
        ("clip.wav", windows_media, "WMV files"),
        ("clip.ra", windows_media, "WMV files"),
        ("clip.mp3", real_media, "RealMedia files"),
        ("clip.wma", real_media, "RealMedia files"),
        ("photo.crw", b"II\x1a\0\0\0HEAPCCDR", "CRW files"),
        ("plan.svg", drawing, "SVG files"),
        ("photo.hdr", &light, "Radiance HDR files"),
        ("clip.ogg", &theora, "Ogg video files"),
        ("clip.m2v", b"\0\0\x01\xb3\x14\0\xf0", "MPEG files"),
        // Nothing but the name tells what these are.
        ("dashcam.ts", &shifted, "this video file"),
        ("photo.tga", b"\0\0\x0a\0\0\0\0\0", "this image file"),
    ] {
        for mut payload in payloads(directory.path(), name, content) {
            let error = payload.remove_exif().unwrap_err();

            assert!(error.is::<MetadataStays>(), "{name}");
            assert_eq!(
                error.to_string(),
                format!("ShareR cannot remove metadata from {words}"),
                "{name}"
            );
            assert_eq!(payload_bytes(&mut payload), content, "{name}");
        }
    }
}

#[test]
fn sources_texts_and_sounds_lead_to_no_question() {
    let directory = tempfile::tempdir().unwrap();
    // Every line has its first letter where a packet of a video would begin.
    let table = format!("G{}\n", "x".repeat(92)).repeat(8);

    for (name, content) in [
        ("index.ts", &b"Grid.show();\n"[..]),
        ("module.mts", b"export const name = \"\xc3\xa4\";\r\n"),
        // UTF-16 has zeros between its letters.
        ("shell.ts", b"\xff\xfel\0e\0t\0 \0a\0;\0"),
        ("shell.mts", b"\xfe\xff\0l\0e\0t\0 \0a\0;"),
        ("colors.ts", b"const red = '\x1b[31m';\n"),
        ("table.ts", table.as_bytes()),
        ("empty.mts", b""),
        ("go.mod", b"module example.org/tool\n"),
        ("letter.txt", b"Good morning"),
        ("table.txt", table.as_bytes()),
        ("short.ts", &table.as_bytes()[..380]),
        ("drawing.xpm", b"/* XPM */\nstatic char *drawing[] = {\n"),
        ("song.wma", b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9"),
        ("SONG.WMA", b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9"),
        ("song.ra", b".RMF\0\0\0\x12"),
        ("song.ram", b".RMF\0\0\0\x12"),
        ("song.ogg", b"OggS\0\x02\0\0\0\0"),
        ("song.mp3", b"ID3\x04\0\0\0\0"),
        ("song.mpa", b"\xff\xfd\x84\x04\x55\x33"),
        ("song.mod", b"my song\0\0\0\0\0"),
        ("icon.ico", b"\0\0\x01\0\x01\0\x20\x20"),
        ("picture.bmp", b"BM\x36\x84\x03\0"),
        ("archive.bin", &[0; 1000]),
    ] {
        for mut payload in payloads(directory.path(), name, content) {
            payload.remove_exif().expect(name);
            assert_eq!(payload_bytes(&mut payload), content, "{name}");
        }
    }
}

#[test]
fn webp_xmp_and_exif_are_removed_and_flags_and_length_are_updated() {
    let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();

    for (kind, data) in [
        (b"VP8X", &[0x2c, 0, 0, 0, 0, 0, 0, 0, 0, 0][..]),
        (b"EXIF", b"GPS".as_slice()),
        (b"XMP ", b"location".as_slice()),
        (b"ICCP", b"profile".as_slice()),
        (b"VP8 ", b"pixels".as_slice()),
    ] {
        webp.extend_from_slice(kind);
        webp.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        webp.extend_from_slice(data);

        if data.len() % 2 == 1 {
            webp.push(0);
        }
    }

    let size = u32::try_from(webp.len() - 8).unwrap();

    webp[4..8].copy_from_slice(&size.to_le_bytes());
    strip_in_place(&mut webp, MetadataFormat::Webp).unwrap();
    assert_eq!(webp[20], 0x20);
    assert_eq!(
        usize::try_from(u32::from_le_bytes(webp[4..8].try_into().unwrap())).unwrap() + 8,
        webp.len()
    );
    let mut pieces = Pieces::new(MetadataFormat::Webp, u64::try_from(webp.len()).unwrap());

    while let Some(piece) = pieces.next(&mut Cursor::new(webp.as_slice())).unwrap() {
        assert!(!matches!(piece.kind, PieceKind::Drop));
    }

    assert!(webp.windows(7).any(|bytes| bytes == b"profile"));
    assert!(webp.windows(6).any(|bytes| bytes == b"pixels"));
}

#[test]
fn hdr_gainmap_pixels_xmp_and_mpf_references_survive() {
    let mut stripped = HDR.to_vec();

    strip_in_place(&mut stripped, MetadataFormat::Jpeg).unwrap();
    assert_eq!(
        image::load_from_memory(&stripped).unwrap().to_rgba8(),
        image::load_from_memory(HDR).unwrap().to_rgba8()
    );
    let mut pieces = Pieces::new(MetadataFormat::Jpeg, u64::try_from(stripped.len()).unwrap());
    let mut mpf = None;
    let mut image_starts = vec![0];

    while let Some(piece) = pieces.next(&mut Cursor::new(stripped.as_slice())).unwrap() {
        assert!(!matches!(piece.kind, PieceKind::Drop));

        if matches!(piece.kind, PieceKind::Mpf) {
            mpf = Some(usize::try_from(piece.start).unwrap());
        }

        if matches!(piece.kind, PieceKind::JpegEnd)
            && piece.end < u64::try_from(stripped.len()).unwrap()
        {
            image_starts.push(usize::try_from(piece.end).unwrap());
        }
    }

    let start = mpf.unwrap();
    let tiff = start + 8;
    let ifd = tiff + usize::try_from(read_u32(&stripped, tiff + 4, false).unwrap()).unwrap();
    let count = usize::from(read_u16(&stripped, ifd, false).unwrap());
    let table_tag = (0..count)
        .map(|index| ifd + 2 + index * 12)
        .find(|tag| read_u16(&stripped, *tag, false).unwrap() == 0xb002)
        .unwrap();
    let table = tiff + usize::try_from(read_u32(&stripped, table_tag + 8, false).unwrap()).unwrap();

    for (index, image_start) in image_starts.iter().copied().enumerate() {
        let entry = table + index * 16;
        let offset = usize::try_from(read_u32(&stripped, entry + 8, false).unwrap()).unwrap();

        assert_eq!(if index == 0 { 0 } else { tiff + offset }, image_start);
        let end = usize::try_from(
            jpeg_end(
                &mut Cursor::new(stripped.as_slice()),
                u64::try_from(stripped.len()).unwrap(),
                u64::try_from(image_start).unwrap(),
            )
            .unwrap(),
        )
        .unwrap();

        assert_eq!(
            usize::try_from(read_u32(&stripped, entry + 4, false).unwrap()).unwrap(),
            end - image_start
        );
    }

    let before_secondary = &HDR[44821..];
    let after_secondary = &stripped[image_starts[1]..];

    assert_eq!(
        image::load_from_memory(before_secondary)
            .unwrap()
            .to_rgba8(),
        image::load_from_memory(after_secondary).unwrap().to_rgba8()
    );
    assert!(
        after_secondary
            .windows(13)
            .any(|bytes| bytes == b"HDRGainMapVer")
    );
    // Compare ICC payloads directly: the general metadata library does not parse
    // this concatenated HDR JPEG container reliably, although both images decode.
    assert_eq!(jpeg_icc_payload(&stripped), jpeg_icc_payload(HDR));
}

fn mpf_attributes(little: bool) -> Vec<u8> {
    let mut bytes = b"MPF\0MM\0*\0\0\0\x08\0\x02".to_vec();

    bytes.extend_from_slice(&[0xb0, 0x00, 0, 7, 0, 0, 0, 4, b'0', b'1', b'0', b'0']);
    bytes.extend_from_slice(&[0xb1, 0x01, 0, 4, 0, 0, 0, 1, 0, 0, 0, 2]);
    bytes.extend_from_slice(&[0; 4]);

    if little {
        bytes[4..8].copy_from_slice(b"II*\0");
        bytes[8..12].reverse();
        bytes[12..14].reverse();

        for tag in [14, 26] {
            bytes[tag..tag + 2].reverse();
            bytes[tag + 2..tag + 4].reverse();
            bytes[tag + 4..tag + 8].reverse();
        }

        bytes[34..38].reverse();
    }

    jpeg_segment(0xe2, &bytes)
}

fn mpf_image_locations(bytes: &[u8]) -> (usize, usize, usize) {
    let tiff = bytes
        .windows(4)
        .position(|bytes| bytes == b"MPF\0")
        .unwrap()
        + 4;
    let ifd = tiff + usize::try_from(read_u32(bytes, tiff + 4, false).unwrap()).unwrap();
    let count = usize::from(read_u16(bytes, ifd, false).unwrap());
    let table_tag = (0..count)
        .map(|index| ifd + 2 + index * 12)
        .find(|tag| read_u16(bytes, *tag, false).unwrap() == 0xb002)
        .unwrap();
    let table = tiff + usize::try_from(read_u32(bytes, table_tag + 8, false).unwrap()).unwrap();
    let secondary = tiff + usize::try_from(read_u32(bytes, table + 24, false).unwrap()).unwrap();

    (tiff, table, secondary)
}

fn hdr_with_secondary_mpf(segment: &[u8]) -> Vec<u8> {
    let mut bytes = HDR.to_vec();

    strip_in_place(&mut bytes, MetadataFormat::Jpeg).unwrap();
    let (_, table, secondary) = mpf_image_locations(&bytes);
    let size = read_u32(&bytes, table + 20, false).unwrap();

    write_u32(
        &mut bytes,
        table + 20,
        size + u32::try_from(segment.len()).unwrap(),
        false,
    );
    bytes.splice(secondary + 2..secondary + 2, segment.iter().copied());
    bytes
}

#[test]
fn secondary_mpf_attributes_survive_inspection_and_cleaning_for_all_payload_backings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("hdr.jpg");

    for little in [false, true] {
        let expected = hdr_with_secondary_mpf(&mpf_attributes(little));
        let (_, _, expected_secondary) = mpf_image_locations(&expected);
        let primary_pixels = image::load_from_memory(&expected).unwrap().to_rgba8();
        let secondary_pixels = image::load_from_memory(&expected[expected_secondary..])
            .unwrap()
            .to_rgba8();

        for add_metadata in [false, true] {
            let mut original = expected.clone();

            if add_metadata {
                let metadata = jpeg_segment(0xe1, b"Exif\0\0location");
                let (_, table, secondary) = mpf_image_locations(&original);
                let added = u32::try_from(metadata.len()).unwrap();

                for size in [table + 4, table + 20] {
                    let old = read_u32(&original, size, false).unwrap();

                    write_u32(&mut original, size, old + added, false);
                }

                original.splice(secondary + 2..secondary + 2, metadata.iter().copied());
                // Insert after the Index so the secondary offset also needs repair.
                original.splice(secondary - 2..secondary - 2, metadata.iter().copied());
                let old = read_u32(&original, table + 24, false).unwrap();

                write_u32(&mut original, table + 24, old + added, false);
            }

            std::fs::write(&path, &original).unwrap();
            let mut payloads = [
                UploadPayload::from_bytes(original.clone(), "hdr.jpg".into(), "image/jpeg".into()),
                UploadPayload::from_path(&path).unwrap(),
                UploadPayload::from_reader(
                    Cursor::new(original.clone()),
                    u64::try_from(original.len()).unwrap(),
                    "hdr.jpg".into(),
                    "image/jpeg".into(),
                ),
            ];

            for payload in &mut payloads {
                payload.remove_exif().unwrap();
                let cleaned = payload_bytes(payload);

                assert_eq!(cleaned, expected);
                assert_eq!(
                    image::load_from_memory(&cleaned).unwrap().to_rgba8(),
                    primary_pixels
                );
                assert_eq!(
                    image::load_from_memory(&cleaned[expected_secondary..])
                        .unwrap()
                        .to_rgba8(),
                    secondary_pixels
                );
            }

            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
    }
}

#[test]
fn duplicate_mpf_indexes_and_opaque_attributes_fail_before_mutation() {
    let mut clean = HDR.to_vec();

    strip_in_place(&mut clean, MetadataFormat::Jpeg).unwrap();
    let (tiff, _, _) = mpf_image_locations(&clean);
    let start = tiff - 8;
    let size = usize::from(u16::from_be_bytes(
        clean[start + 2..start + 4].try_into().unwrap(),
    ));
    let mut segments = vec![clean[start..start + 2 + size].to_vec()];
    let attributes = mpf_attributes(false);

    for (offset, replacement) in [(30, 5), (41, 3), (45, 1)] {
        let mut invalid = attributes.clone();

        invalid[offset] = replacement;
        segments.push(invalid);
    }

    let mut trailing = attributes[4..].to_vec();

    trailing.extend_from_slice(b"location");
    segments.push(jpeg_segment(0xe2, &trailing));

    for segment in segments {
        let mut jpeg = hdr_with_secondary_mpf(&segment);
        let original = jpeg.clone();

        assert!(strip_in_place(&mut jpeg, MetadataFormat::Jpeg).is_err());
        assert_eq!(jpeg, original);
    }
}

/// A packet about the gain map of a phone, with something else in it.
fn apple_xmp(extra: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:HDRGainMap="http://ns.apple.com/HDRGainMap/1.0/"><HDRGainMap:HDRGainMapVersion>131072</HDRGainMap:HDRGainMapVersion>{extra}</rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

#[test]
fn only_the_gain_map_is_left_of_a_mixed_packet() {
    for extra in [
        r#"<evil:GPS xmlns:evil="http://ns.adobe.com/exif/1.0/">location</evil:GPS>"#,
        "<!-- location -->",
        r#"<rdf:Description rdf:about="location"/>"#,
        r#"<rdf:Description xmlns:location="http://ns.adobe.com/xmp/note/"/>"#,
        r"<?private location?>",
        "location",
    ] {
        let mut jpeg = jpeg_with_xmp(&apple_xmp(extra));

        jpeg.splice(2..2, jpeg_segment(0xe1, b"Exif\0\0location"));
        strip_in_place(&mut jpeg, MetadataFormat::Jpeg).unwrap();
        let clean = String::from_utf8_lossy(&jpeg);

        assert!(!clean.contains("location"), "{clean}");
        assert!(
            clean.contains(">131072</HDRGainMap:HDRGainMapVersion>"),
            "{clean}"
        );
    }
}

#[test]
fn an_unknown_word_about_the_gain_map_changes_nothing() {
    for extra in [
        r"<HDRGainMap:HDRGainMapHeadroom><![CDATA[location]]></HDRGainMap:HDRGainMapHeadroom>",
        r"<HDRGainMap:HDRGainMapCurve>2</HDRGainMap:HDRGainMapCurve>",
        r#"<rdf:Description HDRGainMap:HDRGainMapCurve="2"/>"#,
        r#"<note xmlns="note"><HDRGainMap:HDRGainMapHeadroom>2</HDRGainMap:HDRGainMapHeadroom></note>"#,
    ] {
        let mut jpeg = jpeg_with_xmp(&apple_xmp(extra));

        jpeg.splice(2..2, jpeg_segment(0xe1, b"Exif\0\0location"));
        let original = jpeg.clone();

        assert!(strip_in_place(&mut jpeg, MetadataFormat::Jpeg).is_err());
        assert_eq!(jpeg, original);
    }

    let aliased = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:HDRGainMap="http://ns.adobe.com/exif/1.0/" HDRGainMap:GPSLatitude="location"/></rdf:RDF></x:xmpmeta>"#;
    let mut jpeg = jpeg_with_xmp(aliased);

    strip_in_place(&mut jpeg, MetadataFormat::Jpeg).unwrap();
    assert_eq!(
        jpeg,
        [0xff, 0xd8, 0xff, 0xd9],
        "it has only the prefix of one"
    );
}

#[test]
fn many_small_chunks_use_bounded_underlying_read_and_seek_operations() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Counted {
        cursor: Cursor<Vec<u8>>,
        reads: Arc<AtomicUsize>,
        seeks: Arc<AtomicUsize>,
    }
    impl Read for Counted {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            self.cursor.read(bytes)
        }
    }
    impl Seek for Counted {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.seeks.fetch_add(1, Ordering::Relaxed);
            self.cursor.seek(position)
        }
    }
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();

    png_chunk(&mut png, b"eXIf", b"location");

    for _ in 0..50_000 {
        png_chunk(&mut png, b"IDAT", &[0]);
    }

    png_chunk(&mut png, b"IEND", &[]);
    let length = u64::try_from(png.len()).unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let seeks = Arc::new(AtomicUsize::new(0));
    let reader = Counted {
        cursor: Cursor::new(png),
        reads: Arc::clone(&reads),
        seeks: Arc::clone(&seeks),
    };
    let mut payload = UploadPayload::from_reader(
        reader,
        length,
        "image.data".into(),
        "application/octet-stream".into(),
    );

    payload.remove_exif().unwrap();
    assert!(
        reads.load(Ordering::Relaxed) < 2_000,
        "tiny chunks caused too many unbuffered reads"
    );
    assert!(
        seeks.load(Ordering::Relaxed) < 2_000,
        "tiny chunks caused {} underlying seeks",
        seeks.load(Ordering::Relaxed)
    );
}

#[test]
fn malformed_image_containers_fail_before_any_mutation() {
    for (mut bytes, format) in [
        (
            vec![0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff],
            MetadataFormat::Jpeg,
        ),
        (
            b"\x89PNG\r\n\x1a\n\xff\xff\xff\xffeXIf".to_vec(),
            MetadataFormat::Png,
        ),
        (
            b"RIFF\x0c\0\0\0WEBPEXIF\xff\xff\xff\xff".to_vec(),
            MetadataFormat::Webp,
        ),
        (
            [&gif(&[COMMENT]), &b"\x21\xfe\x09cut"[..]].concat(),
            MetadataFormat::Gif,
        ),
        (gif(&[COMMENT, b"\x42"]), MetadataFormat::Gif),
    ] {
        let original = bytes.clone();

        assert!(strip_in_place(&mut bytes, format).is_err());
        assert_eq!(bytes, original);
    }
}

fn small_image(format: image::ImageFormat) -> Vec<u8> {
    let image = image::DynamicImage::new_rgb8(1, 1);
    let mut encoded = Cursor::new(Vec::new());

    image.write_to(&mut encoded, format).unwrap();
    let bytes = encoded.into_inner();

    assert!(bytes.len() < IO_BUFFER_BYTES);
    bytes
}

fn serve_multipart_image(listener: &std::net::TcpListener, expected: &[u8]) {
    let (mut stream, _) = listener.accept().unwrap();

    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    let (header_end, content_length) = loop {
        let count = stream.read(&mut buffer).unwrap();

        assert!(count > 0);
        request.extend_from_slice(&buffer[..count]);

        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let header_end = end + 4;
            let headers = std::str::from_utf8(&request[..header_end]).unwrap();
            let length = headers
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|value| value.trim().parse::<usize>().unwrap())
                })
                .unwrap();

            break (header_end, length);
        }
    };

    while request.len() - header_end < content_length {
        let count = stream.read(&mut buffer).unwrap();

        assert!(count > 0, "upload body ended early");
        request.extend_from_slice(&buffer[..count]);
    }

    let body = &request[header_end..];

    assert!(
        body.windows(expected.len()).any(|bytes| bytes == expected),
        "multipart body omitted or truncated the inspected image"
    );
    let response = format!(
        r#"{{"data":{{"originalName":"image","size":{},"link":"https://files.example/image","deleteLink":"https://files.example/delete/token","expiresAt":"2026-09-09T00:00:00Z"}}}}"#,
        expected.len()
    );

    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response).unwrap();
}

#[test]
fn small_metadata_free_file_and_reader_images_upload_completely_after_inspection() {
    use crate::upload::{UploadClient, UploadRoute, UploadTarget, UploaderKind};
    let directory = tempfile::tempdir().unwrap();

    for format in [
        image::ImageFormat::Png,
        image::ImageFormat::Jpeg,
        image::ImageFormat::WebP,
    ] {
        let image = small_image(format);
        let path = directory.path().join("image.data");

        std::fs::write(&path, &image).unwrap();
        let mut payloads = [
            UploadPayload::from_path(&path).unwrap(),
            UploadPayload::from_reader(
                Cursor::new(image.clone()),
                u64::try_from(image.len()).unwrap(),
                "image.data".into(),
                "application/octet-stream".into(),
            ),
        ];

        for payload in &mut payloads {
            payload.remove_exif().unwrap();
        }

        for payload in payloads {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
            let expected = image.clone();
            let server = std::thread::spawn(move || serve_multipart_image(&listener, &expected));
            let target = UploadTarget {
                kind: UploaderKind::Custom,
                custom_url: endpoint,
                ..UploadTarget::default()
            };
            let client = UploadClient::for_target(&target, &UploadRoute::Direct).unwrap();

            client.upload(payload, 60).unwrap();
            server.join().unwrap();
        }
    }
}

// These packets follow libultrahdr's generateXmpForPrimaryImage and
// generateXmpForSecondaryImage schemas, including its fixed toolkit string.
const GOOGLE_SECONDARY_XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 5.1.2"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/" hdrgm:Version="1.0" hdrgm:GainMapMin="0" hdrgm:GainMapMax="2" hdrgm:Gamma="1" hdrgm:OffsetSDR="0.015625" hdrgm:OffsetHDR="0.015625" hdrgm:HDRCapacityMin="0" hdrgm:HDRCapacityMax="2" hdrgm:BaseRenditionIsHDR="False"/></rdf:RDF></x:xmpmeta>"#;

/// What libultrahdr writes into the gain map of every file.
const ENCODER_COMMENT: &[u8] =
    b"Source: google libuhdr v1.4.0, Coder: libjpeg v80, Attrib: GainMap Image";

fn google_primary_xmp(length: usize) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 5.1.2"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="http://ns.google.com/photos/1.0/container/item/" xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/" hdrgm:Version="1.0"><Container:Directory><rdf:Seq><rdf:li rdf:parseType="Resource"><Container:Item Item:Semantic="Primary" Item:Mime="image/jpeg"/></rdf:li><rdf:li rdf:parseType="Resource"><Container:Item Item:Semantic="GainMap" Item:Mime="image/jpeg" Item:Length="{length}"/></rdf:li></rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

fn add_jpeg_xmp(jpeg: &mut Vec<u8>, xml: &str) {
    let mut packet = xmp::HEADER.to_vec();

    packet.extend_from_slice(xml.as_bytes());
    jpeg.splice(2..2, jpeg_segment(0xe1, &packet));
}

/// The two images of an HDR photo, the first one with a location.
///
/// `gain_map_segment` is one more segment in the second.
fn google_hdr_images(gain_map_segment: &[u8], primary_extra: &str) -> (Vec<u8>, Vec<u8>) {
    let mut secondary = small_image(image::ImageFormat::Jpeg);

    secondary.splice(2..2, jpeg_segment(0xfe, ENCODER_COMMENT));
    add_jpeg_xmp(&mut secondary, GOOGLE_SECONDARY_XMP);
    secondary.splice(2..2, gain_map_segment.iter().copied());

    let primary_xmp = google_primary_xmp(secondary.len()).replace(
        "Item:Semantic=\"Primary\"",
        &format!("Item:Semantic=\"Primary\" {primary_extra}"),
    );
    let mut primary = small_image(image::ImageFormat::Jpeg);

    add_jpeg_xmp(&mut primary, &primary_xmp);
    primary.splice(2..2, jpeg_segment(0xe1, b"Exif\0\0location"));
    primary.extend_from_slice(&secondary);
    (primary, secondary)
}

#[test]
fn libultrahdr_packets_survive_primary_cleaning_with_unchanged_gainmap_lengths() {
    let (mut jpeg, secondary) = google_hdr_images(&[], "");
    let before = image::load_from_memory(&jpeg).unwrap().to_rgba8();

    strip_in_place(&mut jpeg, MetadataFormat::Jpeg).unwrap();
    assert_eq!(image::load_from_memory(&jpeg).unwrap().to_rgba8(), before);
    assert!(jpeg.ends_with(&secondary));
    let mut pieces = Pieces::new(MetadataFormat::Jpeg, u64::try_from(jpeg.len()).unwrap());
    let mut reference = None;

    while let Some(piece) = pieces.next(&mut Cursor::new(jpeg.as_slice())).unwrap() {
        assert!(!matches!(piece.kind, PieceKind::Drop));

        if let PieceKind::HdrXmp { lengths, clean } = piece.kind {
            reference = reference.or(lengths.gain_map);
            assert!(clean.is_none(), "there is nothing else in it");
        }
    }

    assert_eq!(reference, Some(u64::try_from(secondary.len()).unwrap()));
}

#[test]
fn google_length_or_padding_references_are_never_left_stale_by_cleaning() {
    let location = jpeg_segment(0xe1, b"Exif\0\0location");
    let told = [ENCODER_COMMENT, b" by somebody"].concat();
    let author = jpeg_segment(0xfe, &told);

    for (gain_map_segment, primary_extra) in [
        (location.as_slice(), ""),
        (author.as_slice(), ""),
        (&[], "Item:Length=\"100\""),
        (&[], "Item:Padding=\"1\""),
    ] {
        let (mut jpeg, _) = google_hdr_images(gain_map_segment, primary_extra);
        let original = jpeg.clone();
        let error = strip_in_place(&mut jpeg, MetadataFormat::Jpeg).unwrap_err();

        assert!(error.to_string().contains("HDR XMP"));
        assert_eq!(jpeg, original);
    }
}

/// What a Pixel phone writes about a photo with a gain map of this length, and with a film.
fn pixel_xmp(gain_map: usize) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 5.1.0-jc003">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about=""
        xmlns:xmpNote="http://ns.adobe.com/xmp/note/"
        xmlns:GCamera="http://ns.google.com/photos/1.0/camera/"
        xmlns:Container="http://ns.google.com/photos/1.0/container/"
        xmlns:Item="http://ns.google.com/photos/1.0/container/item/"
        xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/"
      xmpNote:HasExtendedXMP="0123456789ABCDEF"
      GCamera:MotionPhoto="1"
      GCamera:MotionPhotoPresentationTimestampUs="1500000"
      hdrgm:Version="1.0">
      <Container:Directory>
        <rdf:Seq>
          <rdf:li rdf:parseType="Resource">
            <Container:Item
              Item:Mime="image/jpeg" Item:Semantic="Primary" Item:Length="0" Item:Padding="0"/>
          </rdf:li>
          <rdf:li rdf:parseType="Resource">
            <Container:Item
              Item:Mime="image/jpeg" Item:Semantic="GainMap" Item:Length="{gain_map}"/>
          </rdf:li>
          <rdf:li rdf:parseType="Resource">
            <Container:Item
              Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="24"/>
          </rdf:li>
        </rdf:Seq>
      </Container:Directory>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#
    )
}

/// The beginning of a film that a phone puts behind a photo.
const FILM: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0isommp42";

#[test]
fn a_photo_ends_with_its_picture() {
    let samsung = b"\0\0\x01\x0a\x0e\0\0\0Image_UTC_Data1766476800000SEFH\x6b\0\0\0SEFT";

    // Without the interface, nothing in here can write a GIF.
    let gif =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

    for (picture, mime) in [
        (small_image(image::ImageFormat::Jpeg), "image/jpeg"),
        (small_image(image::ImageFormat::Png), "image/png"),
        (small_image(image::ImageFormat::WebP), "image/webp"),
        (gif.to_vec(), "image/gif"),
    ] {
        for behind in [&samsung[..], FILM, &[0; 32], b"\xff", b"\xff\xff\xff"] {
            let photo = [&picture[..], behind].concat();
            let length = u64::try_from(photo.len()).unwrap();
            let mut payloads = [
                UploadPayload::from_bytes(photo.clone(), "photo".into(), mime.into()),
                UploadPayload::from_reader(Cursor::new(photo), length, "photo".into(), mime.into()),
            ];

            for payload in &mut payloads {
                payload.remove_exif().unwrap();
                assert_eq!(payload_bytes(payload), picture, "{mime}");
            }
        }
    }
}

#[test]
fn an_hdr_motion_photo_keeps_its_gain_map_and_loses_its_film() {
    let mut gain_map = small_image(image::ImageFormat::Jpeg);
    let mut photo = small_image(image::ImageFormat::Jpeg);

    add_jpeg_xmp(&mut gain_map, GOOGLE_SECONDARY_XMP);
    add_jpeg_xmp(&mut photo, &pixel_xmp(gain_map.len()));
    photo.splice(2..2, jpeg_segment(0xe1, b"Exif\0\0location"));
    photo.extend_from_slice(&gain_map);
    let picture = image::load_from_memory(&photo).unwrap().to_rgba8();

    photo.extend_from_slice(FILM);
    strip_in_place(&mut photo, MetadataFormat::Jpeg).unwrap();
    assert_eq!(image::load_from_memory(&photo).unwrap().to_rgba8(), picture);
    assert!(photo.ends_with(&gain_map));

    let mut expected = small_image(image::ImageFormat::Jpeg);

    // One line, although the phone has written it on many.
    let packet = format!(
        concat!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/""#,
            r#" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#""#,
            r#" xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/""#,
            r#" xmlns:Container="http://ns.google.com/photos/1.0/container/""#,
            r#" xmlns:Item="http://ns.google.com/photos/1.0/container/item/">"#,
            r#"<rdf:RDF><rdf:Description rdf:about="" hdrgm:Version="1.0">"#,
            r#"<Container:Directory><rdf:Seq><rdf:li rdf:parseType="Resource">"#,
            r#"<Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary"/></rdf:li>"#,
            r#"<rdf:li rdf:parseType="Resource">"#,
            r#"<Container:Item Item:Mime="image/jpeg" Item:Semantic="GainMap" Item:Length="{}"/>"#,
            r#"</rdf:li></rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#
        ),
        gain_map.len()
    );

    add_jpeg_xmp(&mut expected, &packet);
    expected.extend_from_slice(&gain_map);
    assert_eq!(photo, expected);
}

/// Clean a photo as a file, as a reader, and in memory, or nothing if somebody has to decide about it.
fn cleaned(photo: &[u8]) -> Option<Vec<u8>> {
    let directory = tempfile::tempdir().unwrap();
    let name = "photo.jpg";
    let [file, reader, bytes] = payloads(directory.path(), name, photo).map(|mut payload| {
        let result = payload.remove_exif();
        let bytes = payload_bytes(&mut payload);

        match result {
            Ok(()) => Some(bytes),

            Err(error) => {
                assert!(error.is::<MetadataStays>(), "{error:#}");
                assert_eq!(bytes, photo);

                None
            }
        }
    });

    assert_eq!(std::fs::read(directory.path().join(name)).unwrap(), photo);
    assert_eq!(bytes, file);
    assert_eq!(bytes, reader);
    bytes
}

#[test]
fn a_second_picture_stays_only_if_it_is_the_gain_map() {
    let picture = small_image(image::ImageFormat::Jpeg);
    let mut hdr = picture.clone();

    assert_eq!(cleaned(&[SDR, SDR].concat()), cleaned(SDR));
    assert_eq!(
        cleaned(&[&picture[..], &picture, SDR].concat()).as_ref(),
        Some(&picture)
    );

    // Some programs tell of the gain map only in the picture before it.
    add_jpeg_xmp(&mut hdr, &google_primary_xmp(picture.len()));
    hdr.extend_from_slice(&picture);
    assert_eq!(cleaned(&hdr).as_ref(), Some(&hdr));
    assert_eq!(cleaned(&[&hdr[..], SDR].concat()), Some(hdr));

    // Others tell of it only in itself.
    let clean = cleaned(HDR).unwrap();

    assert_eq!(cleaned(&[HDR, SDR].concat()), Some(clean));
}

/// The two images of an HDR photo without its table and without metadata.
fn hdr_images() -> (Vec<u8>, Vec<u8>) {
    let clean = cleaned(HDR).unwrap();
    let (tiff, _, gain_map) = mpf_image_locations(&clean);
    let table_start = tiff - 8;
    let table_end = tiff - 6 + usize::from(clean[tiff - 6]) * 256 + usize::from(clean[tiff - 5]);

    (
        [&clean[..table_start], &clean[table_end..gain_map]].concat(),
        clean[gain_map..].to_vec(),
    )
}

#[test]
fn the_preview_of_a_camera_goes_with_the_table_that_leads_to_it() {
    let clean = cleaned(HDR).unwrap();
    let (picture, gain_map) = hdr_images();
    let (tiff, table, secondary) = mpf_image_locations(&clean);
    let photo = |between: &[u8]| {
        let mut photo = [&clean[..secondary], between].concat();
        let start = u32::try_from(photo.len() - tiff).unwrap();

        write_u32(&mut photo, table + 24, start, false);
        photo
    };

    for between in [&[][..], &[0; 6]] {
        let preview = [&photo(between)[..], SDR].concat();

        assert_eq!(cleaned(&preview).as_ref(), Some(&picture));
    }

    // Without the gain map the photo would look different.
    assert_eq!(cleaned(&[photo(&[0; 6]), gain_map].concat()), None);
}

/// A photo of these images, and a table that leads to them. Its last entries can be `unused`.
fn photo_with_mpf(images: &[&[u8]], unused: usize) -> Vec<u8> {
    let count = u32::try_from(images.len()).unwrap();
    let mut table = b"MPF\0MM\0*\0\0\0\x08\0\x03".to_vec();

    table.extend_from_slice(b"\xb0\0\0\x07\0\0\0\x040100");
    table.extend_from_slice(b"\xb0\x01\0\x04\0\0\0\x01");
    table.extend_from_slice(&count.to_be_bytes());
    table.extend_from_slice(b"\xb0\x02\0\x07");
    table.extend_from_slice(&(count * 16).to_be_bytes());
    table.extend_from_slice(&[0, 0, 0, 50, 0, 0, 0, 0]);

    let room = 16 * (images.len() + unused);
    // The offsets count from behind the first four letters.
    let after_table = table.len() - 4 + room;
    let mut offset = after_table + images[0].len() - 2;

    for (index, image) in images.iter().enumerate() {
        let size = image.len() + if index == 0 { 8 + after_table } else { 0 };
        let start = if index == 0 { 0 } else { offset };

        table.extend_from_slice(&[0, 3, 0, 0]);
        table.extend_from_slice(&u32::try_from(size).unwrap().to_be_bytes());
        table.extend_from_slice(&u32::try_from(start).unwrap().to_be_bytes());
        table.extend_from_slice(&[0; 4]);
        offset += if index == 0 { 0 } else { image.len() };
    }

    table.resize(table.len() + 16 * unused, 0);
    let mut photo = images.concat();

    photo.splice(2..2, jpeg_segment(0xe2, &table));
    photo
}

#[test]
fn a_preview_beside_the_gain_map_goes_and_the_gain_map_stays() {
    let (picture, gain_map) = hdr_images();

    for (images, gone) in [
        (&[&picture[..], SDR, &gain_map][..], 1),
        (&[&picture, &gain_map, SDR], 1),
        (&[&picture, SDR, SDR, &gain_map, SDR], 3),
    ] {
        let expected = photo_with_mpf(&[&picture, &gain_map], gone);
        let mut photo = photo_with_mpf(images, 0);

        assert_eq!(cleaned(&photo).as_ref(), Some(&expected));

        // The picture can name the images that belong to it by their numbers.
        photo[2 + 4 + 4 + 50 + 12..][..4].copy_from_slice(&[0, 2, 0, 3]);
        assert_eq!(cleaned(&photo).as_ref(), Some(&expected));
        assert_eq!(cleaned(&expected), Some(expected));
    }

    // The gain map says that it is the third image, and it is the second one now.
    let mut number = mpf_attributes(false);
    let mut numbered = gain_map.clone();

    *number.iter_mut().rfind(|byte| **byte == 2).unwrap() = 3;
    numbered.splice(2..2, number);
    assert_eq!(
        cleaned(&photo_with_mpf(&[&picture, SDR, &numbered], 0)),
        Some(photo_with_mpf(&[&picture, &gain_map], 1))
    );

    // Google tells of the gain map in the picture, and how long it is.
    let (photo, gain_map) = google_hdr_images(&[], "");
    let picture = photo.strip_suffix(&gain_map[..]).unwrap();

    assert_eq!(
        cleaned(&[picture, SDR, &gain_map].concat()),
        cleaned(&photo)
    );
}

/// The same photo with the smallest bytes first in the table of [`photo_with_mpf`].
fn little_endian(mut photo: Vec<u8>, entries: usize) -> Vec<u8> {
    let tags = [2, 2, 4, 1, 1, 1, 1, 2, 2, 4, 4, 2, 2, 4, 4];
    let mut position = 14;

    photo[10..position].copy_from_slice(b"II*\0");

    for size in [4, 2]
        .into_iter()
        .chain(tags)
        .chain([4])
        .chain([4, 4, 4, 2, 2].repeat(entries))
    {
        photo[position..position + size].reverse();
        position += size;
    }

    photo
}

#[test]
fn a_table_of_images_stays_only_if_everything_in_it_is_known() {
    let (picture, gain_map) = hdr_images();
    let located = [
        &picture[..2],
        &jpeg_segment(0xe1, b"Exif\0\0location"),
        &picture[2..],
    ]
    .concat();

    for little in [false, true] {
        let in_order = |photo| {
            if little {
                little_endian(photo, 2)
            } else {
                photo
            }
        };
        // Zeros are where the entries of images were that are gone.
        let expected = in_order(photo_with_mpf(&[&picture, &gain_map], 1));

        for picture in [&picture, &located] {
            let photo = photo_with_mpf(&[picture, &gain_map], 1);
            // The entries begin on the last four bytes of the directory, and those are zeros.
            let shifted = [&b"\0\0\0\x2e\0\0\0\0"[..], &photo[64..92], &[0; 4]].concat();

            assert_eq!(cleaned(&in_order(photo.clone())).as_ref(), Some(&expected));

            for (what, place, bytes) in [
                ("a list of names", 20, &b"\xb0\x03"[..]),
                ("two versions", 32, b"\xb0\0\0\x07\0\0\0\x040100"),
                ("another version", 28, b"0200"),
                ("another number of images", 40, b"\0\0\0\x03"),
                ("entries on their directory", 52, &shifted),
                ("one more directory", 56, b"\0\0\0\x54"),
                ("a note behind the entries", 95, b"location"),
            ] {
                let mut photo = photo.clone();

                photo[place..place + bytes.len()].copy_from_slice(bytes);
                assert_eq!(cleaned(&in_order(photo)), None, "{what}");
            }
        }
    }
}

#[test]
fn an_entry_without_an_image_of_its_own_goes_from_the_table() {
    let (picture, gain_map) = hdr_images();
    let located = [
        &picture[..2],
        &jpeg_segment(0xe1, b"Exif\0\0location"),
        &picture[2..],
    ]
    .concat();
    let expected = photo_with_mpf(&[&picture, &gain_map], 1);

    for picture in [&picture, &located] {
        // The first text leads to nowhere, the second one leads to the picture once more.
        for text in [b"name of somebody", b"a name\0\0\0\0\0\0name"] {
            let mut photo = photo_with_mpf(&[picture, &gain_map], 1);

            // The table counts three images, and the text is the entry of the third one.
            photo[43] = 3;
            photo[51] = 48;
            photo[92..108].copy_from_slice(text);
            assert_eq!(cleaned(&photo).as_ref(), Some(&expected));
        }
    }
}

#[test]
fn a_note_in_a_table_that_leads_to_no_gain_map_goes_with_it() {
    let (picture, gain_map) = hdr_images();

    for other in [SDR, &gain_map] {
        let mut photo = photo_with_mpf(&[&picture, other], 1);

        photo[95..103].copy_from_slice(b"location");

        if other != SDR {
            // Another program has taken the gain map away.
            photo.truncate(photo.len() - other.len());
        }

        assert_eq!(cleaned(&photo).as_ref(), Some(&picture));
    }
}

#[test]
fn a_table_on_its_own_directory_is_not_written_again() {
    // It is as long as the place of the second directory below says.
    let gain_map = [
        &[0xff, 0xd8][..],
        &jpeg_segment(0xe2, &[ISO_GAIN_MAP, &[1; 12]].concat()),
        &[0xff, 0xd9],
    ]
    .concat();
    let picture = [
        &[0xff, 0xd8][..],
        &jpeg_segment(0xe1, b"Exif\0\0location"),
        &jpeg_segment(0xe2, &[ISO_GAIN_MAP, &[0; 4]].concat()),
        &[0xff, 0xd9],
    ]
    .concat();
    let entry = |attribute: &[u8; 4], size: u32, place: u32| {
        [
            &attribute[..],
            &size.to_be_bytes(),
            &place.to_be_bytes(),
            &[0; 4],
        ]
        .concat()
    };
    let nowhere = 0x0010_0000;
    let directory = [
        &b"\0\x03\xb0\0\0\x07\0\0\0\x040100"[..],
        b"\xb0\x01\0\x04\0\0\0\x01\0\0\0\x05",
        b"\xb0\x02\0\x07\0\0\0\x50\0\0\0\0",
        &[0; 4],
    ]
    .concat();
    let table = |gain_map: u32| {
        [
            b"MPF\0",
            // The first entry is the header as well, and its size is the place of the directory.
            &entry(b"MM\0*", 80, gain_map)[..],
            &entry(&[0; 4], 0, 0),
            &entry(&[0; 4], 0, nowhere),
            // With the size of the gain map it leads here, to a directory with one image.
            &entry(b"\0\x01\xb0\x02", 0x0007_0000, nowhere),
            &entry(&[0; 4], 0, nowhere),
            &directory,
        ]
        .concat()
    };
    let photo = |place: u32| {
        [
            &picture[..2],
            &jpeg_segment(0xe2, &table(place)),
            &picture[2..],
        ]
        .concat()
    };
    let place = u32::try_from(photo(0).len() - 10).unwrap();

    assert_eq!(gain_map.len(), 48);
    assert_eq!(cleaned(&[&photo(place)[..], &gain_map].concat()), None);
}

/// The two images of an HDR photo that tells of its gain map only as ISO 21496-1 wants it.
fn iso_images() -> [Vec<u8>; 2] {
    [&[0; 4][..], &[0, 0, 0, 0, 0x40, 1, 2, 3]].map(|numbers| {
        let mut image = small_image(image::ImageFormat::Jpeg);

        image.splice(2..2, jpeg_segment(0xe2, &[ISO_GAIN_MAP, numbers].concat()));
        image
    })
}

/// Clean HDR photos of Google and Apple, and one after ISO 21496-1.
fn hdr_photos() -> [Vec<u8>; 3] {
    let [picture, gain_map] = iso_images();

    [
        google_hdr_images(&[], "").0,
        HDR.to_vec(),
        photo_with_mpf(&[&picture, &gain_map], 0),
    ]
    .map(|photo| cleaned(&photo).unwrap())
}

#[test]
fn another_photo_goes_with_its_gain_map() {
    let ordinary = small_image(image::ImageFormat::Jpeg);
    let hdr = hdr_photos();
    // A camera has a table as well, and it leads to nothing but its preview.
    let with_preview = photo_with_mpf(&[&ordinary, SDR], 0);

    for photo in &hdr {
        assert_eq!(cleaned(photo).as_ref(), Some(photo), "both images stay");

        for picture in [&ordinary, &with_preview] {
            assert_eq!(
                cleaned(&[&picture[..], photo].concat()).as_ref(),
                Some(&ordinary)
            );
        }

        for first in &hdr {
            assert_eq!(
                cleaned(&[&first[..], photo].concat()).as_ref(),
                Some(first),
                "one gain map is enough"
            );
        }

        // Nobody can tell what has become of the gain map that the first image speaks of.
        let mut alone = ordinary.clone();

        add_jpeg_xmp(&mut alone, &google_primary_xmp(9));
        assert_eq!(cleaned(&[&alone[..], photo].concat()), None);
        assert_eq!(cleaned(&[&alone[..], &ordinary].concat()), None);
    }
}

#[test]
fn a_picture_without_its_gain_map_does_not_get_that_of_another_photo() {
    let version = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/" hdrgm:Version="1.0"/></rdf:RDF>"#;
    let ordinary = small_image(image::ImageFormat::Jpeg);
    let [iso, gain_map] = iso_images();
    let mut stale = photo_with_mpf(&[&iso, &gain_map], 0);

    stale.truncate(stale.len() - gain_map.len());

    let [without_length, only_version] = [&google_primary_xmp(0), version].map(|xmp| {
        let mut picture = ordinary.clone();

        add_jpeg_xmp(&mut picture, xmp);
        cleaned(&picture).unwrap()
    });

    for photo in hdr_photos() {
        for (picture, expected) in [
            (&iso, &iso),
            (&without_length, &without_length),
            (&only_version, &only_version),
            (&stale, &iso),
        ] {
            assert_eq!(
                cleaned(&[&picture[..], &photo].concat()).as_ref(),
                Some(expected)
            );
        }

        // Somebody has to decide if the table of the picture leads to that gain map.
        let length = u64::try_from(photo.len()).unwrap();
        let end = jpeg_end(&mut Cursor::new(photo.as_slice()), length, 0).unwrap();
        let (first, other) = photo.split_at(usize::try_from(end).unwrap());

        assert_eq!(
            cleaned(&photo_with_mpf(&[&ordinary, first, other], 0)),
            None
        );
    }

    // Only the first image of a photo has a table, whatever else it says.
    let mut curved = ordinary;

    curved.splice(2..2, jpeg_segment(0xea, b"AROT\0\0\0\0\0\0"));
    let mut photo = photo_with_mpf(&[&curved, &gain_map], 0);

    assert_eq!(cleaned(&[&iso[..], &photo].concat()).as_ref(), Some(&iso));

    // It stays the first image if nobody can read the table, here for want of its byte order.
    photo[2 + 4 + 4] = b'X';
    assert_eq!(cleaned(&[&iso[..], &photo].concat()).as_ref(), Some(&iso));

    // A gain map can say in one place what it is, and in another one only the version.
    let mut both = gain_map;

    add_jpeg_xmp(&mut both, version);
    let photo = [&iso[..], &both].concat();

    assert_eq!(cleaned(&photo).as_ref(), Some(&photo));
}

#[test]
fn the_first_image_of_another_photo_is_no_gain_map_even_if_the_length_is_right() {
    let ordinary = small_image(image::ImageFormat::Jpeg);
    let [iso, gain_map] = iso_images();
    let mut google = ordinary.clone();
    let with_table = photo_with_mpf(&[&ordinary, &gain_map], 0);

    add_jpeg_xmp(&mut google, &google_primary_xmp(0));

    for other in [
        &iso,
        &cleaned(&google).unwrap(),
        with_table.strip_suffix(gain_map.as_slice()).unwrap(),
    ] {
        let mut picture = ordinary.clone();

        add_jpeg_xmp(&mut picture, &google_primary_xmp(other.len()));

        // Nobody can tell what has become of the gain map that the picture speaks of.
        assert_eq!(cleaned(&[&picture, other, &gain_map].concat()), None);
        assert_eq!(cleaned(&[picture.as_slice(), other].concat()), None);
    }
}

/// Little-endian, as phones write it: the camera was held upright, and then a location.
const TURNED: &[u8] = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0location";

/// A WebP file of these chunks behind the picture, with the flags that promise them.
fn webp(flags: u8, chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let picture = small_image(image::ImageFormat::WebP);
    let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();

    webp.extend_from_slice(&[flags, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    webp.extend_from_slice(&picture[12..]);

    for (kind, data) in chunks {
        webp.extend_from_slice(*kind);
        webp.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        webp.extend_from_slice(data);
        webp.resize(webp.len().next_multiple_of(2), 0);
    }

    let size = u32::try_from(webp.len() - 8).unwrap();

    webp[4..8].copy_from_slice(&size.to_le_bytes());
    webp
}

#[test]
fn a_photo_stays_turned() {
    let exif = [exif::HEADER, TURNED].concat();
    let mut jpeg = small_image(image::ImageFormat::Jpeg);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();

    jpeg.splice(2..2, jpeg_segment(0xe1, &exif));
    png_chunk(&mut png, b"eXIf", TURNED);
    let mut png_photo = small_image(image::ImageFormat::Png);

    // Behind the size of the picture.
    png_photo.splice(33..33, png[8..].iter().copied());

    for (mut photo, format) in [
        (jpeg, MetadataFormat::Jpeg),
        (png_photo, MetadataFormat::Png),
        (
            webp(0x0c, &[(b"EXIF", TURNED), (b"XMP ", b"location")]),
            MetadataFormat::Webp,
        ),
        (webp(0x08, &[(b"EXIF", &exif)]), MetadataFormat::Webp),
    ] {
        for is_changed in [true, false] {
            assert_eq!(strip_in_place(&mut photo, format).unwrap(), is_changed);
            let mut decoder = image::ImageReader::new(Cursor::new(photo.as_slice()))
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();

            assert_eq!(
                image::ImageDecoder::orientation(&mut decoder).unwrap(),
                image::metadata::Orientation::Rotate90,
                "{format:?}"
            );
            assert!(!photo.windows(8).any(|part| part == b"location"));
        }

        if format == MetadataFormat::Webp {
            assert_eq!(photo[20], 0x08, "there is a turn and no XMP");
        }
    }
}

#[test]
fn only_known_parts_of_a_picture_stay() {
    let credentials = b"\0\0\0\x1ajumb\0\0\0\x12jumdc2pa of somebody";
    let picture = small_image(image::ImageFormat::Jpeg);
    let numbers = b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0";
    let colors = b"Adobe\0\x64\0\0\0\0\x01";
    let kept = [
        jpeg_segment(0xe0, &[&numbers[..], b"AMPF"].concat()),
        jpeg_segment(0xe2, b"ICC_PROFILE\0\x01\x01profile"),
        jpeg_segment(0xe2, b"urn:iso:std:iso:ts:21496:-1\0\0\0\0\0"),
        jpeg_segment(0xea, b"AROT\0\0\0\0\0\0"),
        jpeg_segment(0xee, colors),
    ]
    .concat();
    let foreign: Vec<u8> = [
        (0xe0, &b"JFXX\0\x10a small picture"[..]),
        (0xe1, b"FLIR\0\x01\0\0heat"),
        (0xe2, b"FPXR\0places"),
        (0xe5, b"anything"),
        (0xe6, b"GoPro\0places"),
        (0xeb, &[b"JP\0\x01\0\0\0\x01", &credentials[..]].concat()),
        (0xec, b"Ducky\0\x01\0\x04\0\0\0\x50"),
        (0xee, b"Adobe"),
    ]
    .into_iter()
    .flat_map(|(marker, data)| jpeg_segment(marker, data))
    .collect();
    let jpeg = |segments: &[&[u8]]| [&picture[..2], &segments.concat(), &picture[2..]].concat();

    let mut told = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut clean = told.clone();

    for (kind, is_kept) in [
        (b"IHDR", true),
        (b"tIME", false),
        (b"caBX", false),
        (b"prVt", false),
        (b"pHYs", true),
        (b"mDCV", true),
        (b"acTL", true),
        (b"gmAP", true),
        (b"gdAT", true),
        (b"IDAT", true),
        (b"fdAT", true),
        (b"IEND", true),
    ] {
        png_chunk(&mut told, kind, credentials);

        if is_kept {
            png_chunk(&mut clean, kind, credentials);
        }
    }

    for (mut told, clean, format) in [
        (
            jpeg(&[&kept, &foreign]),
            jpeg(&[&kept]),
            MetadataFormat::Jpeg,
        ),
        // A small picture and a rest in segments that are needed.
        (
            jpeg(&[
                &jpeg_segment(0xe0, &[&numbers[..12], &[1, 1, 9, 9, 9]].concat()),
                &jpeg_segment(0xee, &[&colors[..], b"somebody"].concat()),
            ]),
            jpeg(&[&jpeg_segment(0xe0, numbers), &jpeg_segment(0xee, colors)]),
            MetadataFormat::Jpeg,
        ),
        (told, clean, MetadataFormat::Png),
        (
            webp(0, &[(b"C2PA", credentials), (b"ABCD", b"anything")]),
            webp(0, &[]),
            MetadataFormat::Webp,
        ),
    ] {
        let length = u64::try_from(told.len()).unwrap();
        let (mut file, _) = strip_to_file(&mut Cursor::new(&told), length, format)
            .unwrap()
            .unwrap();
        let mut streamed = Vec::new();

        file.read_to_end(&mut streamed).unwrap();
        assert_eq!(streamed, clean, "{format:?}");
        assert!(strip_in_place(&mut told, format).unwrap());
        assert_eq!(told, clean, "{format:?}");
        assert!(!strip_in_place(&mut told, format).unwrap(), "{format:?}");
    }
}

#[test]
fn somebody_decides_about_an_image_that_cannot_be_cleaned() {
    let xmp = apple_xmp(r"<HDRGainMap:HDRGainMapCurve>2</HDRGainMap:HDRGainMapCurve>");

    for (bytes, mime, words) in [
        (jpeg_with_xmp(&xmp), "image/jpeg", "this JPEG file"),
        (b"\x89PNG\r\n\x1a\n\0\0".to_vec(), "", "this PNG file"),
        (b"BM not a PNG".to_vec(), "image/png", "this PNG file"),
    ] {
        let mut payload = UploadPayload::from_bytes(bytes.clone(), "photo".into(), mime.into());
        let error = payload.remove_exif().unwrap_err();
        let explained = crate::upload::Explanation::of(error.as_ref());

        assert!(error.is::<MetadataStays>());
        assert_eq!(
            explained.words,
            format!("ShareR cannot remove metadata from {words}")
        );
        assert!(explained.details.is_some());
        assert_eq!(payload_bytes(&mut payload), bytes);
    }
}

#[test]
fn a_drive_that_fails_leads_to_no_question() {
    struct Broken(Cursor<Vec<u8>>);

    impl Read for Broken {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            if self.0.position() > 16 {
                return Err(io::Error::other("the drive is gone"));
            }

            self.0.read(bytes)
        }
    }

    impl Seek for Broken {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.0.seek(position)
        }
    }

    let photo = [small_image(image::ImageFormat::Jpeg), vec![0; 4096]].concat();
    let length = u64::try_from(photo.len()).unwrap();
    let reader = Broken(Cursor::new(photo));
    let mut payload =
        UploadPayload::from_reader(reader, length, "photo".into(), "image/jpeg".into());
    let error = payload.remove_exif().unwrap_err();

    assert!(!error.is::<MetadataStays>());
    assert!(format!("{error:#}").contains("the drive is gone"));
}
