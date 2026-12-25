//! How the desktop is laid out, for a drawing of it in the interface.
//!
//! It has places and sizes only. Titles and pictures of other programs stay out of it.

use super::ScreenInUse;

/// The displays of this computer and the windows on the one in use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopLayout {
    /// Empty where the interface itself knows the displays well enough.
    pub displays: Vec<DisplayLayout>,
    /// Left, top, width, and height as shares of the display in use. The topmost window is first.
    pub windows: Vec<[f32; 4]>,
}

/// One display of a desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayLayout {
    /// Left, top, width, and height in units of the desktop, which need not be pixels.
    pub place: [f32; 4],
    /// Width and height in pixels, as a capture of it has them.
    pub pixels: (u32, u32),
    /// Whether a capture of the full screen takes this one.
    pub is_in_use: bool,
}

impl DesktopLayout {
    /// Ask the system. This takes a moment, so never do it while drawing.
    #[must_use]
    pub fn read() -> Self {
        let screen = ScreenInUse::find();

        Self {
            displays: displays(screen),
            windows: windows(screen),
        }
    }
}

/// The toolkit sees one display on X11, whatever is connected.
///
/// On Wayland it rounds the scale of a display, which gives a wrong number of pixels.
#[cfg(target_os = "linux")]
fn displays(screen: ScreenInUse) -> Vec<DisplayLayout> {
    if let Some(session) = super::wayland::Session::connect() {
        return session.displays();
    }

    super::x11::Desktop::connect()
        .and_then(|desktop| desktop.displays(screen).ok())
        .unwrap_or_default()
}

/// The toolkit only knows the scale of the display on which its window stands.
#[cfg(windows)]
fn displays(screen: ScreenInUse) -> Vec<DisplayLayout> {
    screen.displays().unwrap_or_default()
}

#[cfg(target_os = "macos")]
const fn displays(_screen: ScreenInUse) -> Vec<DisplayLayout> {
    Vec::new()
}

/// The windows that a click on the overlay would take.
#[cfg(not(target_os = "macos"))]
fn windows(screen: ScreenInUse) -> Vec<[f32; 4]> {
    screen
        .windows()
        .unwrap_or_default()
        .into_iter()
        .map(|window| window.bounds)
        .collect()
}

/// macOS asks for a permission before it lists windows.
///
/// A drawing is no reason for that.
#[cfg(target_os = "macos")]
const fn windows(_screen: ScreenInUse) -> Vec<[f32; 4]> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
impl DisplayLayout {
    /// `None` for a display without an area.
    pub(super) fn new(
        place: super::DesktopBounds,
        pixels: (u32, u32),
        is_in_use: bool,
    ) -> Option<Self> {
        use num_traits::ToPrimitive as _;

        (pixels.0 > 0 && pixels.1 > 0).then_some(Self {
            place: [
                place.x.to_f32()?,
                place.y.to_f32()?,
                place.width.to_f32()?,
                place.height.to_f32()?,
            ],
            pixels,
            is_in_use,
        })
    }
}
