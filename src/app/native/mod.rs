//! The few things gpui does not offer: hiding one window, and covering whole displays.
//!
//! Every platform module provides the same small set of types.
//! The window system may call back, so nothing may borrow the application during a call.

mod frame;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod overlays;
#[cfg(windows)]
mod windows;

#[cfg(any(windows, target_os = "macos"))]
use gpui_kit::WindowBounds;
use gpui_kit::{
    App, Bounds, GpuSpecs, Pixels, Size, Window, WindowKind, WindowOptions, point, px, size,
};

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(target_os = "macos")]
use self::macos as platform;
#[cfg(windows)]
use self::windows as platform;
use sharer::capture::DesktopRegion;

use super::state::Abilities;
use crate::{cli::RendererPreference, ui::Legibility};

pub(super) use self::overlays::Overlays;
#[cfg(windows)]
pub(super) use self::platform::select_in_explorer;
#[cfg(target_os = "macos")]
pub(super) use self::platform::show_about;
pub(super) use self::platform::{
    HiddenWindow, KeyboardWatch, Native, NativeWindow, RecordingFrame, application, show_message,
};
#[cfg(target_os = "linux")]
pub(super) use self::platform::{
    can_retry_in_software, gtk_thread, open_with_default_program, process_status,
    retry_in_software, watch_legibility,
};

/// What this desktop lets a program do.
pub(super) fn abilities(cx: &App) -> Abilities {
    #[cfg(target_os = "linux")]
    return platform::abilities(cx);

    #[cfg(not(target_os = "linux"))]
    {
        let _ = cx;

        Abilities::default()
    }
}

/// What this system was asked for, so that its programs are easier to read.
pub(crate) fn legibility(cx: &App) -> Legibility {
    platform::legibility(cx)
}

/// The keys of a region selection that were down before this window got the keyboard.
///
/// All systems but X11 say of every repetition that it is one, so nobody has to ask them.
pub(crate) fn held_keys(window: &Window) -> Vec<&'static str> {
    #[cfg(target_os = "linux")]
    return platform::held_keys(window);

    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;

        Vec::new()
    }
}

/// Let the system draw its part of a window for the appearance that `ShareR` uses.
///
/// Call it for every new window, and again whenever either of them changes.
/// macOS does it for all windows at once, and Linux has nothing of its own around them.
#[cfg_attr(
    not(windows),
    expect(clippy::missing_const_for_fn, reason = "Windows has to be asked")
)]
pub(crate) fn match_frame(window: &Window, is_dark: bool) {
    #[cfg(windows)]
    platform::match_frame(window, is_dark);
    #[cfg(not(windows))]
    let _ = (window, is_dark);
}

/// Distance of a slip from the edges of the desktop. Its shadow needs as much.
pub(crate) const SLIP_MARGIN: Pixels = px(16.);

/// Who draws the edge of a slip.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(any(target_os = "linux", test)),
    expect(dead_code, reason = "the other systems always do it themselves")
)]
pub(crate) enum SlipFrame {
    /// The system, with round corners and a shadow where it knows them.
    Native,
    /// The card itself. The window around it is transparent.
    Card,
    /// The card itself, and it fills the window, because nothing can be transparent.
    Plain,
}

/// Where the overlay for one captured display goes.
struct OverlayPlacement {
    /// Index of the captured display.
    screen: usize,
    options: WindowOptions,
    /// The keyboard belongs to this overlay first.
    takes_focus: bool,
    /// Position and size in physical desktop pixels.
    physical: PhysicalBounds,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct PhysicalBounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl HiddenWindow {
    /// Whether the window covers a part of the region once it is shown again.
    pub(super) fn covers(&self, region: DesktopRegion) -> bool {
        covers(self.bounds(), region.into())
    }
}

/// A window whose place is unknown may cover everything.
fn covers(window: Option<PhysicalBounds>, region: PhysicalBounds) -> bool {
    window.is_none_or(|window| window.within(region).is_some())
}

impl PhysicalBounds {
    // macOS places its panels by display.
    #[cfg(any(not(target_os = "macos"), test))]
    fn contains(self, (x, y): (i32, i32)) -> bool {
        let end = |start: i32, length: u32| i64::from(start) + i64::from(length);

        x >= self.x
            && y >= self.y
            && i64::from(x) < end(self.x, self.width)
            && i64::from(y) < end(self.y, self.height)
    }

    /// The rectangle with a margin on every side.
    const fn dilate(self, margin: u32) -> Self {
        Self {
            x: self.x.saturating_sub_unsigned(margin),
            y: self.y.saturating_sub_unsigned(margin),
            width: self.width.saturating_add(margin.saturating_mul(2)),
            height: self.height.saturating_add(margin.saturating_mul(2)),
        }
    }

    /// The part that lies in another rectangle too.
    fn within(self, other: Self) -> Option<Self> {
        let edge = |start: i32, length: u32| start.saturating_add_unsigned(length);
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let right = edge(self.x, self.width).min(edge(other.x, other.width));
        let bottom = edge(self.y, self.height).min(edge(other.y, other.height));

        (right > x && bottom > y).then(|| Self {
            x,
            y,
            width: right.abs_diff(x),
            height: bottom.abs_diff(y),
        })
    }
}

impl From<DesktopRegion> for PhysicalBounds {
    fn from(region: DesktopRegion) -> Self {
        Self {
            x: region.x(),
            y: region.y(),
            width: region.width(),
            height: region.height(),
        }
    }
}

/// Find the display that each captured screen shows, by its origin.
///
/// The capture library may scale the origins it reports, which keeps their order.
/// If the exact origins differ, equal numbers of screens and displays are matched by rank.
/// macOS places its panels by display and does not need it.
#[cfg(any(not(target_os = "macos"), test))]
fn match_displays(screens: &[(i32, i32)], displays: &[(i32, i32)]) -> Option<Vec<usize>> {
    let exact = screens
        .iter()
        .map(|origin| displays.iter().position(|display| display == origin))
        .collect::<Option<Vec<_>>>();

    if exact.is_some() || screens.len() != displays.len() {
        return exact;
    }

    let ranked = |origins: &[(i32, i32)]| {
        let mut order = (0..origins.len()).collect::<Vec<_>>();

        order.sort_by_key(|index| origins[*index]);
        order
    };
    let mut matches = vec![0; screens.len()];

    for (screen, display) in ranked(screens).into_iter().zip(ranked(displays)) {
        matches[screen] = display;
    }

    Some(matches)
}

/// Where a slip can be. The first one that is not recorded is taken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(any(target_os = "linux", test)),
    expect(
        dead_code,
        reason = "the other systems leave a slip out of a recording"
    )
)]
enum Corner {
    BottomRight,
    TopRight,
    BottomLeft,
    TopLeft,
}

impl Corner {
    #[cfg(target_os = "linux")]
    const ALL: [Self; 4] = [
        Self::BottomRight,
        Self::TopRight,
        Self::BottomLeft,
        Self::TopLeft,
    ];
}

/// Where a slip lies in a part of the desktop.
///
/// A transparent window also has room for the shadow of its card.
fn slip_bounds(
    area: Bounds<Pixels>,
    card: Size<Pixels>,
    frame: SlipFrame,
    corner: Corner,
) -> Bounds<Pixels> {
    let (around, away) = if frame == SlipFrame::Card {
        (SLIP_MARGIN * 2., px(0.))
    } else {
        (px(0.), SLIP_MARGIN)
    };
    let extent = size(card.width + around, card.height + around);
    let near = area.origin + point(away, away);
    let far = area.bottom_right() - point(extent.width + away, extent.height + away);
    let origin = match corner {
        Corner::BottomRight => far,
        Corner::TopRight => point(far.x, near.y),
        Corner::BottomLeft => point(near.x, far.y),
        Corner::TopLeft => near,
    };

    Bounds::new(origin, extent)
}

/// What the window of a slip is on every platform. It never takes the keyboard by itself.
fn slip_window() -> WindowOptions {
    WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        // It is never the active window, and still has to move and count.
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        ..WindowOptions::default()
    }
}

/// The system tells how much of the primary display its bars leave.
#[cfg(any(windows, target_os = "macos"))]
fn slip_beside_the_taskbar(card: Size<Pixels>, cx: &App) -> WindowOptions {
    let display = cx.primary_display();
    let area = display
        .as_ref()
        .map_or_else(Bounds::default, |display| display.visible_bounds());
    let bounds = slip_bounds(area, card, SlipFrame::Native, Corner::BottomRight);

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: display.map(|display| display.id()),
        ..slip_window()
    }
}

/// Explain why the requested renderer is not the one in use.
pub(super) fn renderer_warning(
    requested: RendererPreference,
    specs: Option<&GpuSpecs>,
) -> Option<String> {
    match requested {
        RendererPreference::Gpu => specs
            .filter(|specs| specs.is_software_emulated)
            .map(|specs| {
                format!(
                    "GPU rendering was requested, but only the software renderer {} is available",
                    specs.device_name
                )
            }),

        RendererPreference::Software if !platform::CAN_FORCE_SOFTWARE => Some(
            "This platform has no separate software renderer; the graphics driver was used"
                .to_owned(),
        ),

        RendererPreference::Auto | RendererPreference::Software => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_are_matched_by_their_exact_origin_first() {
        assert_eq!(
            match_displays(&[(1920, 0), (0, 0)], &[(0, 0), (1920, 0), (0, 1080)]),
            Some(vec![1, 0])
        );
    }

    #[test]
    fn scaled_origins_are_matched_by_rank() {
        assert_eq!(
            match_displays(
                &[(1280, 0), (-1280, 0), (0, 0)],
                &[(0, 0), (1920, 0), (-1920, 0)]
            ),
            Some(vec![1, 2, 0])
        );
    }

    #[test]
    fn a_changed_number_of_displays_is_not_guessed() {
        assert_eq!(match_displays(&[(10, 0)], &[(0, 0), (1920, 0)]), None);
    }

    #[test]
    fn a_slip_keeps_the_same_distance_with_and_without_a_shadow() {
        let area = Bounds::new(point(px(100.), px(20.)), size(px(1000.), px(700.)));
        let card = size(px(300.), px(100.));
        let [plain, blended] = [SlipFrame::Plain, SlipFrame::Card]
            .map(|frame| slip_bounds(area, card, frame, Corner::BottomRight));

        assert_eq!(plain.size, card);
        assert_eq!(plain.bottom_right(), point(px(1084.), px(704.)));
        assert_eq!(blended.bottom_right(), area.bottom_right());

        for (corner, origin) in [
            (Corner::BottomRight, point(px(784.), px(604.))),
            (Corner::TopRight, point(px(784.), px(36.))),
            (Corner::BottomLeft, point(px(116.), px(604.))),
            (Corner::TopLeft, point(px(116.), px(36.))),
        ] {
            let [plain, blended] = [SlipFrame::Plain, SlipFrame::Card]
                .map(|frame| slip_bounds(area, card, frame, corner).origin);

            assert_eq!(plain, origin, "{corner:?}");
            assert_eq!(
                blended + point(SLIP_MARGIN, SLIP_MARGIN),
                origin,
                "the card itself lies at the same place"
            );
        }
    }

    #[test]
    fn physical_bounds_end_before_the_next_display() {
        let display = PhysicalBounds {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };

        assert!(display.contains((-1920, 0)));
        assert!(display.contains((-1, 1079)));
        assert!(!display.contains((0, 0)));
    }

    #[test]
    fn the_work_area_of_all_displays_is_cut_to_one_of_them() {
        let display = PhysicalBounds {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let free = PhysicalBounds {
            x: 0,
            y: 30,
            width: 3840,
            height: 1010,
        };
        let bounds = PhysicalBounds {
            y: 30,
            height: 1010,
            ..display
        };

        assert_eq!(display.within(free), Some(bounds));
        assert_eq!(display.within(PhysicalBounds::default()), None);
    }

    #[test]
    fn a_window_stays_away_from_a_recording_that_it_would_cover() {
        let area = |x, y, width, height| PhysicalBounds {
            x,
            y,
            width,
            height,
        };
        let region = area(100, 100, 400, 300);

        assert!(covers(Some(area(0, 0, 1000, 680)), region));
        assert!(covers(Some(area(499, 399, 1000, 680)), region));
        assert!(!covers(Some(area(500, 100, 1000, 680)), region));
        assert!(!covers(Some(area(-1000, 100, 1000, 680)), region));
        assert!(covers(None, region), "nobody knows where it is");
    }

    #[test]
    fn renderer_warnings_only_answer_what_was_asked() {
        let emulated = GpuSpecs {
            is_software_emulated: true,
            device_name: "llvmpipe".to_owned(),
            driver_name: String::new(),
            driver_info: String::new(),
        };

        assert!(
            renderer_warning(RendererPreference::Gpu, Some(&emulated))
                .is_some_and(|warning| warning.contains("llvmpipe"))
        );
        assert_eq!(
            renderer_warning(RendererPreference::Auto, Some(&emulated)),
            None
        );
        assert_eq!(renderer_warning(RendererPreference::Gpu, None), None);
    }
}
