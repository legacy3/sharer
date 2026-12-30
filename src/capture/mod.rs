//! Native screenshot and recording capture for each desktop platform.

use std::io::Cursor;
#[cfg(not(target_os = "macos"))]
use std::time::Instant;

use anyhow::{Context, Result};
#[cfg(any(target_os = "macos", test))]
use image::imageops;
use image::{DynamicImage, ImageFormat, RgbaImage};
use num_traits::ToPrimitive as _;

#[cfg(not(target_os = "macos"))]
use crate::config::CaptureResolution;
#[cfg(any(target_os = "macos", test))]
use crate::config::ResizeQuality;
use crate::upload::UploadPayload;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::RegionCapturer;

mod frozen;
mod in_use;
mod layout;
mod scrgb;
mod titles;
mod ultra_hdr;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

pub use frozen::{FrozenLight, RegionPixels, ScreenPart};
pub use in_use::ScreenInUse;
pub use layout::{DesktopLayout, DisplayLayout};

/// Apply a configured stem while retaining the automatically detected HDR marker.
#[must_use]
pub fn named_capture_filename(filename_stem: &str, encoded_filename: &str) -> String {
    let suffix = if encoded_filename.ends_with("-hdr.jpg") {
        "-hdr.jpg"
    } else {
        ".png"
    };

    format!("{filename_stem}{suffix}")
}

/// Color encoding selected for generated screenshots.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CaptureColorMode {
    #[default]
    Automatic,
    Sdr,
}

// On macOS, only recordings show the picture, so it does not need every pixel of a large display.
// 128 MiB keep an 8K display sharp. All of it is released when the selection ends.
#[cfg(any(target_os = "macos", test))]
const SELECTOR_SOURCE_PREVIEW_BUDGET_BYTES: u64 = 128 * 1024 * 1024;
#[cfg(any(target_os = "macos", test))]
const RGBA8_BYTES_PER_PIXEL: u64 = 4;
#[cfg(any(target_os = "macos", test))]
const SELECTOR_PREVIEW_PIXELS: u64 = SELECTOR_SOURCE_PREVIEW_BUDGET_BYTES / RGBA8_BYTES_PER_PIXEL;

/// Whether a picture of the desktop has the mouse pointer in it.
///
/// The frozen picture of a selection never has it, because the real one moves above it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pointer {
    Shown,
    Hidden,
}

/// Why nothing is recorded if the displays are others than the ones that were frozen.
const DISPLAYS_CHANGED: &str = "the displays changed after the region was selected";

/// The user answered a question of the desktop with no. Nothing went wrong.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("the capture was canceled")]
pub struct Canceled;

/// A display as it was when the selection of a region began.
#[derive(Debug)]
pub struct CapturedScreen {
    preview: RgbaImage,
    /// The size of `preview`, also after somebody took it.
    extent: (u32, u32),
    light: Option<FrozenLight>,
    desktop_bounds: DesktopBounds,
    window_regions: Vec<WindowRegion>,
    /// What its Wayland compositor calls the display. Nothing if an X server gave the picture.
    #[cfg(target_os = "linux")]
    wayland: Option<WaylandIdentity>,
}

#[derive(Debug)]
pub(super) struct WindowRegion {
    bounds: [f32; 4],
    desktop_bounds: DesktopBounds,
    title: String,
}

impl CapturedScreen {
    fn new(
        preview: RgbaImage,
        light: Option<FrozenLight>,
        desktop_bounds: DesktopBounds,
        window_regions: Vec<WindowRegion>,
    ) -> Self {
        Self {
            extent: preview.dimensions(),
            preview,
            light,
            desktop_bounds,
            window_regions,
            #[cfg(target_os = "linux")]
            wayland: None,
        }
    }

    /// Describe a display from its picture alone, so that a selection can be tested anywhere.
    ///
    /// On Linux, a Wayland compositor has given it, which does not name its displays.
    #[doc(hidden)]
    #[must_use]
    pub fn from_preview(preview: RgbaImage, (x, y): (i32, i32)) -> Self {
        let (width, height) = preview.dimensions();
        let desktop_bounds = DesktopBounds {
            x,
            y,
            width,
            height,
        };

        Self {
            #[cfg(target_os = "linux")]
            wayland: Some(WaylandIdentity {
                number: 0,
                connector: None,
                place: desktop_bounds,
            }),
            ..Self::new(preview, None, desktop_bounds, Vec::new())
        }
    }

    /// Describe an HDR display from its light, so that it can be tested anywhere.
    ///
    /// `light` returns red, green and blue in scRGB, where ordinary windows have `white`.
    #[doc(hidden)]
    #[must_use]
    pub fn from_light(
        (width, height): (u32, u32),
        origin: (i32, i32),
        white: f32,
        light: impl Fn(u32, u32) -> [f32; 3],
    ) -> Self {
        let light = scrgb::HalfFloats::from_fn(width, height, light);
        let (preview, light) = FrozenLight::split(light, scrgb::Range::from_white(white));

        Self {
            light,
            ..Self::from_preview(preview, origin)
        }
    }

    /// Put a window on a display that is described for a test, below all others.
    ///
    /// `bounds` are the left and upper edge, the width, and the height as shares.
    #[doc(hidden)]
    #[must_use]
    pub fn with_window(mut self, title: &str, bounds: [f32; 4]) -> Self {
        let region = NormalizedRegion::new(bounds);

        if let Ok(region) = normalized_desktop_bounds(self.desktop_bounds, region) {
            self.window_regions.push(WindowRegion {
                bounds,
                desktop_bounds: DesktopBounds {
                    x: region.x,
                    y: region.y,
                    width: region.width,
                    height: region.height,
                },
                title: title.to_owned(),
            });
        }

        self
    }

    /// Hand over the preview pixels, so that showing them does not need a second copy.
    ///
    /// They are all pixels of the display on Windows and Linux. On macOS they can be fewer.
    #[must_use]
    pub fn take_preview(&mut self) -> RgbaImage {
        std::mem::take(&mut self.preview)
    }

    /// Hand over what an HDR display showed beyond the preview, if there was anything.
    #[must_use]
    pub const fn take_light(&mut self) -> Option<FrozenLight> {
        self.light.take()
    }

    /// Find a selection in the pixels of the preview and of the light.
    ///
    /// # Errors
    ///
    /// Returns an error when the selected rectangle is empty.
    pub fn part(&self, region: NormalizedRegion) -> Result<ScreenPart> {
        let region = self.desktop_region(region)?.bounds();
        let (width, height) = self.extent;

        Ok(ScreenPart {
            crop: exact_window_bounds(self.desktop_bounds, region, width, height)?,
            extent: self.extent,
        })
    }

    /// Return the logical size used to present the selector on the desktop.
    #[must_use]
    pub const fn selector_dimensions(&self) -> (u32, u32) {
        (self.desktop_bounds.width, self.desktop_bounds.height)
    }

    /// Return the physical desktop origin used to place the selector window.
    #[must_use]
    pub const fn selector_position(&self) -> (i32, i32) {
        (self.desktop_bounds.x, self.desktop_bounds.y)
    }

    /// Return how large the display is in units of its Wayland compositor.
    ///
    /// Windows are placed with them. They are no pixels where the display has a scale.
    #[cfg(target_os = "linux")]
    #[must_use]
    pub fn units(&self) -> Option<(u32, u32)> {
        let place = self.wayland.as_ref()?.place;

        Some((place.width, place.height))
    }

    /// Return left, top, width, and height of a region in [`Self::units`].
    ///
    /// They count from the corner of the display. The whole region is always inside.
    #[cfg(target_os = "linux")]
    #[must_use]
    pub fn region_in_units(&self, region: DesktopRegion) -> Option<[u32; 4]> {
        let (across, down) = self.units()?;
        let bounds = self.desktop_bounds;
        let left = region.x.checked_sub(bounds.x)?.to_u32()?;
        let top = region.y.checked_sub(bounds.y)?.to_u32()?;
        let (left, width) = in_units(left, region.width, bounds.width, across)?;
        let (top, height) = in_units(top, region.height, bounds.height, down)?;

        Some([left, top, width, height])
    }

    /// Return the connector of the display, such as `DP-1`, if a Wayland compositor named it.
    ///
    /// Positions say nothing there. The compositor may report the same one for every display.
    #[cfg(target_os = "linux")]
    #[must_use]
    pub fn connector(&self) -> Option<&str> {
        self.wayland.as_ref()?.connector.as_deref()
    }

    /// Return the place of the display in the list of its Wayland compositor.
    ///
    /// A display that is switched off is in that list as well, although nobody captures it.
    #[cfg(target_os = "linux")]
    #[must_use]
    pub fn number(&self) -> Option<usize> {
        self.wayland.as_ref().map(|identity| identity.number)
    }

    /// Whether a click can take a window, or only the whole display.
    #[must_use]
    pub const fn offers_windows(&self) -> bool {
        !self.window_regions.is_empty()
    }

    /// Return the topmost visible window rectangle and title under a normalized point.
    #[must_use]
    pub fn window_target_at(&self, point: [f32; 2]) -> Option<([f32; 4], &str)> {
        window_target_at(&self.window_regions, point)
            .map(|window| (window.bounds, window.title.as_str()))
    }

    /// Return the topmost visible window, or the whole display when no window is hit.
    #[must_use]
    pub fn selection_region_at(&self, point: [f32; 2]) -> [f32; 4] {
        selection_region_at(&self.window_regions, point)
    }

    /// Return the title of the window that a selection shows, if it is about one.
    #[must_use]
    pub fn window_title_for_region(&self, selected: NormalizedRegion) -> Option<&str> {
        self.snapped_window(selected)
            .or_else(|| titles::window_filling(&self.window_regions, selected))
            .map(|window| window.title.as_str())
    }

    /// Convert a normalized selection into logical desktop coordinates.
    ///
    /// # Errors
    ///
    /// Returns an error when the selected rectangle is empty.
    pub fn desktop_region(&self, region: NormalizedRegion) -> Result<DesktopRegion> {
        if let Some(window) = self.snapped_window(region) {
            return Ok(DesktopRegion::from_bounds(window.desktop_bounds));
        }

        let bounds = normalized_desktop_bounds(self.desktop_bounds, region)?;

        Ok(DesktopRegion {
            x: bounds.x,
            y: bounds.y,
            width: bounds.width,
            height: bounds.height,
        })
    }

    /// Convert a normalized selection into what a recording has to find again.
    ///
    /// # Errors
    ///
    /// Returns an error when the selected rectangle is empty.
    pub fn chosen_region(&self, region: NormalizedRegion) -> Result<ChosenRegion> {
        Ok(ChosenRegion {
            region: self.desktop_region(region)?,
            display: self.desktop_bounds,
            #[cfg(target_os = "linux")]
            wayland: self.wayland.clone(),
        })
    }

    fn snapped_window(&self, selected: NormalizedRegion) -> Option<&WindowRegion> {
        const TOLERANCE: f32 = 0.000_1;

        self.window_regions.iter().find(|window| {
            let bounds = window.bounds;

            (bounds[0] - selected.x).abs() < TOLERANCE
                && (bounds[1] - selected.y).abs() < TOLERANCE
                && (bounds[2] - selected.width).abs() < TOLERANCE
                && (bounds[3] - selected.height).abs() < TOLERANCE
        })
    }
}

/// A selected rectangle in logical virtual-desktop coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopRegion {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

/// A region to record, and the display on which somebody has chosen it.
///
/// The recorder asks for the displays once more. By then another one can lie at the same place.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChosenRegion {
    region: DesktopRegion,
    display: DesktopBounds,
    /// The display at its Wayland compositor. Without one, an X server gave the picture.
    ///
    /// Only the same side may record it.
    /// A compositor in a window of an X11 desktop can have a display of the same place and size.
    #[cfg(target_os = "linux")]
    wayland: Option<WaylandIdentity>,
}

impl ChosenRegion {
    /// Return the region in virtual-desktop coordinates.
    #[must_use]
    pub const fn region(&self) -> DesktopRegion {
        self.region
    }

    /// Whether a display lies where the one of the region did, and is as large.
    fn is_on(&self, display: DesktopBounds) -> bool {
        display == self.display
    }
}

/// What it takes to find a display again at its Wayland compositor.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg(target_os = "linux")]
struct WaylandIdentity {
    /// Its place in the list of the compositor, which also has those without a picture.
    /// It changes when a display before it comes or goes.
    number: usize,
    /// The connector, for example `DP-1`. Nothing if the compositor gives no names.
    connector: Option<String>,
    /// Where the display is and how large, in units of the compositor. They are no pixels.
    place: DesktopBounds,
}

#[cfg(target_os = "linux")]
impl WaylandIdentity {
    /// Whether both are the same display. One with a name may have another number by now.
    ///
    /// Several displays without a name can report the same place, so the number counts as well.
    fn is_same_display(&self, other: &Self) -> bool {
        self.connector == other.connector
            && self.place == other.place
            && (self.connector.is_some() || self.number == other.number)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DesktopBounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

/// Reusable capture source for a selected desktop region.
#[derive(Debug)]
#[cfg(not(target_os = "macos"))]
pub struct RegionCapturer {
    source: RegionSource,
    width: u32,
    height: u32,
}

#[derive(Debug)]
#[cfg(not(target_os = "macos"))]
enum RegionSource {
    #[cfg(windows)]
    Windows(Box<windows::Film>),

    /// An X server that `ShareR` cannot read itself.
    #[cfg(target_os = "linux")]
    Monitor {
        monitor: xcap::Monitor,
        x: u32,
        y: u32,
    },

    /// Exact on displays with a scale. The connection stays open between frames.
    #[cfg(target_os = "linux")]
    X11 {
        desktop: Box<x11::Desktop>,
        region: DesktopRegion,
        pointer: Pointer,
    },

    #[cfg(target_os = "linux")]
    Wayland(Box<wayland::Film>),
}

#[cfg(not(target_os = "macos"))]
impl RegionCapturer {
    /// Prepare repeated capture of a selected desktop region, with a bounded frame size.
    ///
    /// `shows_pointer` puts the mouse pointer into every frame.
    /// `now` tells how much time passes between the frames.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is too large, or when its display has changed.
    pub fn new(
        chosen: &ChosenRegion,
        capture_resolution: CaptureResolution,
        shows_pointer: bool,
        now: fn() -> Instant,
    ) -> Result<Self> {
        let _ = capture_resolution;
        #[cfg(not(windows))]
        let _ = now;

        let region = chosen.region;
        let pointer = if shows_pointer {
            Pointer::Shown
        } else {
            Pointer::Hidden
        };

        recording_frame_bytes((region.width, region.height))?;

        #[cfg(target_os = "linux")]
        if chosen.wayland.is_some() {
            let session = wayland::Session::connect().context(DISPLAYS_CHANGED)?;

            return Ok(Self {
                source: RegionSource::Wayland(Box::new(session.record(chosen, pointer)?)),
                width: region.width,
                height: region.height,
            });
        }

        #[cfg(target_os = "linux")]
        if let Some(desktop) = x11::Desktop::connect() {
            anyhow::ensure!(desktop.still_has(chosen)?, DISPLAYS_CHANGED);

            return Ok(Self {
                source: RegionSource::X11 {
                    desktop: Box::new(desktop),
                    region,
                    pointer,
                },
                width: region.width,
                height: region.height,
            });
        }

        // In a Wayland session `xcap` would ask a compositor, and not the X server.
        #[cfg(target_os = "linux")]
        anyhow::ensure!(!x11::is_wayland(), DISPLAYS_CHANGED);

        // `xcap` divides the bounds of a display by the scale, but not what it captures of it.
        #[cfg(target_os = "linux")]
        anyhow::ensure!(
            all_monitors()?.iter().all(|monitor| monitor
                .scale_factor()
                .is_ok_and(|scale| (scale - 1.0).abs() < f32::EPSILON)),
            "recording a scaled desktop needs a screen with 24-bit color"
        );

        let monitor = xcap::Monitor::from_point(region.x, region.y).context(DISPLAYS_CHANGED)?;
        let bounds = monitor_bounds(&monitor)?;

        anyhow::ensure!(chosen.is_on(bounds), DISPLAYS_CHANGED);

        let x = u32::try_from(region.x.saturating_sub(bounds.x))
            .context("recording starts outside its display")?;
        let y = u32::try_from(region.y.saturating_sub(bounds.y))
            .context("recording starts outside its display")?;

        #[cfg(windows)]
        let source = {
            let device = monitor.name().context("the display has no name")?;
            let part = CropBounds {
                x,
                y,
                width: region.width,
                height: region.height,
            };

            RegionSource::Windows(Box::new(windows::Film::open(&device, part, pointer, now)?))
        };
        #[cfg(target_os = "linux")]
        let source = RegionSource::Monitor { monitor, x, y };

        Ok(Self {
            source,
            width: region.width,
            height: region.height,
        })
    }

    /// Capture one RGBA frame, or nothing if it would be the last one again.
    ///
    /// Not every platform knows that something has changed. Then the same frame can come twice.
    ///
    /// # Errors
    ///
    /// Returns an error when the platform cannot capture the selected pixels.
    pub fn capture_rgba(&mut self) -> Result<Option<Vec<u8>>> {
        let picture = match &mut self.source {
            #[cfg(windows)]
            RegionSource::Windows(film) => film.capture(),

            #[cfg(target_os = "linux")]
            RegionSource::Monitor { monitor, x, y } => monitor
                .capture_region(*x, *y, self.width, self.height)
                .map(Some)
                .context("the display could not be captured"),

            #[cfg(target_os = "linux")]
            RegionSource::X11 {
                desktop,
                region,
                pointer,
            } => desktop.capture(*region, *pointer).map(Some),

            #[cfg(target_os = "linux")]
            RegionSource::Wayland(film) => film.capture().map(Some),
        }?;

        Ok(picture.map(RgbaImage::into_raw))
    }

    /// Return the physical pixel dimensions emitted by this capture source.
    #[must_use]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// Validate recording dimensions before allocating native capture or encoder buffers.
///
/// Each RGBA frame is limited to 32 MiB, which permits UHD (3840 x 2160) capture.
/// Native capture and codec scratch buffers also scale with this bounded frame size.
/// This is not a guarantee about the process's total resident memory.
///
/// # Errors
///
/// Returns an error for empty, oversized, or unsupported WebP frame dimensions.
pub fn recording_frame_bytes(dimensions: (u32, u32)) -> Result<usize> {
    anyhow::ensure!(
        dimensions.0 > 0 && dimensions.1 > 0,
        "recording region must have positive dimensions"
    );
    anyhow::ensure!(
        dimensions.0 <= 16_383 && dimensions.1 <= 16_383,
        "Too large to record. At most 16,383 pixels on each side"
    );
    let bytes = u64::from(dimensions.0)
        .checked_mul(u64::from(dimensions.1))
        .and_then(|pixels| pixels.checked_mul(4))
        .context("recording region is too large")?;

    anyhow::ensure!(
        bytes <= 32 * 1024 * 1024,
        "Too large to record. At most 3840 \u{d7} 2160, or another shape with 8.3 million pixels"
    );

    usize::try_from(bytes).context("recording region is too large")
}

impl DesktopRegion {
    const fn from_bounds(bounds: DesktopBounds) -> Self {
        Self {
            x: bounds.x,
            y: bounds.y,
            width: bounds.width,
            height: bounds.height,
        }
    }

    /// Return the left edge in virtual-desktop coordinates.
    #[must_use]
    pub const fn x(self) -> i32 {
        self.x
    }

    /// Return the top edge in virtual-desktop coordinates.
    #[must_use]
    pub const fn y(self) -> i32 {
        self.y
    }

    /// Return the selected width in pixels.
    #[must_use]
    pub const fn width(self) -> u32 {
        self.width
    }

    /// Return the selected height in pixels.
    #[must_use]
    pub const fn height(self) -> u32 {
        self.height
    }

    const fn bounds(self) -> DesktopBounds {
        DesktopBounds {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

/// Rectangle in normalized desktop coordinates.
#[derive(Clone, Copy, Debug)]
pub struct NormalizedRegion {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl NormalizedRegion {
    /// Create a region from `[x, y, width, height]`, each relative to the screen.
    #[must_use]
    pub const fn new(coordinates: [f32; 4]) -> Self {
        Self {
            x: coordinates[0],
            y: coordinates[1],
            width: coordinates[2],
            height: coordinates[3],
        }
    }
}

/// Reject recording where the desktop gives no pictures without asking each time.
///
/// # Errors
///
/// Returns an error on Wayland if the compositor does not copy displays into memory itself.
pub fn ensure_recording_supported() -> Result<()> {
    #[cfg(target_os = "linux")]
    anyhow::ensure!(
        wayland::Session::connect()
            .map_or_else(|| !x11::is_wayland(), |session| session.can_record()),
        "recording needs an X11 session on this desktop"
    );

    Ok(())
}

/// Whether the system lets this process see the screen.
///
/// macOS asks the user the first time. A later yes counts from the next start on.
#[cfg(target_os = "macos")]
#[must_use]
pub fn has_screen_access() -> bool {
    objc2_core_graphics::CGPreflightScreenCaptureAccess()
        || objc2_core_graphics::CGRequestScreenCaptureAccess()
}

/// Whether the system lets this process see the screen.
///
/// Only macOS decides that before a capture.
#[cfg(not(target_os = "macos"))]
#[must_use]
pub const fn has_screen_access() -> bool {
    true
}

/// Freeze the desktop, so that somebody can choose a region of it.
///
/// This waits for every display, and it can ask for permission on Wayland.
/// Some compositors there give no picture of a display that is switched off. It is left out.
///
/// # Errors
///
/// Returns an error when a display that is not left out delivers no picture, or when none is left.
pub fn freeze_displays() -> Result<Vec<CapturedScreen>> {
    #[cfg(target_os = "macos")]
    let screens = vec![macos::capture_region_source(SELECTOR_PREVIEW_PIXELS)?];
    #[cfg(not(target_os = "macos"))]
    let screens = freeze_monitors()?;

    anyhow::ensure!(!screens.is_empty(), "no display is connected");
    Ok(screens)
}

// The pictures come first everywhere, because they should show the moment of the shortcut.
// The windows only say what can be chosen with one click.
#[cfg(target_os = "linux")]
fn freeze_monitors() -> Result<Vec<CapturedScreen>> {
    if let Some(session) = wayland::Session::connect() {
        return freeze_wayland(session);
    }

    let desktop = x11::Desktop::connect();
    let frozen = match &desktop {
        Some(desktop) => desktop.freeze()?,

        None => all_monitors()?
            .iter()
            .map(|monitor| {
                let picture = monitor
                    .capture_image()
                    .with_context(|| not_captured(monitor.friendly_name().ok()))?;

                Ok((monitor_bounds(monitor)?, picture))
            })
            .collect::<Result<Vec<_>>>()?,
    };
    let windows = desktop
        .as_ref()
        .map_or_else(all_windows, x11::Desktop::windows)?;

    Ok(frozen
        .into_iter()
        .map(|(bounds, picture)| {
            let regions = visible_window_regions(&windows, bounds, |window| {
                visible_bounds(desktop.as_ref(), window)
            });

            CapturedScreen::new(picture, None, bounds, regions)
        })
        .collect())
}

/// Change a distance and a length from pixels to units.
///
/// The length is rather too long than too short.
#[cfg(target_os = "linux")]
fn in_units(start: u32, length: u32, pixels: u32, units: u32) -> Option<(u32, u32)> {
    let pixels = u64::from(pixels.max(1));
    let share = |along: u64| along.saturating_mul(units.into());
    let end = share(u64::from(start) + u64::from(length)).div_ceil(pixels);
    let start = share(start.into()) / pixels;

    Some((start.to_u32()?, (end - start).to_u32()?))
}

/// Ask the compositor itself, which knows how many pixels a scaled display has.
#[cfg(target_os = "linux")]
fn freeze_wayland(mut session: wayland::Session) -> Result<Vec<CapturedScreen>> {
    let displays = session.capture()?;

    Ok(displays
        .into_iter()
        .map(|display| {
            let regions = wayland::window_regions(&display);

            CapturedScreen {
                wayland: Some(display.identity),
                ..CapturedScreen::new(display.picture, None, display.bounds, regions)
            }
        })
        .collect())
}

#[cfg(windows)]
fn freeze_monitors() -> Result<Vec<CapturedScreen>> {
    let (devices, bounds): (Vec<_>, Vec<_>) = all_monitors()?
        .iter()
        .map(|monitor| {
            let device = monitor.name().context("a display has no name")?;

            Ok((device, monitor_bounds(monitor)?))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .unzip();
    let exposures = windows::expose(&devices)?;
    let windows = all_windows()?;

    exposures
        .into_iter()
        .zip(bounds)
        .map(|(exposure, bounds)| {
            let (picture, light) = exposure.develop()?;
            let regions =
                visible_window_regions(&windows, bounds, |window| window_bounds(window).ok());

            Ok(CapturedScreen::new(picture, light, bounds, regions))
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn all_monitors() -> Result<Vec<xcap::Monitor>> {
    xcap::Monitor::all().context("failed to enumerate displays")
}

#[cfg(not(target_os = "macos"))]
fn all_windows() -> Result<Vec<xcap::Window>> {
    xcap::Window::all().context("failed to enumerate capturable windows")
}

#[cfg(not(target_os = "macos"))]
fn not_captured(display: Option<String>) -> String {
    let display = display
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "The display".to_owned());

    format!("{display} could not be captured")
}

#[cfg(any(target_os = "macos", test))]
fn bounded_selector_dimensions(width: u32, height: u32, max_pixels: u64) -> (u32, u32) {
    let source_pixels = u64::from(width) * u64::from(height);

    if width == 0 || height == 0 || source_pixels <= max_pixels {
        return (width, height);
    }

    let scale = (max_pixels.to_f64().unwrap_or(1.0) / source_pixels.to_f64().unwrap_or(1.0)).sqrt();
    let mut target_width = (width.to_f64().unwrap_or(1.0) * scale)
        .floor()
        .to_u32()
        .unwrap_or(1)
        .max(1);
    let target_height = (height.to_f64().unwrap_or(1.0) * scale)
        .floor()
        .to_u32()
        .unwrap_or(1)
        .max(1);

    while u64::from(target_width) * u64::from(target_height) > max_pixels {
        target_width = target_width.saturating_sub(1).max(1);
    }

    (target_width, target_height)
}

#[cfg(any(target_os = "macos", test))]
fn bounded_selector_preview(image: RgbaImage, max_pixels: u64) -> RgbaImage {
    let dimensions = bounded_selector_dimensions(image.width(), image.height(), max_pixels);

    if image.dimensions() == dimensions {
        image
    } else {
        imageops::thumbnail(&image, dimensions.0, dimensions.1)
    }
}

#[cfg(any(target_os = "macos", test))]
fn resize_rgba(image: &RgbaImage, width: u32, height: u32, quality: ResizeQuality) -> RgbaImage {
    let filter = match quality {
        ResizeQuality::Fast => imageops::FilterType::Triangle,
        ResizeQuality::Balanced => imageops::FilterType::CatmullRom,
        ResizeQuality::Sharp => imageops::FilterType::Lanczos3,
    };

    imageops::resize(image, width, height, filter)
}

/// A rectangle in the pixels of one picture.
#[derive(Clone, Copy, Debug)]
struct CropBounds {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// The pixels of one picture in memory that belongs to somebody else.
#[derive(Clone, Copy, Debug)]
struct Lines<'a> {
    width: u32,
    height: u32,
    bytes: &'a [u8],
    /// How many bytes lie between the beginnings of two lines.
    stride: usize,
}

#[cfg(not(target_os = "macos"))]
fn monitor_bounds(monitor: &xcap::Monitor) -> Result<DesktopBounds> {
    Ok(DesktopBounds {
        x: monitor.x().context("failed to read display position")?,
        y: monitor.y().context("failed to read display position")?,
        width: monitor.width().context("failed to read display width")?,
        height: monitor.height().context("failed to read display height")?,
    })
}

#[cfg(not(target_os = "macos"))]
fn window_bounds(window: &xcap::Window) -> Result<DesktopBounds> {
    Ok(DesktopBounds {
        x: window.x().context("failed to read window position")?,
        y: window.y().context("failed to read window position")?,
        width: window.width().context("failed to read window width")?,
        height: window.height().context("failed to read window height")?,
    })
}

/// A window as somebody sees it. `desktop` is the one of an X server, if there is one.
#[cfg(target_os = "linux")]
fn visible_bounds(desktop: Option<&x11::Desktop>, window: &xcap::Window) -> Option<DesktopBounds> {
    let bounds = window_bounds(window).ok()?;

    // The desktop of an X server knows the title bars, which `xcap` leaves out.
    Some(match (desktop, window.id()) {
        (Some(desktop), Ok(id)) => desktop.visible_bounds(id, bounds),
        _ => bounds,
    })
}

pub(super) fn intersect_bounds(left: DesktopBounds, right: DesktopBounds) -> Option<DesktopBounds> {
    let x = left.x.max(right.x);
    let y = left.y.max(right.y);
    let right_edge = (i64::from(left.x) + i64::from(left.width))
        .min(i64::from(right.x) + i64::from(right.width));
    let bottom_edge = (i64::from(left.y) + i64::from(left.height))
        .min(i64::from(right.y) + i64::from(right.height));
    let width = u32::try_from(right_edge.saturating_sub(i64::from(x))).ok()?;
    let height = u32::try_from(bottom_edge.saturating_sub(i64::from(y))).ok()?;

    (width > 0 && height > 0).then_some(DesktopBounds {
        x,
        y,
        width,
        height,
    })
}

#[cfg(not(target_os = "macos"))]
fn visible_window_regions(
    windows: &[xcap::Window],
    desktop_bounds: DesktopBounds,
    bounds_of: impl Fn(&xcap::Window) -> Option<DesktopBounds>,
) -> Vec<WindowRegion> {
    let Some(desktop_width) = desktop_bounds.width.to_f32() else {
        return Vec::new();
    };
    let Some(desktop_height) = desktop_bounds.height.to_f32() else {
        return Vec::new();
    };

    windows
        .iter()
        .filter_map(|window| {
            let title = window.title().ok()?;

            (!window.is_minimized().unwrap_or(true) && is_snap_candidate(window, &title))
                .then_some((window, title))
        })
        .filter_map(|(window, title)| {
            intersect_bounds(bounds_of(window)?, desktop_bounds).map(|bounds| (bounds, title))
        })
        .filter_map(|(bounds, title)| {
            let x = (bounds.x - desktop_bounds.x).to_f32()? / desktop_width;
            let y = (bounds.y - desktop_bounds.y).to_f32()? / desktop_height;
            let width = bounds.width.to_f32()? / desktop_width;
            let height = bounds.height.to_f32()? / desktop_height;

            (width > 0.02 && height > 0.02).then_some(WindowRegion {
                bounds: [x, y, width, height],
                desktop_bounds: bounds,
                title,
            })
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn is_snap_candidate(window: &xcap::Window, title: &str) -> bool {
    is_snap_candidate_title(title) && !is_native_overlay(window)
}

#[cfg(not(target_os = "macos"))]
fn is_snap_candidate_title(title: &str) -> bool {
    const NVIDIA_OVERLAY_TITLE: &str = "NVIDIA GeForce Overlay";
    let is_nvidia_overlay = title
        .get(..NVIDIA_OVERLAY_TITLE.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(NVIDIA_OVERLAY_TITLE));

    !title.is_empty() && !title.eq_ignore_ascii_case("ShareR") && !is_nvidia_overlay
}

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Windows exposes window styles and class names through raw HWND queries"
)]
fn is_native_overlay(window: &xcap::Window) -> bool {
    use ::windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, WINDOW_EX_STYLE},
    };

    let Ok(id) = window.id() else {
        return false;
    };
    let hwnd = HWND(id as usize as *mut std::ffi::c_void);
    // SAFETY: `id` is the HWND supplied by xcap. Both APIs only read metadata for that handle,
    // and the class-name buffer is initialized and bounded.
    let style_bytes = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }.to_ne_bytes();
    let style = WINDOW_EX_STYLE(u32::from_ne_bytes(
        style_bytes[..std::mem::size_of::<u32>()]
            .try_into()
            .unwrap_or_default(),
    ));
    let mut class_name = [0_u16; 256];
    // SAFETY: `id` is a live HWND supplied by xcap, and the initialized buffer is bounded.
    let raw_class_name_len = unsafe { GetClassNameW(hwnd, &mut class_name) };
    let class_name_len = usize::try_from(raw_class_name_len).unwrap_or_default();
    let class_name = String::from_utf16_lossy(&class_name[..class_name_len]);

    is_overlay_style(style) || is_ignored_overlay_class(&class_name)
}

#[cfg(windows)]
fn is_overlay_style(style: ::windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE) -> bool {
    use ::windows::Win32::UI::WindowsAndMessaging::{WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW};

    style.contains(WS_EX_TOOLWINDOW) && style.contains(WS_EX_NOACTIVATE)
}

#[cfg(windows)]
fn is_ignored_overlay_class(class_name: &str) -> bool {
    class_name.eq_ignore_ascii_case("CEF-OSC-WIDGET")
}

#[cfg(all(not(windows), not(target_os = "macos")))]
const fn is_native_overlay(_window: &xcap::Window) -> bool {
    false
}

fn window_region_at(windows: &[WindowRegion], point: [f32; 2]) -> Option<[f32; 4]> {
    window_target_at(windows, point).map(|window| window.bounds)
}

fn window_target_at(windows: &[WindowRegion], point: [f32; 2]) -> Option<&WindowRegion> {
    windows.iter().find(|window| {
        let [x, y, width, height] = window.bounds;

        point[0] >= x && point[0] <= x + width && point[1] >= y && point[1] <= y + height
    })
}

fn selection_region_at(windows: &[WindowRegion], point: [f32; 2]) -> [f32; 4] {
    window_region_at(windows, point).unwrap_or([0.0, 0.0, 1.0, 1.0])
}

fn normalized_desktop_bounds(
    desktop: DesktopBounds,
    region: NormalizedRegion,
) -> Result<DesktopRegion> {
    let desktop_width = desktop.width.to_f32().context("desktop is too wide")?;
    let desktop_height = desktop.height.to_f32().context("desktop is too tall")?;
    let x_offset = (region.x.clamp(0.0, 1.0) * desktop_width)
        .floor()
        .to_i32()
        .context("invalid desktop selection x coordinate")?;
    let y_offset = (region.y.clamp(0.0, 1.0) * desktop_height)
        .floor()
        .to_i32()
        .context("invalid desktop selection y coordinate")?;
    let width = (region.width.clamp(0.0, 1.0) * desktop_width)
        .round()
        .to_u32()
        .context("invalid desktop selection width")?
        .min(
            desktop
                .width
                .saturating_sub(x_offset.max(0).to_u32().unwrap_or(0)),
        );
    let height = (region.height.clamp(0.0, 1.0) * desktop_height)
        .round()
        .to_u32()
        .context("invalid desktop selection height")?
        .min(
            desktop
                .height
                .saturating_sub(y_offset.max(0).to_u32().unwrap_or(0)),
        );

    anyhow::ensure!(width > 0 && height > 0, "selected desktop region is empty");

    Ok(DesktopRegion {
        x: desktop.x.saturating_add(x_offset),
        y: desktop.y.saturating_add(y_offset),
        width,
        height,
    })
}

fn exact_window_bounds(
    desktop: DesktopBounds,
    window: DesktopBounds,
    image_width: u32,
    image_height: u32,
) -> Result<CropBounds> {
    let relative_x = u32::try_from(window.x.saturating_sub(desktop.x))
        .context("window starts outside the captured display")?;
    let relative_y = u32::try_from(window.y.saturating_sub(desktop.y))
        .context("window starts outside the captured display")?;
    let x = scale_coordinate(relative_x, desktop.width, image_width)?;
    let y = scale_coordinate(relative_y, desktop.height, image_height)?;
    let right = scale_coordinate(
        relative_x.saturating_add(window.width),
        desktop.width,
        image_width,
    )?;
    let bottom = scale_coordinate(
        relative_y.saturating_add(window.height),
        desktop.height,
        image_height,
    )?;
    let width = right.saturating_sub(x).min(image_width.saturating_sub(x));
    let height = bottom.saturating_sub(y).min(image_height.saturating_sub(y));

    anyhow::ensure!(width > 0 && height > 0, "selected window region is empty");

    Ok(CropBounds {
        x,
        y,
        width,
        height,
    })
}

fn scale_coordinate(value: u32, source_extent: u32, target_extent: u32) -> Result<u32> {
    anyhow::ensure!(source_extent > 0, "captured display has an empty extent");

    let scaled = (u64::from(value) * u64::from(target_extent) + u64::from(source_extent) / 2)
        / u64::from(source_extent);

    u32::try_from(scaled)
        .context("scaled window coordinate is too large")
        .map(|coordinate| coordinate.min(target_extent))
}

fn encode_sdr_png(image: RgbaImage, filename: &str) -> Result<UploadPayload> {
    let mut bytes = Vec::new();

    DynamicImage::ImageRgba8(image)
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .context("failed to encode screenshot")?;

    Ok(UploadPayload::from_bytes(
        bytes,
        filename.to_owned(),
        "image/png".to_owned(),
    ))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
