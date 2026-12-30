//! The display that a capture of the full screen takes.

#[cfg(not(target_os = "macos"))]
use anyhow::Context as _;
use anyhow::Result;
#[cfg(target_os = "linux")]
use image::RgbaImage;

#[cfg(windows)]
use super::DisplayLayout;
use super::{
    CaptureColorMode, DesktopBounds, NormalizedRegion, WindowRegion, titles::window_filling,
};
#[cfg(target_os = "linux")]
use super::{DesktopRegion, Pointer, encode_sdr_png, wayland, x11};
#[cfg(not(target_os = "macos"))]
use super::{all_monitors, all_windows, monitor_bounds, visible_window_regions};
use crate::{
    config::{CaptureResolution, ResizeQuality},
    upload::UploadPayload,
};

/// The display on which somebody works: the one with the mouse pointer.
///
/// It is found once, so that a picture and its name are about the same display.
/// It is the main display on Wayland, where no program knows the pointer, and by default.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenInUse {
    pointer: Option<(i32, i32)>,
}

impl ScreenInUse {
    /// Look where the pointer is now.
    #[must_use]
    pub fn find() -> Self {
        Self { pointer: pointer() }
    }

    /// Capture all of this display.
    ///
    /// On an HDR display of Windows, anything brighter than 80 nits makes an Ultra HDR JPEG.
    /// The white of ordinary windows is usually brighter than that.
    /// Viewers without HDR show the standard picture inside of it.
    /// Everything else becomes an RGBA PNG.
    /// The remark says why a screen that needs HDR became a PNG all the same.
    ///
    /// # Errors
    ///
    /// Returns an error when display capture or encoding fails.
    pub fn capture(
        self,
        color_mode: CaptureColorMode,
        capture_resolution: CaptureResolution,
        resize_quality: ResizeQuality,
    ) -> Result<(UploadPayload, Option<String>)> {
        #[cfg(windows)]
        {
            let _ = capture_resolution;
            let _ = resize_quality;
            let device = self.monitor()?.name().context("the display has no name")?;

            super::windows::capture_display(&device, color_mode)
        }

        #[cfg(target_os = "macos")]
        return Ok((
            super::macos::capture_display(self, color_mode, capture_resolution, resize_quality)?,
            None,
        ));

        #[cfg(target_os = "linux")]
        {
            let _ = color_mode;
            let _ = capture_resolution;
            let _ = resize_quality;

            Ok((encode_sdr_png(self.picture()?, "screenshot.png")?, None))
        }
    }

    /// The title of the window that fills most of this display.
    ///
    /// Ask as soon as the windows of the caller have left the screen.
    #[must_use]
    pub fn window_title(self) -> Option<String> {
        let whole = NormalizedRegion::new([0.0, 0.0, 1.0, 1.0]);

        window_filling(&self.windows()?, whole).map(|window| window.title.clone())
    }

    /// The windows on this display, as a click on its overlay would take them.
    #[cfg(target_os = "linux")]
    pub(super) fn windows(self) -> Option<Vec<WindowRegion>> {
        if let Some(session) = wayland::Session::connect() {
            return session.windows_of_main();
        }

        let Some(desktop) = x11::Desktop::connect() else {
            let bounds = monitor_bounds(&self.monitor().ok()?).ok()?;

            return Some(visible_window_regions(
                &all_windows().ok()?,
                bounds,
                |window| super::window_bounds(window).ok(),
            ));
        };
        let bounds = desktop.display_in_use(self).ok()?;

        Some(visible_window_regions(
            &desktop.windows().ok()?,
            bounds,
            |window| super::visible_bounds(Some(&desktop), window),
        ))
    }

    /// The windows on this display, as a click on its overlay would take them.
    #[cfg(windows)]
    pub(super) fn windows(self) -> Option<Vec<WindowRegion>> {
        let bounds = monitor_bounds(&self.monitor().ok()?).ok()?;

        Some(visible_window_regions(
            &all_windows().ok()?,
            bounds,
            |window| super::window_bounds(window).ok(),
        ))
    }

    /// Whether the pointer is known to be on a display.
    pub(super) fn is_on(self, display: DesktopBounds) -> bool {
        self.pointer.is_some_and(|(x, y)| {
            let is_in = |place: i32, start: i32, length: u32| {
                place >= start && place < start.saturating_add_unsigned(length)
            };

            is_in(x, display.x, display.width) && is_in(y, display.y, display.height)
        })
    }

    /// Find this display among others, of which one may be the main one.
    ///
    /// A pointer between two displays is on none of them.
    /// An X server does not have to name a main one, and then it is the first.
    #[cfg(any(not(target_os = "macos"), test))]
    pub(super) fn position(self, displays: &[(DesktopBounds, bool)]) -> Option<usize> {
        displays
            .iter()
            .position(|(bounds, _)| self.is_on(*bounds))
            .or_else(|| displays.iter().position(|(_, is_main)| *is_main))
            .or_else(|| (!displays.is_empty()).then_some(0))
    }

    /// All displays with their places. Windows counts in pixels.
    #[cfg(windows)]
    pub(super) fn displays(self) -> Result<Vec<DisplayLayout>> {
        let bounds = all_monitors()?
            .iter()
            .map(|monitor| Ok((monitor_bounds(monitor)?, monitor.is_primary()?)))
            .collect::<Result<Vec<_>>>()?;
        let in_use = self.position(&bounds);

        Ok(bounds
            .into_iter()
            .enumerate()
            .filter_map(|(index, (bounds, _))| {
                let pixels = (bounds.width, bounds.height);

                DisplayLayout::new(bounds, pixels, in_use == Some(index))
            })
            .collect())
    }

    /// The windows on this display, as a click on its overlay would take them.
    #[cfg(target_os = "macos")]
    fn windows(self) -> Option<Vec<WindowRegion>> {
        super::macos::windows_of(self)
    }

    #[cfg(not(target_os = "macos"))]
    fn monitor(self) -> Result<xcap::Monitor> {
        let mut monitors = all_monitors()?;
        let places = monitors
            .iter()
            .map(|monitor| {
                let is_main = monitor
                    .is_primary()
                    .context("failed to identify the primary display")?;

                Ok((monitor_bounds(monitor)?, is_main))
            })
            .collect::<Result<Vec<_>>>()?;
        let index = self.position(&places).context("no display is connected")?;

        Ok(monitors.swap_remove(index))
    }

    #[cfg(target_os = "linux")]
    fn picture(self) -> Result<RgbaImage> {
        if let Some(mut session) = wayland::Session::connect() {
            return session.capture_main();
        }

        if let Some(desktop) = x11::Desktop::connect() {
            let region = DesktopRegion::from_bounds(desktop.display_in_use(self)?);

            return desktop.capture(region, Pointer::Shown);
        }

        self.monitor()?
            .capture_image()
            .context("failed to capture the display")
    }
}

#[cfg(target_os = "linux")]
fn pointer() -> Option<(i32, i32)> {
    x11::Desktop::connect()?.pointer()
}

#[cfg(windows)]
fn pointer() -> Option<(i32, i32)> {
    super::windows::pointer()
}

#[cfg(target_os = "macos")]
fn pointer() -> Option<(i32, i32)> {
    super::macos::pointer()
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn display(x: i32, y: i32, is_main: bool) -> (DesktopBounds, bool) {
        let bounds = DesktopBounds {
            x,
            y,
            width: 800,
            height: 600,
        };

        (bounds, is_main)
    }

    #[test]
    fn the_display_with_the_pointer_is_taken() {
        let displays = [display(-800, 100, false), display(0, 0, true)];
        let taken = |pointer| ScreenInUse { pointer }.position(&displays);

        assert_eq!(taken(Some((-1, 100))), Some(0));
        assert_eq!(taken(Some((0, 100))), Some(1), "the edge belongs to one");
        assert_eq!(taken(Some((799, 599))), Some(1));
    }

    #[test]
    fn the_main_display_is_taken_where_the_pointer_is_not_known() {
        let displays = [display(0, 0, false), display(800, 0, true)];
        let taken = |pointer| ScreenInUse { pointer }.position(&displays);

        assert_eq!(taken(None), Some(1));
        assert_eq!(taken(Some((100, 900))), Some(1), "below both of them");

        let unnamed = [display(0, 0, false), display(800, 0, false)];

        assert_eq!(ScreenInUse { pointer: None }.position(&unnamed), Some(0));
        assert_eq!(ScreenInUse { pointer: None }.position(&[]), None);
    }
}
