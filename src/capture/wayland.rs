//! Pictures of the displays of a Wayland desktop.
//!
//! `xcap` asks the X server inside the Wayland session how large a display is.
//! But that server does not know how many pixels a scaled display has.
//! Here the compositor says where a display is, and the picture itself says how large it is.

mod client;
mod portal;

use std::cell::RefCell;

use anyhow::{Context as _, Result};
use image::{RgbaImage, imageops};
use num_traits::ToPrimitive as _;
use x11rb::protocol::{randr::ConnectionExt as _, xproto::ConnectionExt as _};

use self::client::Compositor;
use super::{
    ChosenRegion, CropBounds, DISPLAYS_CHANGED, DesktopBounds, DisplayLayout, Pointer,
    WaylandIdentity, WindowRegion, exact_window_bounds,
};

/// The displays of the running session, before their pictures are taken.
#[derive(Debug)]
pub(super) struct Session {
    compositor: Compositor,
}

/// One display and what it shows.
#[derive(Debug)]
pub(super) struct Display {
    /// The interface finds the display with it, and so does a recording.
    pub identity: WaylandIdentity,
    /// All displays stand side by side here, in the pixels of their pictures.
    ///
    /// The desktop itself has no common pixels, because every display has its own scale.
    pub bounds: DesktopBounds,
    pub picture: RgbaImage,
}

impl Session {
    /// Nothing if no Wayland compositor answers.
    pub(super) fn connect() -> Option<Self> {
        let is_named = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());

        is_named
            .then(Compositor::connect)?
            .map(|compositor| Self { compositor })
    }

    /// Whether pictures can follow each other quickly, without a question to the user.
    pub(super) fn can_record(&self) -> bool {
        self.compositor.gives_pictures()
    }

    /// All displays with their places, without a picture of them.
    pub(super) fn displays(&self) -> Vec<DisplayLayout> {
        let main = main_display();

        self.compositor
            .outputs()
            .iter()
            .filter_map(|output| {
                let is_main = main.is_some() && output.name == main;

                DisplayLayout::new(output.place, output.pixels, is_main)
            })
            .collect()
    }

    /// Take a picture of every display.
    pub(super) fn capture(&mut self) -> Result<Vec<Display>> {
        let pictures = if self.compositor.gives_pictures() {
            (0..self.compositor.outputs().len())
                .map(|output| self.compositor.capture(output, Pointer::Hidden))
                .collect::<Result<Vec<_>>>()
                .context("the compositor returned no picture")?
        } else {
            let places = self
                .compositor
                .outputs()
                .iter()
                .map(|output| output.place)
                .collect::<Vec<_>>();

            cut_apart(&portal::capture_desktop()?, &places)
        };
        let identities = self
            .compositor
            .outputs()
            .iter()
            .map(|output| WaylandIdentity {
                connector: output.name.clone(),
                place: output.place,
            });

        Ok(line_up(identities.zip(pictures)))
    }

    /// Take a picture of the main display.
    ///
    /// The pointer is in it if the compositor can do that.
    pub(super) fn capture_main(&mut self) -> Result<RgbaImage> {
        let main = main_display();
        let outputs = self.compositor.outputs();
        let index = outputs
            .iter()
            .position(|output| main.is_some() && output.name == main)
            .unwrap_or_default();

        anyhow::ensure!(!outputs.is_empty(), "no display is connected");

        if self.compositor.gives_pictures() {
            return self
                .compositor
                .capture(index, Pointer::Shown)
                .context("the compositor returned no picture");
        }

        Ok(self.capture()?.swap_remove(index).picture)
    }

    /// Follow one region, in the coordinates of [`Display::bounds`].
    pub(super) fn record(mut self, chosen: &ChosenRegion, pointer: Pointer) -> Result<Film> {
        let displays = self.capture()?;
        let (display, crop) = find(&displays, chosen)?;

        Ok(Film {
            display,
            extent: displays[display].picture.dimensions(),
            crop,
            pointer,
            compositor: RefCell::new(self.compositor),
        })
    }
}

/// A region whose picture is taken again and again.
#[derive(Debug)]
pub(super) struct Film {
    /// The connection stays open between the pictures.
    compositor: RefCell<Compositor>,
    display: usize,
    /// How many pixels the display had when the region was chosen.
    extent: (u32, u32),
    crop: CropBounds,
    pointer: Pointer,
}

impl Film {
    pub(super) fn capture(&self) -> Result<RgbaImage> {
        let picture = self
            .compositor
            .borrow_mut()
            .capture(self.display, self.pointer)?;

        anyhow::ensure!(
            picture.dimensions() == self.extent,
            "the display has changed since the recording started"
        );

        Ok(cut(&picture, self.crop))
    }
}

/// The display on which a region was chosen, and its place in the picture.
///
/// The place alone does not tell. It moves when a display before this one gets another size.
fn find(displays: &[Display], chosen: &ChosenRegion) -> Result<(usize, CropBounds)> {
    let (index, display) = displays
        .iter()
        .enumerate()
        .find(|(_, display)| {
            chosen.wayland.as_ref() == Some(&display.identity) && chosen.is_on(display.bounds)
        })
        .context(DISPLAYS_CHANGED)?;
    let (width, height) = display.picture.dimensions();

    exact_window_bounds(display.bounds, chosen.region.bounds(), width, height)
        .map(|crop| (index, crop))
}

fn cut(picture: &RgbaImage, part: CropBounds) -> RgbaImage {
    imageops::crop_imm(picture, part.x, part.y, part.width, part.height).to_image()
}

/// The windows on a display that programs for X have opened.
///
/// No compositor tells a program about the windows of others.
pub(super) fn window_regions(display: &Display) -> Vec<WindowRegion> {
    let seen = display.identity.connector.as_deref().and_then(x_display);
    let Some((seen, windows)) = seen.zip(xcap::Window::all().ok()) else {
        return Vec::new();
    };

    super::visible_window_regions(&windows, seen, place)
        .into_iter()
        .filter_map(|window| {
            let (width, height) = (display.bounds.width, display.bounds.height);
            let place = exact_window_bounds(seen, window.desktop_bounds, width, height).ok()?;

            Some(WindowRegion {
                desktop_bounds: DesktopBounds {
                    x: display.bounds.x + place.x.to_i32()?,
                    y: place.y.to_i32()?,
                    width: place.width,
                    height: place.height,
                },
                ..window
            })
        })
        .collect()
}

/// The windows on the main display that programs for X have opened.
pub(super) fn windows_of_main_display() -> Option<Vec<WindowRegion>> {
    let displays = x_displays()?;
    let main = displays
        .iter()
        .find(|display| display.is_main)
        .or_else(|| displays.first())?;

    Some(super::visible_window_regions(
        &xcap::Window::all().ok()?,
        main.bounds,
        place,
    ))
}

/// Where a program for X has opened a window. A frame around it is not known here.
fn place(window: &xcap::Window) -> Option<DesktopBounds> {
    super::window_bounds(window).ok()
}

/// A display as the X server inside the session sees it.
fn x_display(name: &str) -> Option<DesktopBounds> {
    x_displays()?
        .into_iter()
        .find(|display| display.name == name)
        .map(|display| display.bounds)
}

/// The name of the main display. Wayland itself has none.
fn main_display() -> Option<String> {
    x_displays()?
        .into_iter()
        .find(|display| display.is_main)
        .map(|display| display.name)
}

#[derive(Debug)]
struct XDisplay {
    name: String,
    is_main: bool,
    bounds: DesktopBounds,
}

fn x_displays() -> Option<Vec<XDisplay>> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = x11rb::connection::Connection::setup(&connection)
        .roots
        .get(screen)?
        .root;
    let monitors = connection
        .randr_get_monitors(root, true)
        .ok()?
        .reply()
        .ok()?
        .monitors;

    Some(
        monitors
            .into_iter()
            .filter_map(|monitor| {
                let name = connection.get_atom_name(monitor.name).ok()?.reply().ok()?;

                Some(XDisplay {
                    name: String::from_utf8(name.name).ok()?,
                    is_main: monitor.primary,
                    bounds: DesktopBounds {
                        x: monitor.x.into(),
                        y: monitor.y.into(),
                        width: monitor.width.into(),
                        height: monitor.height.into(),
                    },
                })
            })
            .collect(),
    )
}

/// Give the picture of every display a place of its own.
fn line_up(pictures: impl Iterator<Item = (WaylandIdentity, RgbaImage)>) -> Vec<Display> {
    let mut left = 0_i32;

    pictures
        .map(|(identity, picture)| {
            let (width, height) = picture.dimensions();
            let bounds = DesktopBounds {
                x: left,
                y: 0,
                width,
                height,
            };

            left = left.saturating_add(width.to_i32().unwrap_or(i32::MAX));

            Display {
                identity,
                bounds,
                picture,
            }
        })
        .collect()
}

/// Cut one picture of the whole desktop into its displays.
///
/// `places` are where the compositor puts the displays, in units that say nothing about pixels.
fn cut_apart(desktop: &RgbaImage, places: &[DesktopBounds]) -> Vec<RgbaImage> {
    let Some(whole) = places.iter().copied().reduce(around) else {
        return Vec::new();
    };
    let (width, height) = desktop.dimensions();

    places
        .iter()
        .map(|place| {
            exact_window_bounds(whole, *place, width, height)
                .map_or_else(|_| desktop.clone(), |part| cut(desktop, part))
        })
        .collect()
}

/// The smallest rectangle around two others.
fn around(one: DesktopBounds, other: DesktopBounds) -> DesktopBounds {
    let end = |start: i32, length: u32| i64::from(start) + i64::from(length);
    let (x, y) = (one.x.min(other.x), one.y.min(other.y));
    let right = end(one.x, one.width).max(end(other.x, other.width));
    let bottom = end(one.y, one.height).max(end(other.y, other.height));

    DesktopBounds {
        x,
        y,
        width: (right - i64::from(x)).to_u32().unwrap_or(u32::MAX),
        height: (bottom - i64::from(y)).to_u32().unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::DesktopRegion;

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
            connector: name.map(ToOwned::to_owned),
            place,
        }
    }

    /// Displays that the compositor calls like this and puts there.
    fn displays<const COUNT: usize>(
        described: [(Option<&str>, DesktopBounds); COUNT],
    ) -> Vec<Display> {
        line_up(described.into_iter().map(|(name, place)| {
            let picture = numbered(place.width, place.height);

            (identity(name, place), picture)
        }))
    }

    /// Some compositors report the same place for every display.
    fn named<const COUNT: usize>(sizes: [(&str, u32, u32); COUNT]) -> Vec<Display> {
        displays(sizes.map(|(name, width, height)| (Some(name), place(0, 0, width, height))))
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
}
