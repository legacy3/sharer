use super::*;

#[test]
fn recording_frame_budget_is_checked_in_physical_pixels() {
    assert_eq!(recording_frame_bytes((3840, 2160)).unwrap(), 33_177_600);
    assert_eq!(
        recording_frame_bytes((4096, 2048)).unwrap(),
        32 * 1024 * 1024
    );
    assert!(recording_frame_bytes((4096, 2049)).is_err());
    assert!(recording_frame_bytes((5120, 2880)).is_err());
    assert!(recording_frame_bytes((0, 1)).is_err());
    assert!(recording_frame_bytes((1, 0)).is_err());
    assert!(recording_frame_bytes((u32::MAX, u32::MAX)).is_err());
    assert!(recording_frame_bytes((16_383, 16_383)).is_err());
}

#[test]
fn every_resize_quality_produces_the_requested_dimensions() {
    let image = RgbaImage::from_fn(7, 5, |x, y| {
        image::Rgba([
            u8::try_from(x * 31).unwrap(),
            u8::try_from(y * 47).unwrap(),
            u8::try_from((x + y) * 19).unwrap(),
            255,
        ])
    });

    for quality in [
        ResizeQuality::Fast,
        ResizeQuality::Balanced,
        ResizeQuality::Sharp,
    ] {
        let resized = resize_rgba(&image, 3, 2, quality);

        assert_eq!(resized.dimensions(), (3, 2));
    }
}

#[test]
fn a_selector_preview_only_loses_pixels_of_huge_displays() {
    let preview = bounded_selector_preview(RgbaImage::new(8, 4), 8);

    assert_eq!(preview.dimensions(), (4, 2));

    for (width, height) in [(1920, 1080), (6016, 3384), (7680, 4320)] {
        assert_eq!(
            bounded_selector_dimensions(width, height, SELECTOR_PREVIEW_PIXELS),
            (width, height)
        );
    }
}

#[test]
fn a_huge_selector_downscale_allocates_only_the_bounded_output() {
    let image = RgbaImage::new(10_240, 4320);
    let mut preview = None;
    let allocations = allocation_counter::measure(|| {
        preview = Some(bounded_selector_preview(image, SELECTOR_PREVIEW_PIXELS));
    });
    let preview = preview.unwrap();
    let output_bytes =
        u64::from(preview.width()) * u64::from(preview.height()) * RGBA8_BYTES_PER_PIXEL;

    assert!(output_bytes <= SELECTOR_SOURCE_PREVIEW_BUDGET_BYTES);
    assert!(allocations.bytes_max <= SELECTOR_SOURCE_PREVIEW_BUDGET_BYTES);
}

#[cfg(target_os = "linux")]
#[test]
fn a_window_includes_its_title_bar_but_not_its_shadow() {
    let bounds = |(x, y, width, height)| DesktopBounds {
        x,
        y,
        width,
        height,
    };
    let client = bounds((100, 100, 600, 400));

    // Left, right, top and bottom.
    assert_eq!(
        x11::with_borders(client, [1, 1, 24, 3], [0; 4]),
        bounds((99, 76, 602, 427))
    );
    assert_eq!(
        x11::with_borders(client, [0; 4], [26, 26, 23, 29]),
        bounds((126, 123, 548, 348))
    );
    // Nonsense takes no window away.
    assert_eq!(x11::with_borders(client, [0; 4], [u32::MAX; 4]), client);
}

#[cfg(target_os = "linux")]
#[test]
fn a_window_of_another_virtual_desktop_is_not_on_the_screen() {
    let can_show = |own, current, displays: &[Option<usize>]| {
        let desktops = x11::VirtualDesktops {
            current,
            displays: displays.to_vec(),
        };

        desktops.can_show(own)
    };

    // Openbox and KWin name the first display for all of them.
    let displays = [Some(0); 3];

    assert!(can_show(Some(1), Some(1), &displays));
    assert!(!can_show(Some(2), Some(1), &displays));
    assert!(!can_show(Some(0), Some(1), &displays));
    assert!(
        can_show(Some(u32::MAX), Some(1), &displays),
        "on all of them"
    );
    assert!(
        can_show(None, Some(1), &displays),
        "a window without a number"
    );
    assert!(can_show(Some(2), None, &displays), "no virtual desktops");

    // The first and the third one belong to the first display of i3, the second to another.
    let displays = [Some(0), Some(1), Some(0)];

    assert!(can_show(Some(1), Some(0), &displays));
    assert!(can_show(Some(2), Some(1), &displays));
    assert!(!can_show(Some(2), Some(0), &displays));
    // Compiz has one large desktop, and its parts begin where there is no display.
    assert!(!can_show(Some(1), Some(0), &[None, None]));

    // Herbstluftwm names only one place, and awesome none, but each display shows another one.
    for displays in [[Some(0)].as_slice(), &[]] {
        assert!(can_show(Some(1), Some(0), displays));
        assert!(can_show(Some(0), Some(1), displays));
        assert!(can_show(Some(2), Some(1), displays));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_region_that_the_screen_has_lost_is_explained() {
    use x11rb::{
        errors::{ConnectionError, ReplyError},
        protocol::ErrorKind,
        x11_utils::X11Error,
    };

    let refused = |error_kind| {
        let error = X11Error {
            error_kind,
            error_code: 8,
            sequence: 7,
            bad_value: 543,
            minor_opcode: 0,
            major_opcode: 73,
            extension_name: None,
            request_name: Some("GetImage"),
        };

        format!("{:#}", x11::not_captured_because(error.into()))
    };
    let lost = ReplyError::from(ConnectionError::UnknownError);

    // The X server only says that something does not match.
    assert_eq!(refused(ErrorKind::Match), DISPLAYS_CHANGED);

    // Nobody knows why the others happen, so they keep their cause.
    assert!(refused(ErrorKind::Alloc).contains("Alloc"));
    assert!(format!("{:#}", x11::not_captured_because(lost)).contains("Unknown connection error"));
}

#[cfg(target_os = "linux")]
mod pointer {
    use image::Rgba;
    use x11rb::protocol::xfixes::GetCursorImageReply;

    use super::*;

    const GROUND: Rgba<u8> = Rgba([100, 100, 100, 255]);
    const RED: u32 = 0xff_ff_00_00;
    const NOTHING: u32 = 0;
    /// Half of blue, multiplied with its opacity as an X server does it.
    const HALF_BLUE: u32 = 0x80_00_00_80;

    /// Three by two pixels that point to the middle one of the first line.
    fn pointer((x, y): (i16, i16)) -> GetCursorImageReply {
        GetCursorImageReply {
            sequence: 0,
            length: 0,
            x,
            y,
            width: 3,
            height: 2,
            xhot: 1,
            yhot: 0,
            cursor_serial: 0,
            cursor_image: vec![RED, NOTHING, RED, HALF_BLUE, RED, RED],
        }
    }

    /// The pixels that the pointer changed, and their colors.
    fn changed(place: (i16, i16), region: (i32, i32)) -> Vec<(u32, u32, [u8; 3])> {
        let mut picture = RgbaImage::from_pixel(8, 6, GROUND);

        x11::draw_pointer(&mut picture, region, &pointer(place));

        picture
            .enumerate_pixels()
            .filter(|(_, _, pixel)| **pixel != GROUND)
            .map(|(x, y, Rgba([red, green, blue, alpha]))| {
                assert_eq!(*alpha, u8::MAX, "a capture has no holes");

                (x, y, [*red, *green, *blue])
            })
            .collect()
    }

    #[test]
    fn it_is_drawn_where_it_points_to() {
        let red = [255, 0, 0];

        assert_eq!(
            changed((-96, 43), (-100, 40)),
            [
                (3, 3, red),
                (5, 3, red),
                (3, 4, [50, 50, 178]),
                (4, 4, red),
                (5, 4, red),
            ]
        );
    }

    #[test]
    fn it_ends_at_the_edge_of_the_region() {
        let red = [255, 0, 0];

        // The corners on the left above and on the right below.
        assert_eq!(changed((0, -1), (0, 0)), [(0, 0, red), (1, 0, red)]);
        assert_eq!(changed((8, 5), (0, 0)), [(7, 5, red)]);
        assert_eq!(changed((50, 50), (0, 0)), []);
        assert_eq!(changed((-50, -50), (0, 0)), []);
    }
}

mod regions {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_region_in_units_holds_every_recorded_pixel() {
        // The second display has 150 %, so 1500 × 900 pixels are 1000 × 600 units.
        let bounds = DesktopBounds {
            x: 1920,
            y: 0,
            width: 1500,
            height: 900,
        };
        let screen = |units: Option<(u32, u32)>| CapturedScreen {
            wayland: units.map(|(width, height)| WaylandIdentity {
                number: 0,
                connector: None,
                place: DesktopBounds {
                    x: 1280,
                    y: 0,
                    width,
                    height,
                },
            }),
            ..CapturedScreen::new(RgbaImage::new(1, 1), None, bounds, Vec::new())
        };
        let region = |x, y, width, height| DesktopRegion {
            x,
            y,
            width,
            height,
        };
        let scaled = screen(Some((1000, 600)));

        for (pixels, units) in [
            (region(1920, 0, 1500, 900), [0, 0, 1000, 600]),
            (region(2220, 300, 600, 150), [200, 200, 400, 100]),
            // Both corners lie inside of a unit.
            (region(2221, 301, 600, 150), [200, 200, 401, 101]),
        ] {
            assert_eq!(scaled.region_in_units(pixels), Some(units), "{pixels:?}");
        }

        assert_eq!(scaled.region_in_units(region(0, 0, 10, 10)), None);
        assert_eq!(screen(None).region_in_units(region(1920, 0, 9, 9)), None);
    }

    #[test]
    fn normalized_region_maps_to_offset_desktop_coordinates() {
        let desktop = DesktopBounds {
            x: -1920,
            y: 100,
            width: 1920,
            height: 1080,
        };
        let region = NormalizedRegion::new([0.25, 0.5, 0.5, 0.25]);
        let bounds = normalized_desktop_bounds(desktop, region).unwrap();

        assert_eq!(
            bounds,
            DesktopRegion {
                x: -1440,
                y: 640,
                width: 960,
                height: 270,
            }
        );
    }

    #[test]
    fn a_chosen_region_belongs_to_the_display_as_it_was() {
        let screen = |origin| CapturedScreen::from_preview(RgbaImage::new(100, 60), origin);
        let region = NormalizedRegion::new([0.1, 0.5, 0.2, 0.2]);
        let chosen = screen((100, 0)).chosen_region(region).unwrap();
        let display = |x, width| DesktopBounds {
            x,
            y: 0,
            width,
            height: 60,
        };

        assert_eq!(chosen.region().x(), 110);
        assert!(chosen.is_on(display(100, 100)));

        // The region is inside of these as well, but at another place than before.
        assert!(!chosen.is_on(display(0, 200)));
        assert!(!chosen.is_on(display(100, 160)));
        assert!(!chosen.is_on(display(90, 100)));
    }

    #[test]
    fn hover_chooses_first_topmost_overlapping_window() {
        let top = [0.2, 0.2, 0.4, 0.4];
        let windows = [
            WindowRegion {
                bounds: top,
                desktop_bounds: DesktopBounds {
                    x: 384,
                    y: 216,
                    width: 768,
                    height: 432,
                },
                title: "Top".to_owned(),
            },
            WindowRegion {
                bounds: [0.0, 0.0, 1.0, 1.0],
                desktop_bounds: DesktopBounds {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                title: "Bottom".to_owned(),
            },
        ];

        assert_eq!(window_region_at(&windows, [0.3, 0.3]), Some(top));
        assert_eq!(window_region_at(&windows, [1.1, 0.5]), None);
        let selected = selection_region_at(&windows, [1.1, 0.5]);
        let full_display = [0.0, 0.0, 1.0, 1.0];

        assert!(
            selected
                .iter()
                .zip(full_display)
                .all(|(actual, expected)| (*actual - expected).abs() < f32::EPSILON)
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn nvidia_overlay_windows_are_not_snap_candidates() {
        assert!(!is_snap_candidate_title("NVIDIA GeForce Overlay DT"));
        assert!(!is_snap_candidate_title("NVIDIA GeForce Overlay"));
        assert!(is_snap_candidate_title("Visual Studio Code"));
    }

    #[cfg(windows)]
    #[test]
    fn nonactivating_tool_windows_are_overlays() {
        use ::windows::Win32::UI::WindowsAndMessaging::{
            WINDOW_EX_STYLE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        };

        assert!(is_overlay_style(WINDOW_EX_STYLE(
            WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0
        )));
        assert!(!is_overlay_style(WS_EX_LAYERED));
        assert!(!is_overlay_style(WS_EX_NOACTIVATE));
        assert!(!is_overlay_style(WS_EX_TOOLWINDOW));
    }

    #[cfg(windows)]
    #[test]
    fn nvidia_overlay_class_is_ignored() {
        assert!(is_ignored_overlay_class("CEF-OSC-WIDGET"));
        assert!(is_ignored_overlay_class("cef-osc-widget"));
        assert!(!is_ignored_overlay_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn snapped_window_bounds_preserve_exact_desktop_pixels() {
        let desktop = DesktopBounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let window = DesktopBounds {
            x: 17,
            y: 31,
            width: 901,
            height: 503,
        };
        let bounds = exact_window_bounds(desktop, window, 1920, 1080).unwrap();

        assert_eq!((bounds.x, bounds.y), (17, 31));
        assert_eq!((bounds.width, bounds.height), (901, 503));
    }
}

mod sdr {
    use super::*;

    #[test]
    fn generated_png_has_native_dimensions_and_no_optional_metadata() {
        let image = RgbaImage::from_pixel(17, 9, image::Rgba([12, 34, 56, 255]));
        let payload = encode_sdr_png(image, "private.png").unwrap();
        let bytes = payload.bytes().unwrap();
        let decoded = image::load_from_memory(bytes).unwrap();
        let mut chunks = Vec::new();
        let mut offset = 8;

        while offset + 12 <= bytes.len() {
            let length = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap());
            let end = offset + 12 + length as usize;

            if end > bytes.len() {
                break;
            }

            chunks.push(&bytes[offset + 4..offset + 8]);
            offset = end;
        }

        assert_eq!((decoded.width(), decoded.height()), (17, 9));

        for forbidden in [b"tEXt", b"zTXt", b"iTXt", b"eXIf"] {
            assert!(!chunks.contains(&forbidden.as_slice()));
        }
    }

    #[test]
    fn generated_filename_preserves_automatic_hdr_marker() {
        assert_eq!(
            named_capture_filename("terminal", "region-hdr.jpg"),
            "terminal-hdr.jpg"
        );
        assert_eq!(
            named_capture_filename("terminal", "region.png"),
            "terminal.png"
        );
    }
}
