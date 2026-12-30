//! Pictures of the displays of a Wayland desktop.
//!
//! `xcap` asks the X server inside the Wayland session how large a display is.
//! But that server does not know how many pixels a scaled display has.
//! Here the compositor says where a display is, and the picture itself says how large it is.

mod client;
#[cfg(test)]
mod fake;
mod portal;

use std::cell::RefCell;

use anyhow::{Context as _, Result};
use image::{RgbaImage, imageops};
use num_traits::ToPrimitive as _;
use x11rb::protocol::{randr::ConnectionExt as _, xproto::ConnectionExt as _};

use self::client::{CHANGED, Compositor, Refused};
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

    /// Take a picture of every display that is not switched off.
    pub(super) fn capture(&mut self) -> Result<Vec<Display>> {
        let pictures = if self.compositor.gives_pictures() {
            self.expose()
                .context("the compositor returned no picture")?
        } else {
            let places = self
                .compositor
                .outputs()
                .iter()
                .map(|output| output.place)
                .collect::<Vec<_>>();

            cut_apart(&portal::capture_desktop()?, &places)
                .into_iter()
                .enumerate()
                .collect()
        };
        let outputs = self.compositor.outputs();
        let pictures = pictures.into_iter().map(|(number, picture)| {
            let output = &outputs[number];
            let identity = WaylandIdentity {
                number,
                connector: output.name.clone(),
                place: output.place,
            };

            (identity, picture)
        });

        Ok(line_up(pictures))
    }

    /// Take a picture of the main display.
    ///
    /// The pointer is in it if the compositor can do that.
    pub(super) fn capture_main(&mut self) -> Result<RgbaImage> {
        let names = self.names();
        let index = main_number(&names, main_display().as_deref());

        anyhow::ensure!(!names.is_empty(), "no display is connected");

        if self.compositor.gives_pictures() {
            return self
                .compositor
                .capture(index, Pointer::Shown)
                .context("the compositor returned no picture");
        }

        Ok(self.capture()?.swap_remove(index).picture)
    }

    /// The windows on the display of [`Self::capture_main`] that programs for X have opened.
    pub(super) fn windows_of_main(&self) -> Option<Vec<WindowRegion>> {
        let main = seen_by_x(&self.names(), &x_displays()?)?;

        Some(super::visible_window_regions(
            &xcap::Window::all().ok()?,
            main,
            place,
        ))
    }

    /// Follow one region, in the coordinates of [`Display::bounds`].
    pub(super) fn record(mut self, chosen: &ChosenRegion, pointer: Pointer) -> Result<Film> {
        let displays = self.capture()?;
        let (display, crop) = find(&displays, chosen)?;
        let display = &displays[display];

        Ok(Film {
            display: display.identity.number,
            extent: display.picture.dimensions(),
            crop,
            pointer,
            compositor: RefCell::new(self.compositor),
        })
    }

    /// What the compositor calls its displays, in its order.
    fn names(&self) -> Vec<Option<&str>> {
        self.compositor
            .outputs()
            .iter()
            .map(|output| output.name.as_deref())
            .collect()
    }

    /// Take one picture after the other, each with the number of its display.
    fn expose(&mut self) -> Result<Vec<(usize, RgbaImage)>> {
        let mut pictures = Vec::new();
        let mut refusal = None;

        for number in 0..self.compositor.outputs().len() {
            match self.compositor.capture(number, Pointer::Hidden) {
                Ok(picture) => pictures.push((number, picture)),
                // A display that is switched off is no reason to give up the others.
                Err(error) if error.is::<Refused>() => refusal = Some(error),
                Err(error) => return Err(error),
            }
        }

        match refusal {
            Some(refusal) if pictures.is_empty() => Err(refusal),
            _ => Ok(pictures),
        }
    }
}

/// A region whose picture is taken again and again.
#[derive(Debug)]
pub(super) struct Film {
    /// The connection stays open between the pictures.
    compositor: RefCell<Compositor>,
    /// Its number at the compositor.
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

        anyhow::ensure!(picture.dimensions() == self.extent, CHANGED);

        Ok(cut(&picture, self.crop))
    }
}

/// The display on which a region was chosen, and its place in the picture.
///
/// The place alone does not tell. It moves when a display before this one gets another size.
fn find(displays: &[Display], chosen: &ChosenRegion) -> Result<(usize, CropBounds)> {
    let wanted = chosen.wayland.as_ref().context(DISPLAYS_CHANGED)?;
    let (index, display) = displays
        .iter()
        .enumerate()
        .find(|(_, display)| {
            wanted.is_same_display(&display.identity) && chosen.is_on(display.bounds)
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

/// The number of the main display at the compositor. Without a main one, it is the first.
fn main_number(names: &[Option<&str>], main: Option<&str>) -> usize {
    names
        .iter()
        .position(|name| main.is_some() && *name == main)
        .unwrap_or_default()
}

/// Where the X server sees the main display of the compositor.
///
/// The two can list their displays in another order, so only a name tells which one is meant.
fn seen_by_x(names: &[Option<&str>], displays: &[XDisplay]) -> Option<DesktopBounds> {
    // Old X servers have names of their own, but a single display leaves no doubt.
    if let ([_], [only]) = (names, displays) {
        return Some(only.bounds);
    }

    let main = displays.iter().find(|display| display.is_main);
    let main = main_number(names, main.map(|display| display.name.as_str()));
    let name = names.get(main).copied()??;

    displays
        .iter()
        .find(|display| display.name == name)
        .map(|display| display.bounds)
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
mod tests;
