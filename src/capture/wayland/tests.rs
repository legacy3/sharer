//! Displays that a compositor describes, and one that says what a test tells it.

use super::{
    fake::{Answer, Screen, start},
    *,
};
use crate::capture::{DesktopRegion, freeze_wayland};
use wayland_client::protocol::wl_output::Transform;

const LEFT: Screen = Screen {
    name: Some("FAKE-1"),
    size: (40, 30),
};
const RIGHT: Screen = Screen {
    name: Some("FAKE-2"),
    size: (60, 20),
};

const fn place(x: i32, y: i32, width: u32, height: u32) -> DesktopBounds {
    DesktopBounds {
        x,
        y,
        width,
        height,
    }
}

/// A picture where every pixel says where it is.
fn numbered(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let byte = |value: u32| u8::try_from(value).unwrap();

        image::Rgba([byte(x), byte(y), 0, 255])
    })
}

fn identity(name: Option<&str>, place: DesktopBounds) -> WaylandIdentity {
    WaylandIdentity {
        number: 0,
        connector: name.map(ToOwned::to_owned),
        place,
    }
}

/// Displays that the compositor calls like this and puts there.
fn displays<const COUNT: usize>(described: [(Option<&str>, DesktopBounds); COUNT]) -> Vec<Display> {
    line_up(
        described
            .into_iter()
            .enumerate()
            .map(|(number, (name, place))| {
                let identity = WaylandIdentity {
                    number,
                    ..identity(name, place)
                };

                (identity, numbered(place.width, place.height))
            }),
    )
}

/// Some compositors report the same place for every display.
fn named<const COUNT: usize>(sizes: [(&str, u32, u32); COUNT]) -> Vec<Display> {
    displays(sizes.map(|(name, width, height)| (Some(name), place(0, 0, width, height))))
}

/// A session with a compositor that answers like this.
fn session(screens: &[Screen], answers: &[Answer]) -> Session {
    Session {
        compositor: Compositor::over(&start(screens, answers)).unwrap(),
    }
}

/// A region of 20 × 10 pixels that somebody has chosen on a display.
fn chosen(display: &Display, x: i32, y: i32) -> ChosenRegion {
    ChosenRegion {
        region: DesktopRegion {
            x: display.bounds.x + x,
            y: display.bounds.y + y,
            width: 20,
            height: 10,
        },
        display: display.bounds,
        wayland: Some(display.identity.clone()),
    }
}

#[test]
fn a_scaled_display_is_kept_whole() {
    // The compositor says 100 × 60, and the picture has twice as many pixels.
    let desktop = numbered(200, 120);
    let pictures = cut_apart(&desktop, &[place(0, 0, 100, 60)]);

    assert_eq!(pictures, [desktop]);
}

#[test]
fn a_picture_of_the_desktop_is_cut_where_its_displays_meet() {
    // The second display is left of the first one and a bit lower.
    let places = [place(0, 0, 60, 40), place(-40, 10, 40, 30)];
    let pictures = cut_apart(&numbered(200, 80), &places);

    assert_eq!(pictures[0].dimensions(), (120, 80));
    assert_eq!(pictures[0].get_pixel(0, 0).0[..2], [80, 0]);
    assert_eq!(pictures[1].dimensions(), (80, 60));
    assert_eq!(pictures[1].get_pixel(0, 0).0[..2], [0, 20]);
}

#[test]
fn a_region_is_cut_out_of_the_display_that_has_it() {
    let displays = named([("DP-1", 200, 120), ("eDP-1", 90, 60)]);
    let (display, crop) = find(&displays, &chosen(&displays[1], 30, 40)).unwrap();
    let picture = cut(&displays[display].picture, crop);

    assert_eq!(display, 1);
    assert_eq!(picture.dimensions(), (20, 10));
    assert_eq!(picture.get_pixel(0, 0).0[..2], [30, 40]);
}

/// The recording asks the compositor once more, after somebody has chosen the region.
#[test]
fn a_region_is_never_cut_out_of_another_display() {
    let before = named([("DP-1", 100, 60), ("DP-2", 100, 60)]);
    let region = chosen(&before[1], 20, 10);

    for (changed, after) in [
        // The place of the region is on the first display now.
        ("wider", named([("DP-1", 160, 60), ("DP-2", 100, 60)])),
        ("swapped", named([("DP-2", 100, 60), ("DP-1", 100, 60)])),
        ("larger", named([("DP-1", 100, 60), ("DP-2", 200, 120)])),
        ("replaced", named([("DP-1", 100, 60), ("DP-3", 100, 60)])),
    ] {
        let error = find(&after, &region).unwrap_err();

        assert_eq!(error.to_string(), DISPLAYS_CHANGED, "{changed}");
    }

    assert_eq!(find(&before, &region).unwrap().0, 1);
}

/// The compositor can list its displays in another order at any time.
#[test]
fn displays_without_a_name_are_told_apart_by_their_places() {
    let (left, right) = (place(0, 0, 100, 60), place(100, 0, 100, 60));
    let before = displays([(None, left), (None, right)]);
    let region = chosen(&before[1], 20, 10);

    assert_eq!(find(&before, &region).unwrap().0, 1);

    let after = displays([(None, right), (None, left)]);
    let error = find(&after, &region).unwrap_err();

    assert_eq!(error.to_string(), DISPLAYS_CHANGED);
}

/// The first one was switched off when somebody has chosen the region on the second one.
#[test]
fn displays_without_a_name_at_the_same_place_are_told_apart_by_their_numbers() {
    let same = place(0, 0, 100, 60);
    let mut before = displays([(None, same)]);

    before[0].identity.number = 1;

    let region = chosen(&before[0], 20, 10);

    assert_eq!(find(&before, &region).unwrap().0, 0);

    let error = find(&displays([(None, same), (None, same)]), &region).unwrap_err();

    assert_eq!(error.to_string(), DISPLAYS_CHANGED);
}

#[test]
fn a_display_that_is_switched_off_costs_only_its_own_picture() {
    use Answer::{LateRefusal, Picture, Refusal};

    for (answers, screen, number) in [
        ([Refusal, Picture], RIGHT, 1),
        ([LateRefusal, Picture], RIGHT, 1),
        ([Picture, Refusal], LEFT, 0),
    ] {
        let mut displays = session(&[LEFT, RIGHT], &answers).capture().unwrap();
        let display = displays.remove(0);

        assert!(displays.is_empty(), "{answers:?}");
        assert_eq!(display.picture.dimensions(), screen.size, "{answers:?}");
        assert_eq!(display.identity.connector.as_deref(), screen.name);
        assert_eq!(display.identity.number, number, "{answers:?}");
    }

    let error = session(&[LEFT, RIGHT], &[Refusal, Refusal])
        .capture()
        .unwrap_err();

    assert_eq!(
        format!("{error:#}"),
        "the compositor returned no picture: the compositor refused the picture"
    );
}

/// Without a name, the interface finds the display by its number.
#[test]
fn a_display_keeps_its_number_when_one_before_it_is_switched_off() {
    let nameless = [LEFT, RIGHT].map(|screen| Screen {
        name: None,
        ..screen
    });
    let screens = freeze_wayland(session(&nameless, &[Answer::Refusal])).unwrap();

    assert_eq!(screens.len(), 1);
    assert_eq!(screens[0].selector_dimensions(), RIGHT.size);
    assert_eq!(
        (screens[0].connector(), screens[0].number()),
        (None, Some(1))
    );
}

#[test]
fn a_recording_finds_its_display_when_one_before_it_is_gone() {
    let mut before = session(&[RIGHT], &[]).capture().unwrap().remove(0);

    // Another one was in the list before it, but switched off.
    before.identity.number = 1;

    let film = session(&[RIGHT], &[])
        .record(&chosen(&before, 30, 10), Pointer::Hidden)
        .unwrap();

    assert_eq!(film.capture().unwrap().dimensions(), (20, 10));
}

#[test]
fn a_recording_stays_on_its_display_when_one_before_it_is_switched_off() {
    use Answer::{Picture, Refusal};

    let screens = [LEFT, RIGHT];
    let displays = session(&screens, &[Refusal]).capture().unwrap();
    let region = chosen(&displays[0], 30, 10);
    // A picture of the first display would be too small.
    let film = session(&screens, &[Refusal])
        .record(&region, Pointer::Hidden)
        .unwrap();

    assert_eq!(film.capture().unwrap().dimensions(), (20, 10));

    // It is switched on again before the recording begins.
    let error = session(&screens, &[Picture])
        .record(&region, Pointer::Hidden)
        .unwrap_err();

    assert_eq!(error.to_string(), DISPLAYS_CHANGED);

    // The chosen one is switched off meanwhile.
    let film = session(&screens, &[Refusal, Picture, Refusal])
        .record(&region, Pointer::Hidden)
        .unwrap();

    assert_eq!(
        film.capture().unwrap_err().to_string(),
        "the compositor refused the picture"
    );
}

/// The picture has the same size afterwards, so that alone tells nothing.
#[test]
fn a_recording_ends_when_its_display_is_turned() {
    use Answer::{Picture, PictureAfterTurn};

    let screens = [LEFT, RIGHT];
    let displays = session(&screens, &[]).capture().unwrap();
    let region = chosen(&displays[1], 30, 10);

    for transform in [Transform::_90, Transform::_180] {
        let answers = [
            Picture,
            Picture,
            Picture,
            PictureAfterTurn(0, transform),
            PictureAfterTurn(1, transform),
        ];
        let film = session(&screens, &answers)
            .record(&region, Pointer::Hidden)
            .unwrap();

        film.capture().unwrap();
        film.capture().unwrap();
        assert_eq!(film.capture().unwrap_err().to_string(), CHANGED);
    }
}

#[test]
fn a_display_that_is_turned_during_a_capture_gives_no_picture() {
    // This is heard while the compositor is asked about the first display.
    let answers = [Answer::PictureAfterTurn(1, Transform::_90)];
    let error = session(&[LEFT, RIGHT], &answers).capture().unwrap_err();

    assert_eq!(
        format!("{error:#}"),
        "the compositor returned no picture: the display has changed"
    );
}

/// The title of a window on another display would become the name of the file.
#[test]
fn the_main_display_is_found_at_the_x_server_only_by_its_name() {
    let (left, right) = (place(0, 0, 100, 60), place(100, 0, 90, 60));
    let seen = |name: &str, bounds, is_main| XDisplay {
        name: name.to_owned(),
        is_main,
        bounds,
    };
    let names = [Some("DP-1"), Some("eDP-1")];
    let reversed = [seen("eDP-1", right, false), seen("DP-1", left, false)];
    let primary = [seen("DP-1", left, false), seen("eDP-1", right, true)];
    let foreign = [
        seen("XWAYLAND0", left, false),
        seen("XWAYLAND1", right, false),
    ];

    assert_eq!(seen_by_x(&names, &reversed), Some(left));
    assert_eq!(seen_by_x(&names, &primary), Some(right));
    // Nobody knows which one is meant.
    assert_eq!(seen_by_x(&names, &foreign), None);
    assert_eq!(seen_by_x(&[None, None], &primary), None);
    assert_eq!(seen_by_x(&names, &reversed[..1]), None);
    assert_eq!(seen_by_x(&[], &reversed), None);
    // Only one is possible.
    assert_eq!(seen_by_x(&names[..1], &foreign[..1]), Some(left));
    assert_eq!(seen_by_x(&[None], &foreign[..1]), Some(left));
}

#[test]
fn displays_do_not_overlap_whatever_their_scale_is() {
    let scaled = identity(Some("DP-1"), place(0, 0, 100, 60));
    let plain = identity(Some("eDP-1"), place(100, 0, 90, 60));
    let pictures = [
        (scaled.clone(), RgbaImage::new(200, 120)),
        (plain.clone(), RgbaImage::new(90, 60)),
    ];
    let displays = line_up(pictures.into_iter());

    assert_eq!(displays[0].bounds, place(0, 0, 200, 120));
    assert_eq!(displays[1].bounds, place(200, 0, 90, 60));
    assert_eq!(displays[0].identity, scaled);
    assert_eq!(displays[1].identity, plain);
}
