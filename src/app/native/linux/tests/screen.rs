//! What a capture sees of an X11 desktop: its displays, colors, and windows.

use image::RgbaImage;
use sharer::{
    capture::{NormalizedRegion, RegionCapturer, ScreenInUse, freeze_displays},
    config::CaptureResolution,
};

use x11rb::protocol::randr::MonitorInfo;

use super::*;

/// Put a plain rectangle above everything. Only the X server knows how it stores the color.
fn paint(x11: &X11, color: [u8; 3], [x, y, width, height]: [u16; 4]) -> u32 {
    let colors = x11.connection.setup().roots[0].default_colormap;
    let [red, green, blue] = color.map(|part| u16::from(part) * 257);
    let pixel = x11
        .connection
        .alloc_color(colors, red, green, blue)
        .unwrap()
        .reply()
        .unwrap()
        .pixel;
    let window = x11.connection.generate_id().unwrap();

    x11.connection
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            x11.root,
            x.try_into().unwrap(),
            y.try_into().unwrap(),
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(pixel),
        )
        .unwrap();
    x11.connection.map_window(window).unwrap();
    // The answer comes after the server has painted.
    x11.connection.get_input_focus().unwrap().reply().unwrap();

    window
}

/// The first frame of a recording. The region is in the pixels of this display.
fn frame(screen: &CapturedScreen, [x, y, width, height]: [u16; 4]) -> RgbaImage {
    let (across, down) = screen.selector_dimensions();
    // A quarter of a pixel more, so that rounding does not take a whole one away.
    let share = |pixels: u16, whole: u32| (f32::from(pixels) + 0.25) / whole.to_f32().unwrap();
    let region = NormalizedRegion::new([
        share(x, across),
        share(y, down),
        share(width, across),
        share(height, down),
    ]);
    let mut capturer = RegionCapturer::new(
        &screen.chosen_region(region).unwrap(),
        CaptureResolution::Native,
        false,
        std::time::Instant::now,
    )
    .unwrap();
    let (width, height) = capturer.dimensions();

    RgbaImage::from_raw(width, height, capturer.capture_rgba().unwrap().unwrap()).unwrap()
}

/// Look at the desktop while its programs draw everything in twice the size.
fn in_twice_the_size<T>(x11: &X11, look: impl FnOnce() -> T) -> T {
    let resources = AtomEnum::RESOURCE_MANAGER;

    x11.connection
        .change_property8(
            PropMode::REPLACE,
            x11.root,
            resources,
            AtomEnum::STRING,
            b"Xft.dpi:\t192\n",
        )
        .unwrap();
    x11.connection.sync().unwrap();

    let seen = look();

    x11.connection
        .delete_property(x11.root, resources.into())
        .unwrap();
    x11.connection.sync().unwrap();

    seen
}

/// Whether two colors are the same, apart from what a display with few of them cannot show.
fn is_close(shown: [u8; 4], painted: [u8; 3]) -> bool {
    const COARSEST_STEP: u8 = 8;

    let [red, green, blue, alpha] = shown;

    alpha == u8::MAX
        && [red, green, blue]
            .into_iter()
            .zip(painted)
            .all(|(shown, painted)| match painted {
                0 | u8::MAX => shown == painted,
                _ => shown.abs_diff(painted) <= COARSEST_STEP,
            })
}

#[test]
#[ignore = "requires an X server with a window manager"]
fn a_scaled_desktop_is_captured_in_its_own_pixels_and_colors() {
    const COLORS: [[u8; 3]; 7] = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 255],
        [0, 0, 0],
        [200, 120, 40],
        [30, 90, 210],
    ];
    const STRIPE: u16 = 15;
    // An odd width leaves a gap at the end of every line if a pixel has two bytes.
    const WIDTH: u16 = STRIPE * 7;
    const HEIGHT: u16 = 20;

    let (_alone, x11) = connect();
    let whole = &x11.connection.setup().roots[0];
    let (left, top) = (
        whole.width_in_pixels / 2 + 1,
        whole.height_in_pixels / 2 + 1,
    );
    let mut place = left;
    let stripes = COLORS.map(|color| {
        let stripe = paint(&x11, color, [place, top, STRIPE, HEIGHT]);

        place += STRIPE;
        stripe
    });

    let (screen, film) = in_twice_the_size(&x11, || {
        let screen = freeze_displays().unwrap().swap_remove(0);
        let film = frame(&screen, [left, top, WIDTH, HEIGHT]);

        (screen, film)
    });

    for stripe in stripes {
        x11.connection.destroy_window(stripe).unwrap();
    }

    x11.connection.sync().unwrap();

    assert_eq!(
        screen.selector_dimensions(),
        (whole.width_in_pixels.into(), whole.height_in_pixels.into())
    );
    assert_eq!(film.dimensions(), (WIDTH.into(), HEIGHT.into()));

    for (x, y, pixel) in film.enumerate_pixels() {
        let painted = COLORS[usize::try_from(x).unwrap() / usize::from(STRIPE)];

        assert!(
            is_close(pixel.0, painted),
            "{x}, {y}: {pixel:?} is not {painted:?}"
        );
    }
}

#[test]
#[ignore = "requires an X server with a window manager"]
fn a_scaled_desktop_with_a_palette_is_not_recorded() {
    let (_alone, x11) = connect();

    // The other screens do not need xcap, which would record another place.
    if x11.connection.setup().roots[0].root_depth != 8 {
        return;
    }

    let refused = in_twice_the_size(&x11, || {
        let screen = freeze_displays().unwrap().swap_remove(0);
        let region = NormalizedRegion::new([0.5, 0.5, 0.25, 0.25]);

        RegionCapturer::new(
            &screen.chosen_region(region).unwrap(),
            CaptureResolution::Native,
            false,
            std::time::Instant::now,
        )
        .err()
    });

    assert!(
        refused
            .unwrap()
            .to_string()
            .contains("recording a scaled desktop")
    );
}

/// What `xrandr --setmonitor` makes. An output can be missing, as in the second half of a display.
fn monitor(x11: &X11, name: &str, [x, y, width, height]: [u16; 4], outputs: &[u32]) -> MonitorInfo {
    MonitorInfo {
        name: x11.atom(name).unwrap(),
        x: x.try_into().unwrap(),
        y: y.try_into().unwrap(),
        width,
        height,
        outputs: outputs.to_vec(),
        ..MonitorInfo::default()
    }
}

#[test]
#[ignore = "requires an X server with a window manager"]
fn every_display_is_captured_once_whatever_is_connected_to_it() {
    let (_alone, x11) = connect();
    let whole = &x11.connection.setup().roots[0];
    let (width, height) = (whole.width_in_pixels, whole.height_in_pixels);
    let half = width / 2;
    let rest = width - half;
    let physical = x11.connection.randr_get_monitors(x11.root, true).unwrap();
    let physical = physical.reply().unwrap().monitors.swap_remove(0);
    let monitors = [
        monitor(&x11, "left", [0, 0, half, height], &physical.outputs),
        // The desktop ends before this one does.
        monitor(&x11, "right", [half, 0, width, height], &[]),
        monitor(&x11, "clone of right", [half, 0, rest, height], &[]),
        monitor(&x11, "beyond", [width, 0, half, height], &[]),
    ];
    let names = monitors.each_ref().map(|monitor| monitor.name);
    let colors = [[255, 0, 0], [0, 0, 255]];
    let windows = [
        paint(&x11, colors[0], [half - 21, 10, 21, 20]),
        paint(&x11, colors[1], [half, 10, 21, 20]),
    ];

    for monitor in monitors {
        x11.connection.randr_set_monitor(x11.root, monitor).unwrap();
    }

    x11.connection.sync().unwrap();

    let places = x11.monitors();
    let screens = freeze_displays();
    let films = screens.as_ref().map(|screens| {
        screens
            .iter()
            .zip([half - 21, 0])
            .map(|(screen, x)| frame(screen, [x, 10, 21, 20]))
            .collect::<Vec<_>>()
    });

    for name in names {
        x11.connection.randr_delete_monitor(x11.root, name).unwrap();
    }

    for window in windows {
        x11.connection.destroy_window(window).unwrap();
    }

    x11.connection.sync().unwrap();

    let screens = screens.as_ref().unwrap().iter().map(|screen| {
        let ((x, y), (width, height)) = (screen.selector_position(), screen.selector_dimensions());

        PhysicalBounds {
            x,
            y,
            width,
            height,
        }
    });
    let screens = screens.collect::<Vec<_>>();

    assert_eq!(
        screens,
        [(0, half), (half, rest)].map(|(x, width)| PhysicalBounds {
            x: x.into(),
            y: 0,
            width: width.into(),
            height: height.into(),
        })
    );

    // The overlay of a display fills this place with the picture.
    let mut places = places.unwrap();

    places.dedup();
    assert_eq!(places, screens);

    for (film, color) in films.unwrap().iter().zip(colors) {
        assert!(
            film.pixels().all(|pixel| is_close(pixel.0, color)),
            "{color:?}"
        );
    }
}

/// Open a window that fills the screen, above all others.
fn open_filling(x11: &Rc<X11>, title: &str) -> NativeWindow {
    let window = open_window(x11);

    x11.connection
        .change_property8(
            PropMode::REPLACE,
            window.id,
            x11.atom("_NET_WM_NAME").unwrap(),
            x11.atom("UTF8_STRING").unwrap(),
            title.as_bytes(),
        )
        .unwrap();
    wait_until("shown", || {
        window.is_on_screen() && x11.desktop(window.id).is_some()
    });
    x11.fill(window.id, Filling::WorkArea).unwrap();
    wait_until("maximized", || is_offered(title));

    window
}

/// Whether a click takes the window with this title, and a region and a full screen are named so.
fn is_offered(title: &str) -> bool {
    let screen = freeze_displays().unwrap().swap_remove(0);
    let clicked = screen.window_target_at([0.5, 0.5]);
    let whole = NormalizedRegion::new([0.0, 0.0, 1.0, 1.0]);

    clicked.is_some_and(|(_, clicked)| clicked == title)
        && screen.window_title_for_region(whole) == Some(title)
        && ScreenInUse::find().window_title().as_deref() == Some(title)
}

#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_of_another_desktop_is_not_offered_and_gives_no_name() {
    const NORMAL_STATE: u32 = 1;

    let (_alone, x11) = connect();
    let seen = open_filling(&x11, "Seen");
    let other = open_filling(&x11, "Other");
    let here = x11.desktop(other.id).unwrap();
    let number = x11.atom("_NET_WM_DESKTOP").unwrap();

    // Openbox takes it off the screen, but lists it above the others as before.
    ask_window_manager(&other, "_NET_WM_DESKTOP", [here + 1, 2, 0, 0, 0]);
    wait_until("gone", || !x11.is_viewable(other.id));
    assert_eq!(x11.stacking().unwrap().last(), Some(&other.id));
    assert!(is_offered("Seen"));

    ask_window_manager(&other, "_NET_WM_DESKTOP", [here, 2, 0, 0, 0]);
    wait_until("back", || x11.is_viewable(other.id));
    assert!(is_offered("Other"));

    // Mutter leaves it mapped, and says that nobody sees it.
    let property = x11.atom("WM_STATE").unwrap();

    for (state, offered) in [(ICONIC_STATE, "Seen"), (NORMAL_STATE, "Other")] {
        x11.connection
            .change_property32(PropMode::REPLACE, other.id, property, property, &[state, 0])
            .unwrap();
        x11.connection.sync().unwrap();
        assert!(x11.is_viewable(other.id));
        assert!(is_offered(offered));
    }

    // KWin does not say it, so only the number does.
    x11.stand_on(other.id, here + 1).unwrap();
    x11.connection.sync().unwrap();
    assert!(x11.is_viewable(other.id));
    assert!(is_offered("Seen"));

    x11.stand_on(other.id, EVERY_DESKTOP).unwrap();
    x11.connection.sync().unwrap();
    assert!(is_offered("Other"), "on every desktop");

    x11.connection.delete_property(other.id, number).unwrap();
    x11.connection.sync().unwrap();
    assert!(is_offered("Other"), "without a number");

    for window in [seen, other] {
        x11.connection.destroy_window(window.id).unwrap();
    }

    x11.connection.sync().unwrap();
}
