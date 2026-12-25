use super::*;

const SECRETS: [&str; 4] = ["location", "author", "Pixel", "0123456789"];

fn packet(attributes: &str, inside: &str) -> String {
    format!(
        r#"<?xpacket begin="" id="author"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{RDF}"><rdf:Description rdf:about="" {attributes}>{inside}</rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

fn clean(xml: &str) -> (String, Lengths) {
    match rest(xml.as_bytes()).unwrap() {
        Rest::Part(clean, lengths) => (clean, lengths),
        rest => panic!("a part should stay, not {rest:?}"),
    }
}

#[test]
fn a_packet_without_a_gain_map_goes() {
    let film = format!(
        r#"xmlns:C="{CONTAINER}" xmlns:I="{ITEM}" xmlns:g="http://ns.google.com/photos/1.0/camera/" g:MotionPhoto="1""#
    );
    let directory = r#"<C:Directory><rdf:Seq><rdf:li rdf:parseType="Resource"><C:Item I:Mime="video/mp4" I:Semantic="MotionPhoto" I:Length="400"/></rdf:li></rdf:Seq></C:Directory>"#;

    assert_eq!(
        rest(packet(&film, directory).as_bytes()).unwrap(),
        Rest::Nothing
    );
}

#[test]
fn a_clean_packet_can_be_read_again_and_stays_as_it_is() {
    let attributes = format!(
        r#"xmlns:hdr="{ADOBE_HDR}" xmlns:e="http://ns.adobe.com/exif/1.0/" e:GPSLatitude="location" hdr:Version="1.0" hdr:HDRCapacityMax="2.5""#
    );
    // Lightroom writes a list where the colors have different numbers.
    let inside = r"<hdr:GainMapMax><rdf:Seq><rdf:li>1.5</rdf:li><rdf:li>2.5</rdf:li></rdf:Seq></hdr:GainMapMax><e:Artist>author</e:Artist>";
    let (clean, lengths) = clean(&packet(&attributes, inside));

    assert_eq!(lengths, Lengths::default());
    assert_eq!(rest(clean.as_bytes()).unwrap(), Rest::All(lengths));

    for secret in SECRETS {
        assert!(!clean.contains(secret), "{clean}");
    }

    let document = Document::parse(&clean).unwrap();
    let description = document
        .descendants()
        .find(|node| node.tag_name().name() == "Description")
        .unwrap();
    let numbers = document
        .descendants()
        .filter(|node| node.tag_name().name() == "li")
        .filter_map(|node| node.text())
        .collect::<Vec<_>>();

    assert_eq!(description.attribute((ADOBE_HDR, "Version")), Some("1.0"));
    assert_eq!(
        description.attribute((ADOBE_HDR, "HDRCapacityMax")),
        Some("2.5")
    );
    assert_eq!(numbers, ["1.5", "2.5"]);
}

#[test]
fn a_picture_that_has_a_gain_map_is_not_one() {
    let version = format!(r#"xmlns:hdrgm="{ADOBE_HDR}" hdrgm:Version="1.0""#);
    let directory = format!(r#"<C:Directory xmlns:C="{CONTAINER}"/>"#);
    let headroom =
        format!(r#"<h:HDRGainMapHeadroom xmlns:h="{APPLE_HDR}">2</h:HDRGainMapHeadroom>"#);
    let strength = r#"hdrgm:GainMapMax="2""#;

    for (attributes, inside, expected) in [
        (version.clone(), "", Some(Role::Picture)),
        (version.clone(), &directory, Some(Role::Picture)),
        (
            format!("{version} {strength}"),
            &directory,
            Some(Role::Picture),
        ),
        (format!("{version} {strength}"), "", Some(Role::GainMap)),
        (
            version,
            "<hdrgm:GainMapMax>2</hdrgm:GainMapMax>",
            Some(Role::GainMap),
        ),
        (String::new(), &headroom, Some(Role::GainMap)),
        (String::new(), &directory, None),
        (String::new(), "", None),
    ] {
        let packet = packet(&attributes, inside);

        assert_eq!(role(packet.as_bytes()).unwrap(), expected, "{packet}");
    }
}

#[test]
fn a_length_that_nobody_could_correct_is_told() {
    let attributes = format!(
        r#"xmlns:Container="{CONTAINER}" xmlns:Item="{ITEM}" xmlns:hdrgm="{ADOBE_HDR}" hdrgm:Version="1.0""#
    );
    let item = |of: &str| {
        format!(
            r#"<Container:Directory><rdf:Seq><rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" {of}/></rdf:li></rdf:Seq></Container:Directory>"#
        )
    };

    for (of, gain_map, is_unknown) in [
        (
            r#"Item:Semantic="GainMap" Item:Length="77""#,
            Some(77),
            false,
        ),
        (
            r#"Item:Semantic="Primary" Item:Length="0" Item:Padding="0""#,
            None,
            false,
        ),
        (r#"Item:Semantic="Primary" Item:Padding="9""#, None, true),
        (r#"Item:Semantic="Primary" Item:Length="9""#, None, true),
    ] {
        let (_, lengths) = clean(&packet(&attributes, &item(of)));

        assert_eq!(lengths.gain_map, gain_map, "{of}");
        assert_eq!(lengths.is_unknown, is_unknown, "{of}");
    }

    for odd in [
        item(r#"Item:Semantic="GainMap" Item:Length="many""#),
        item(r#"Item:Semantic="GainMap""#).replace("image/jpeg", "image/heic"),
        item(r#"Item:Semantic="GainMap""#).replace(
            "/></rdf:li>",
            "><Item:Length>77</Item:Length></Container:Item></rdf:li>",
        ),
    ] {
        assert!(rest(packet(&attributes, &odd).as_bytes()).is_err(), "{odd}");
    }
}

#[test]
fn a_packet_of_countless_levels_is_not_followed() {
    let attributes = format!(r#"xmlns:hdrgm="{ADOBE_HDR}" hdrgm:Version="1.0""#);
    let levels = |open: &str, count| open.repeat(count) + &"</rdf:li>".repeat(count);

    // The three elements around them count as well.
    assert!(rest(packet(&attributes, &levels("<rdf:li>", DEEPEST - 3)).as_bytes()).is_ok());

    for open in [
        "<rdf:li>",
        r#"<rdf:li a="/>">"#,
        r#"<rdf:li a='"' b="/>">"#,
        "<rdf:li><!-- </rdf:li> -->",
        "<rdf:li><![CDATA[</rdf:li>]]>",
        "<rdf:li><?a </rdf:li> ?>",
    ] {
        for count in [DEEPEST - 2, 20_000] {
            let packet = packet(&attributes, &levels(open, count));
            let error = rest(packet.as_bytes()).unwrap_err();

            assert_eq!(error.to_string(), "its XMP has too many levels", "{open}");
        }
    }
}
