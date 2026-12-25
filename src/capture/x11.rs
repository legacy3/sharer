//! Displays and pixels of an X11 desktop, in physical pixels.
//!
//! `xcap` divides the bounds of a display by `Xft.dpi`.
//! It does not do so with the positions of windows and the rectangles that it captures.
//! On a scaled desktop, a region would come from another place and in another size.

use anyhow::{Context as _, Result};
use image::RgbaImage;
use x11rb::{
    connection::Connection as _,
    protocol::{
        randr::ConnectionExt as _,
        xfixes::{ConnectionExt as _, GetCursorImageReply},
        xproto::{AtomEnum, ConnectionExt as _, ImageFormat, ImageOrder},
    },
    rust_connection::RustConnection,
};

use super::{ChosenRegion, DesktopBounds, DesktopRegion, DisplayLayout, Pointer, ScreenInUse};

/// A connection to the X server of this session.
#[derive(Debug)]
pub(super) struct Desktop {
    connection: RustConnection,
    root: u32,
    /// Whether the X server says what the pointer looks like.
    has_pointer: bool,
}

/// One display of the X server.
#[derive(Debug)]
struct Monitor {
    outputs: Vec<u32>,
    /// Its place on the desktop.
    bounds: DesktopBounds,
    is_main: bool,
}

impl Desktop {
    /// Nothing on Wayland, where the positions of an X server mean something else.
    ///
    /// Nothing either for displays with an unusual number of colors.
    /// `xcap` handles both.
    pub(super) fn connect() -> Option<Self> {
        if is_wayland() {
            return None;
        }

        let (connection, screen) = x11rb::connect(None).ok()?;
        let setup = connection.setup();
        let screen = setup.roots.get(screen)?;
        let root = screen.root;
        let has_whole_bytes = matches!(screen.root_depth, 24 | 32)
            && setup
                .pixmap_formats
                .iter()
                .any(|format| format.depth == screen.root_depth && format.bits_per_pixel == 32);

        // The extension wants to be asked for its version before anything else.
        let has_pointer = connection
            .xfixes_query_version(5, 0)
            .is_ok_and(|version| version.reply().is_ok());

        has_whole_bytes.then_some(Self {
            connection,
            root,
            has_pointer,
        })
    }

    /// The display that shows this output.
    pub(super) fn bounds(&self, output: u32) -> Result<DesktopBounds> {
        self.monitors()?
            .into_iter()
            .find(|monitor| monitor.outputs.contains(&output))
            .map(|monitor| monitor.bounds)
            .context("the display is no longer connected")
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
        let image = image
            .reply()
            .context("the X server did not return the region")?;
        let is_blue_first = self.connection.setup().image_byte_order == ImageOrder::LSB_FIRST;
        let mut pixels = image.data;

        for pixel in pixels.as_chunks_mut::<4>().0 {
            if is_blue_first {
                pixel.swap(0, 2);
            } else {
                pixel.rotate_left(1);
            }

            pixel[3] = u8::MAX;
        }

        let mut picture = RgbaImage::from_raw(region.width, region.height, pixels)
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

    /// Four widths of a border: left, right, top and bottom. Zero if there is none.
    fn extents(&self, window: u32, name: &str) -> [u32; 4] {
        let read = || {
            let atom = self
                .connection
                .intern_atom(true, name.as_bytes())
                .ok()?
                .reply()
                .ok()?
                .atom;
            let property = self
                .connection
                .get_property(false, window, atom, AtomEnum::CARDINAL, 0, 4)
                .ok()?
                .reply()
                .ok()?;
            let widths = property.value32()?.collect::<Vec<_>>();

            <[u32; 4]>::try_from(widths).ok()
        };

        read().unwrap_or_default()
    }

    fn monitors(&self) -> Result<Vec<Monitor>> {
        Ok(self
            .connection
            .randr_get_monitors(self.root, true)?
            .reply()?
            .monitors
            .into_iter()
            .map(|monitor| Monitor {
                outputs: monitor.outputs,
                bounds: DesktopBounds {
                    x: monitor.x.into(),
                    y: monitor.y.into(),
                    width: monitor.width.into(),
                    height: monitor.height.into(),
                },
                is_main: monitor.primary,
            })
            .collect())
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
