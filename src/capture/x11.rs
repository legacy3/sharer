//! Displays and pixels of an X11 desktop, in physical pixels.
//!
//! `xcap` divides the bounds of a display by `Xft.dpi`.
//! It does not do so with the positions of windows and the rectangles that it captures.
//! On a scaled desktop, a region would come from another place and in another size.

mod pixels;

use anyhow::{Context as _, Result};
use image::RgbaImage;
use num_traits::ToPrimitive as _;
use x11rb::{
    connection::Connection as _,
    errors::ReplyError,
    protocol::{
        ErrorKind,
        randr::ConnectionExt as _,
        xfixes::{ConnectionExt as _, GetCursorImageReply},
        xproto::{AtomEnum, ConnectionExt as _, ImageFormat, MapState},
    },
    rust_connection::RustConnection,
};

use self::pixels::Pixels;
use super::{
    ChosenRegion, DISPLAYS_CHANGED, DesktopBounds, DesktopRegion, DisplayLayout, Pointer,
    ScreenInUse, all_windows, intersect_bounds, not_captured,
};

/// A connection to the X server of this session.
#[derive(Debug)]
pub(super) struct Desktop {
    connection: RustConnection,
    root: u32,
    /// The whole desktop, as it was when the connection began.
    whole: DesktopBounds,
    pixels: Pixels,
    /// Whether the X server says what the pointer looks like.
    has_pointer: bool,
}

/// One display of the X server.
#[derive(Debug)]
struct Monitor {
    /// The number of its name, for example `DP-1`.
    name: u32,
    /// Its place on the desktop.
    bounds: DesktopBounds,
    is_main: bool,
}

impl Desktop {
    /// Nothing on Wayland, where the positions of an X server mean something else.
    ///
    /// Nothing either for a screen with an unusual kind of pixels, such as a palette.
    /// `xcap` handles both.
    pub(super) fn connect() -> Option<Self> {
        if is_wayland() {
            return None;
        }

        let (connection, screen) = x11rb::connect(None).ok()?;
        let setup = connection.setup();
        let screen = setup.roots.get(screen)?;
        let root = screen.root;
        let whole = DesktopBounds {
            x: 0,
            y: 0,
            width: screen.width_in_pixels.into(),
            height: screen.height_in_pixels.into(),
        };
        let pixels = Pixels::of(setup, screen)?;

        // The extension wants to be asked for its version before anything else.
        let has_pointer = connection
            .xfixes_query_version(5, 0)
            .is_ok_and(|version| version.reply().is_ok());

        Some(Self {
            connection,
            root,
            whole,
            pixels,
            has_pointer,
        })
    }

    /// A picture of every display without the pointer.
    pub(super) fn freeze(&self) -> Result<Vec<(DesktopBounds, RgbaImage)>> {
        self.monitors()?
            .into_iter()
            .map(|monitor| {
                let region = DesktopRegion::from_bounds(monitor.bounds);
                let picture = self
                    .capture(region, Pointer::Hidden)
                    .with_context(|| not_captured(self.atom_name(monitor.name)))?;

                Ok((monitor.bounds, picture))
            })
            .collect()
    }

    /// Whether the display on which a region was chosen is still the same.
    pub(super) fn still_has(&self, chosen: &ChosenRegion) -> Result<bool> {
        Ok(self
            .monitors()?
            .into_iter()
            .any(|monitor| chosen.is_on(monitor.bounds)))
    }

    /// All displays with their places. An X server counts in pixels.
    pub(super) fn displays(&self, screen: ScreenInUse) -> Result<Vec<DisplayLayout>> {
        let monitors = self.monitors()?;
        let in_use = index_in_use(&monitors, screen);

        Ok(monitors
            .into_iter()
            .enumerate()
            .filter_map(|(index, monitor)| {
                let bounds = monitor.bounds;
                let pixels = (bounds.width, bounds.height);

                DisplayLayout::new(bounds, pixels, in_use == Some(index))
            })
            .collect())
    }

    /// The place of the display in use.
    pub(super) fn display_in_use(&self, screen: ScreenInUse) -> Result<DesktopBounds> {
        let monitors = self.monitors()?;

        index_in_use(&monitors, screen)
            .map(|index| monitors[index].bounds)
            .context("no display is connected")
    }

    /// Where the pointer is.
    pub(super) fn pointer(&self) -> Option<(i32, i32)> {
        let pointer = self
            .connection
            .query_pointer(self.root)
            .ok()?
            .reply()
            .ok()?;

        // An X server can have several screens that are no parts of one desktop.
        pointer
            .same_screen
            .then_some((pointer.root_x.into(), pointer.root_y.into()))
    }

    /// The windows on the screen, from the topmost to the lowest.
    ///
    /// A window manager lists those of all virtual desktops.
    /// Most unmap the ones that nobody sees. Mutter only says that they are iconic.
    /// `KWin` does neither, so their numbers count as well.
    pub(super) fn windows(&self) -> Result<Vec<xcap::Window>> {
        let desktops = self.virtual_desktops();
        let mut windows = all_windows()?;

        windows.retain(|window| {
            window.id().is_ok_and(|window| {
                self.is_shown(window) && desktops.can_show(self.virtual_desktop(window))
            })
        });

        Ok(windows)
    }

    /// Copy a rectangle of the desktop.
    ///
    /// The X server leaves the pointer out of it, so it is drawn on top here.
    pub(super) fn capture(&self, region: DesktopRegion, pointer: Pointer) -> Result<RgbaImage> {
        let image = self.connection.get_image(
            ImageFormat::Z_PIXMAP,
            self.root,
            i16::try_from(region.x).context("the region starts too far right")?,
            i16::try_from(region.y).context("the region starts too far down")?,
            u16::try_from(region.width).context("the region is too wide")?,
            u16::try_from(region.height).context("the region is too tall")?,
            u32::MAX,
        )?;
        // Both are asked for at once, so that the pointer is where it was in the picture.
        let pointer = (pointer == Pointer::Shown && self.has_pointer)
            .then(|| self.connection.xfixes_get_cursor_image())
            .transpose()?;
        let image = image.reply().map_err(not_captured_because)?;
        let mut picture = self
            .pixels
            .picture(image.data, region.width, region.height)
            .context("the X server returned another size than requested")?;

        // A picture without a pointer is better than none.
        if let Some(pointer) = pointer.and_then(|pointer| pointer.reply().ok()) {
            draw_pointer(&mut picture, (region.x, region.y), &pointer);
        }

        Ok(picture)
    }

    /// A window as somebody sees it: with its title bar, but without an invisible border.
    ///
    /// `client` is the area that the program itself draws.
    pub(super) fn visible_bounds(&self, window: u32, client: DesktopBounds) -> DesktopBounds {
        // Window managers add a frame, and toolkits with their own title bar add a shadow.
        let frame = self.extents(window, "_NET_FRAME_EXTENTS");
        let shadow = self.extents(window, "_GTK_FRAME_EXTENTS");

        with_borders(client, frame, shadow)
    }

    /// Whether neither the X server nor the window manager has put a window away.
    fn is_shown(&self, window: u32) -> bool {
        const ICONIC_STATE: u32 = 3;

        let is_viewable = self
            .connection
            .get_window_attributes(window)
            .ok()
            .and_then(|attributes| attributes.reply().ok())
            .is_some_and(|attributes| attributes.map_state == MapState::VIEWABLE);

        is_viewable
            && self
                .numbers(window, "WM_STATE", 1)
                .is_none_or(|state| state != [ICONIC_STATE])
    }

    /// The virtual desktop of a window, if the window manager has any.
    fn virtual_desktop(&self, window: u32) -> Option<u32> {
        self.numbers(window, "_NET_WM_DESKTOP", 1)?.first().copied()
    }

    fn virtual_desktops(&self) -> VirtualDesktops {
        /// More than any window manager has. Every one takes two numbers.
        const MOST: u32 = 1024;

        let numbers = |name, most| self.numbers(self.root, name, most).unwrap_or_default();
        let displays = self.monitors().unwrap_or_default();

        VirtualDesktops {
            current: numbers("_NET_CURRENT_DESKTOP", 1).first().copied(),
            displays: numbers("_NET_DESKTOP_VIEWPORT", 2 * MOST)
                .as_chunks::<2>()
                .0
                .iter()
                .map(|corner| {
                    let corner = corner.map(|place| place.to_i32());

                    displays.iter().position(|display| {
                        corner == [Some(display.bounds.x), Some(display.bounds.y)]
                    })
                })
                .collect(),
        }
    }

    /// Four widths of a border: left, right, top and bottom. Zero if there is none.
    fn extents(&self, window: u32, name: &str) -> [u32; 4] {
        self.numbers(window, name, 4)
            .and_then(|widths| widths.try_into().ok())
            .unwrap_or_default()
    }

    /// Read a property that holds numbers, but no more than `most` of them.
    fn numbers(&self, window: u32, name: &str, most: u32) -> Option<Vec<u32>> {
        let atom = self
            .connection
            .intern_atom(true, name.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;
        let property = self
            .connection
            .get_property(false, window, atom, AtomEnum::ANY, 0, most)
            .ok()?
            .reply()
            .ok()?;

        Some(property.value32()?.collect())
    }

    fn atom_name(&self, atom: u32) -> Option<String> {
        let name = self.connection.get_atom_name(atom).ok()?.reply().ok()?.name;

        String::from_utf8(name).ok()
    }

    /// The displays of the desktop, also those that no output belongs to.
    ///
    /// Outputs that show the same are one display.
    fn monitors(&self) -> Result<Vec<Monitor>> {
        let mut displays = Vec::<Monitor>::new();

        for monitor in self
            .connection
            .randr_get_monitors(self.root, true)?
            .reply()?
            .monitors
        {
            let bounds = DesktopBounds {
                x: monitor.x.into(),
                y: monitor.y.into(),
                width: monitor.width.into(),
                height: monitor.height.into(),
            };
            // The user can make a display that lies beyond the desktop, where nothing is.
            let Some(bounds) = intersect_bounds(bounds, self.whole) else {
                continue;
            };

            if let Some(same) = displays.iter_mut().find(|other| other.bounds == bounds) {
                same.is_main |= monitor.primary;
            } else {
                displays.push(Monitor {
                    name: monitor.name,
                    bounds,
                    is_main: monitor.primary,
                });
            }
        }

        Ok(displays)
    }
}

/// What a window manager says about its virtual desktops.
#[derive(Debug)]
pub(super) struct VirtualDesktops {
    /// The one on the screen. If every display shows one of its own, that of the display in use.
    pub(super) current: Option<u32>,
    /// The display that each of them belongs to. `KWin` and openbox name the first one for all.
    pub(super) displays: Vec<Option<usize>>,
}

impl VirtualDesktops {
    /// Whether the numbers allow that a window of this virtual desktop is on the screen.
    pub(super) fn can_show(&self, own: Option<u32>) -> bool {
        let display = |desktop: Option<u32>| self.displays.get(desktop?.to_usize()?).copied();

        // Herbstluftwm and awesome show one on every display, but name a single place or none.
        // They unmap all others. A window that is on every desktop has a number without a place.
        let Some((own_display, current_display)) = display(own).zip(display(self.current)) else {
            return true;
        };

        own == self.current
            || own_display
                .zip(current_display)
                .is_some_and(|(own, current)| own != current)
    }
}

/// Why the X server gave no picture of a region.
///
/// It says that something does not match when the screen no longer has all of it.
pub(super) fn not_captured_because(error: ReplyError) -> anyhow::Error {
    match error {
        ReplyError::X11Error(error) if error.error_kind == ErrorKind::Match => {
            anyhow::anyhow!(DISPLAYS_CHANGED)
        }

        error => anyhow::Error::new(error).context("the X server did not return the region"),
    }
}

fn index_in_use(monitors: &[Monitor], screen: ScreenInUse) -> Option<usize> {
    let places = monitors
        .iter()
        .map(|monitor| (monitor.bounds, monitor.is_main))
        .collect::<Vec<_>>();

    screen.position(&places)
}

/// Draw the pointer on a picture that begins at `(left, top)` of the desktop.
pub(super) fn draw_pointer(
    picture: &mut RgbaImage,
    (left, top): (i32, i32),
    pointer: &GetCursorImageReply,
) {
    let width = usize::from(pointer.width);

    if width == 0 {
        return;
    }

    // The place of a pointer is where it points to, somewhere in its own picture.
    let begin =
        |place: i16, tip: u16, start: i32| i64::from(place) - i64::from(tip) - i64::from(start);
    let column = begin(pointer.x, pointer.xhot, left);
    let row = begin(pointer.y, pointer.yhot, top);

    for (line, colors) in (row..).zip(pointer.cursor_image.chunks_exact(width)) {
        for (place, color) in (column..).zip(colors) {
            let pixel = u32::try_from(place)
                .ok()
                .zip(u32::try_from(line).ok())
                .and_then(|(x, y)| picture.get_pixel_mut_checked(x, y));

            if let Some(pixel) = pixel {
                let [alpha, red, green, blue] = color.to_be_bytes();

                // The colors of a pointer are multiplied with its opacity already.
                for (below, above) in pixel.0.iter_mut().zip([red, green, blue]) {
                    let rest = u16::from(*below) * u16::from(u8::MAX - alpha);
                    let rest = u8::try_from((rest + 127) / 255).unwrap_or(u8::MAX);

                    *below = above.saturating_add(rest);
                }
            }
        }
    }
}

/// Add one border around a rectangle and take away another one.
///
/// Both are widths on the left, right, top and bottom.
pub(super) fn with_borders(
    client: DesktopBounds,
    outside: [u32; 4],
    inside: [u32; 4],
) -> DesktopBounds {
    // No border is that wide, but any program can write anything into its properties.
    const WIDEST: u32 = 512;

    let [left, right, top, bottom] = [0, 1, 2, 3].map(|side| {
        let width = |border: [u32; 4]| i64::from(border[side].min(WIDEST));

        width(outside) - width(inside)
    });
    let length = |length: u32, more: i64| u32::try_from(i64::from(length) + more).ok();
    let place = |place: i32, less: i64| i32::try_from(i64::from(place) - less).ok();
    let bounds = || {
        Some(DesktopBounds {
            x: place(client.x, left)?,
            y: place(client.y, top)?,
            width: length(client.width, left + right)?,
            height: length(client.height, top + bottom)?,
        })
    };

    bounds()
        .filter(|bounds| bounds.width > 0 && bounds.height > 0)
        .unwrap_or(client)
}

/// The same decision as in `xcap`, which captures the pixels on Wayland.
pub(super) fn is_wayland() -> bool {
    std::env::var_os("XDG_SESSION_TYPE").is_some_and(|kind| kind == "wayland")
        || std::env::var_os("WAYLAND_DISPLAY")
            .is_some_and(|display| display.to_string_lossy().to_lowercase().contains("wayland"))
}
