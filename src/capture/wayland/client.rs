//! What a Wayland compositor says about its displays.
//!
//! Compositors built on wlroots and a few others also copy a display into shared memory.
//! That is the protocol `wlr-screencopy`.
//! GNOME and KDE do not have it, they have a desktop portal for that.

use std::{fs::File, os::unix::fs::FileExt as _};

use anyhow::{Context as _, Result};
use image::{RgbaImage, imageops};
use num_traits::ToPrimitive as _;
use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy as _, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{self, Transform, WlOutput},
        wl_registry::{self, WlRegistry},
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, Flags, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

use super::{DesktopBounds, Pointer};

/// Since this version, a frame says when it has offered all kinds of memory.
const COMPLETE_OFFERS: u32 = 3;

/// A connection of its own, next to the one of the interface.
#[derive(Debug)]
pub(super) struct Compositor {
    queue: EventQueue<Events>,
    outputs: Vec<Output>,
    camera: Option<Camera>,
}

/// What every picture of a display needs.
///
/// Compositors keep such an object for as long as the connection lasts, whatever a program does.
/// A recording takes many pictures, so all of them share these.
#[derive(Debug)]
struct Camera {
    manager: ZwlrScreencopyManagerV1,
    memory: WlShm,
}

/// A display as the compositor describes it.
#[derive(Clone, Debug)]
pub(super) struct Output {
    /// Its connector. Old compositors do not tell it, and their order of displays can change.
    pub name: Option<String>,
    /// Where it is on the desktop, in units of the compositor. They are no pixels.
    pub place: DesktopBounds,
    /// Width and height of a picture of it, upright.
    pub pixels: (u32, u32),
    transform: Transform,
    handle: WlOutput,
}

#[derive(Debug, Default)]
struct Events {
    outputs: Vec<Described>,
    frame: Frame,
}

/// What was heard about a display until now.
#[derive(Debug, Default)]
struct Described {
    name: Option<String>,
    origin: (i32, i32),
    /// The size in pixels, before the display is turned.
    mode: (i32, i32),
    scale: i32,
    transform: Option<Transform>,
    logical_origin: Option<(i32, i32)>,
    logical_size: Option<(i32, i32)>,
}

#[derive(Debug, Default)]
struct Frame {
    offers: Vec<Offer>,
    has_all_offers: bool,
    is_upside_down: bool,
    outcome: Option<bool>,
}

/// Memory that the compositor can write a picture into.
#[derive(Clone, Copy, Debug)]
struct Offer {
    format: Format,
    width: u32,
    height: u32,
    /// Bytes from one line to the next.
    stride: u32,
}

impl Compositor {
    pub(super) fn connect() -> Option<Self> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<Events>(&connection).ok()?;
        let outputs = describe_outputs(&globals, &mut queue).ok()?;
        let camera = Camera::find(&globals, &queue.handle());

        Some(Self {
            queue,
            outputs,
            camera,
        })
    }

    pub(super) fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// Whether [`Self::capture`] works here.
    pub(super) const fn gives_pictures(&self) -> bool {
        self.camera.is_some()
    }

    /// Take a picture of a display, upright and with all of its pixels.
    pub(super) fn capture(&mut self, index: usize, pointer: Pointer) -> Result<RgbaImage> {
        let output = self.outputs.get(index).context("the display is gone")?;
        let Camera { manager, memory } = self
            .camera
            .as_ref()
            .context("the compositor gives no pictures")?;
        let handle = self.queue.handle();
        let mut events = Events::default();
        let overlay = i32::from(pointer == Pointer::Shown);
        let request = manager.capture_output(overlay, &output.handle, &handle, ());

        while !events.frame.is_offered(manager.version()) && events.frame.outcome.is_none() {
            self.queue.blocking_dispatch(&mut events)?;
        }

        let offer = events
            .frame
            .offers
            .iter()
            .copied()
            .find(|offer| channels(offer.format).is_some())
            .context("the compositor uses an unknown pixel format")?;
        let file = File::from(memfd_create("sharer-capture", MemfdFlags::CLOEXEC)?);
        let length = offer.stride.checked_mul(offer.height);
        let length = length.context("the display is too large")?;
        let pool_length = length.to_i32().context("the display is too large")?;

        file.set_len(length.into())?;

        let pool = memory.create_pool(std::os::fd::AsFd::as_fd(&file), pool_length, &handle, ());
        let side = |length: u32| length.to_i32().context("the display is too large");
        let buffer = pool.create_buffer(
            0,
            side(offer.width)?,
            side(offer.height)?,
            side(offer.stride)?,
            offer.format,
            &handle,
            (),
        );

        request.copy(&buffer);

        while events.frame.outcome.is_none() {
            self.queue.blocking_dispatch(&mut events)?;
        }

        let mut bytes = vec![0; length.to_usize().context("the display is too large")?];

        buffer.destroy();
        pool.destroy();
        request.destroy();
        anyhow::ensure!(
            events.frame.outcome == Some(true),
            "the compositor refused the picture"
        );
        file.read_exact_at(&mut bytes, 0)?;

        let picture = picture(&bytes, offer).context("the compositor sent an odd picture")?;
        let picture = if events.frame.is_upside_down {
            imageops::flip_vertical(&picture)
        } else {
            picture
        };

        Ok(upright(picture, output.transform))
    }
}

impl Camera {
    fn find(globals: &GlobalList, handle: &QueueHandle<Events>) -> Option<Self> {
        Some(Self {
            manager: globals.bind(handle, 1..=COMPLETE_OFFERS, ()).ok()?,
            memory: globals.bind(handle, 1..=1, ()).ok()?,
        })
    }
}

impl Frame {
    /// Whether the compositor has nothing more to say before it copies.
    const fn is_offered(&self, version: u32) -> bool {
        self.has_all_offers || (version < COMPLETE_OFFERS && !self.offers.is_empty())
    }
}

impl Described {
    /// The size in pixels, as somebody sees it who sits in front of the display.
    const fn upright(&self) -> (i32, i32) {
        let is_on_its_side = matches!(
            self.transform,
            Some(Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270)
        );

        if is_on_its_side {
            (self.mode.1, self.mode.0)
        } else {
            self.mode
        }
    }

    fn pixels(&self) -> (u32, u32) {
        let (width, height) = self.upright();

        (
            width.to_u32().unwrap_or_default(),
            height.to_u32().unwrap_or_default(),
        )
    }

    /// Where the display is. Without `xdg-output`, its pixels and its scale tell.
    fn place(&self) -> DesktopBounds {
        let (x, y) = self.logical_origin.unwrap_or(self.origin);
        let scale = self.scale.max(1);
        let (width, height) = self.upright();
        let (width, height) = self.logical_size.unwrap_or((width / scale, height / scale));

        DesktopBounds {
            x,
            y,
            width: width.to_u32().unwrap_or(1).max(1),
            height: height.to_u32().unwrap_or(1).max(1),
        }
    }
}

fn describe_outputs(globals: &GlobalList, queue: &mut EventQueue<Events>) -> Result<Vec<Output>> {
    /// Since this version, a display has a name.
    const NAMED: u32 = 4;

    let handle = queue.handle();
    let handles = globals
        .contents()
        .clone_list()
        .into_iter()
        .filter(|global| global.interface == WlOutput::interface().name)
        .enumerate()
        .map(|(index, global)| {
            globals.registry().bind::<WlOutput, _, _>(
                global.name,
                global.version.min(NAMED),
                &handle,
                index,
            )
        })
        .collect::<Vec<_>>();
    let mut events = Events {
        outputs: handles.iter().map(|_| Described::default()).collect(),
        ..Events::default()
    };

    if let Ok(manager) = globals.bind::<ZxdgOutputManagerV1, _, _>(&handle, 1..=3, ()) {
        for (index, output) in handles.iter().enumerate() {
            manager.get_xdg_output(output, &handle, index);
        }
    }

    queue.roundtrip(&mut events)?;

    Ok(handles
        .into_iter()
        .zip(events.outputs)
        .map(|(handle, output)| Output {
            place: output.place(),
            pixels: output.pixels(),
            transform: output.transform.unwrap_or(Transform::Normal),
            name: output.name,
            handle,
        })
        .collect())
}

/// The places of the red, green, and blue byte of a pixel, and its length.
///
/// The names of Wayland begin with the highest byte, but the lowest one comes first in memory.
const fn channels(format: Format) -> Option<([usize; 3], usize)> {
    match format {
        Format::Argb8888 | Format::Xrgb8888 => Some(([2, 1, 0], 4)),

        Format::Abgr8888 | Format::Xbgr8888 => Some(([0, 1, 2], 4)),

        Format::Rgb888 => Some(([2, 1, 0], 3)),

        Format::Bgr888 => Some(([0, 1, 2], 3)),

        // Ten bits for each color. They are handled in `wide_color`.
        Format::Argb2101010 | Format::Xrgb2101010 | Format::Abgr2101010 | Format::Xbgr2101010 => {
            Some(([0, 0, 0], 4))
        }

        _ => None,
    }
}

/// Shorten a color of ten bits for each part to eight.
fn wide_color(format: Format, pixel: [u8; 4]) -> Option<[u8; 3]> {
    let bits = u32::from_le_bytes(pixel);
    let part = |lowest: u32| (bits >> (lowest + 2)).to_le_bytes()[0];

    match format {
        Format::Argb2101010 | Format::Xrgb2101010 => Some([part(20), part(10), part(0)]),
        Format::Abgr2101010 | Format::Xbgr2101010 => Some([part(0), part(10), part(20)]),
        _ => None,
    }
}

fn picture(bytes: &[u8], offer: Offer) -> Option<RgbaImage> {
    let (places, size) = channels(offer.format)?;
    let line = offer.width.to_usize()?.checked_mul(size)?;
    let mut pixels = Vec::with_capacity(offer.width.to_usize()? * offer.height.to_usize()? * 4);

    for row in bytes.chunks_exact(offer.stride.to_usize()?) {
        for pixel in row.get(..line)?.chunks_exact(size) {
            let color = <[u8; 4]>::try_from(pixel)
                .ok()
                .and_then(|pixel| wide_color(offer.format, pixel))
                .unwrap_or_else(|| places.map(|place| pixel[place]));

            // The desktop has nothing behind it, whatever the fourth byte says.
            pixels.extend([color[0], color[1], color[2], u8::MAX]);
        }
    }

    RgbaImage::from_raw(offer.width, offer.height, pixels)
}

/// Turn a picture the way the display is turned.
fn upright(picture: RgbaImage, transform: Transform) -> RgbaImage {
    let is_mirrored = matches!(
        transform,
        Transform::Flipped | Transform::Flipped90 | Transform::Flipped180 | Transform::Flipped270
    );
    let picture = if is_mirrored {
        imageops::flip_horizontal(&picture)
    } else {
        picture
    };

    match transform {
        Transform::_90 | Transform::Flipped90 => imageops::rotate90(&picture),
        Transform::_180 | Transform::Flipped180 => imageops::rotate180(&picture),
        Transform::_270 | Transform::Flipped270 => imageops::rotate270(&picture),
        _ => picture,
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, usize> for Events {
    fn event(
        events: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = events.outputs.get_mut(*index) else {
            return;
        };

        match event {
            wl_output::Event::Name { name } => output.name = Some(name),

            wl_output::Event::Scale { factor } => output.scale = factor,

            wl_output::Event::Geometry {
                x, y, transform, ..
            } => {
                output.origin = (x, y);
                output.transform = transform.into_result().ok();
            }

            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => output.mode = (width, height),

            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, usize> for Events {
    fn event(
        events: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = events.outputs.get_mut(*index) else {
            return;
        };

        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => output.logical_origin = Some((x, y)),

            zxdg_output_v1::Event::LogicalSize { width, height } => {
                output.logical_size = Some((width, height));
            }

            zxdg_output_v1::Event::Name { name } => {
                output.name.get_or_insert(name);
            }

            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let frame = &mut events.frame;

        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => frame.offers.push(Offer {
                format,
                width,
                height,
                stride,
            }),

            zwlr_screencopy_frame_v1::Event::Flags {
                flags: WEnum::Value(flags),
            } => frame.is_upside_down = flags.contains(Flags::YInvert),

            zwlr_screencopy_frame_v1::Event::BufferDone => frame.has_all_offers = true,

            zwlr_screencopy_frame_v1::Event::Ready { .. } => frame.outcome = Some(true),

            zwlr_screencopy_frame_v1::Event::Failed => frame.outcome = Some(false),

            _ => {}
        }
    }
}

delegate_noop!(Events: ignore WlShm);
delegate_noop!(Events: ignore WlShmPool);
delegate_noop!(Events: ignore WlBuffer);
delegate_noop!(Events: ignore ZxdgOutputManagerV1);
delegate_noop!(Events: ignore ZwlrScreencopyManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(format: Format, width: u32, height: u32, stride: u32) -> Offer {
        Offer {
            format,
            width,
            height,
            stride,
        }
    }

    #[test]
    fn every_format_gives_the_same_color() {
        let orange = [250, 130, 10, 255];
        let wide = |red: u32, blue: u32| {
            let color = (250_u32 * 4) << red | (130_u32 * 4) << 10 | (10_u32 * 4) << blue;

            color.to_le_bytes().to_vec()
        };
        let cases = [
            (Format::Xrgb8888, vec![10, 130, 250, 0]),
            (Format::Argb8888, vec![10, 130, 250, 7]),
            (Format::Xbgr8888, vec![250, 130, 10, 0]),
            (Format::Rgb888, vec![10, 130, 250]),
            (Format::Bgr888, vec![250, 130, 10]),
            (Format::Xrgb2101010, wide(20, 0)),
            (Format::Abgr2101010, wide(0, 20)),
        ];

        for (format, bytes) in cases {
            let stride = u32::try_from(bytes.len()).unwrap();
            let picture = picture(&bytes, offer(format, 1, 1, stride)).unwrap();

            assert_eq!(picture.get_pixel(0, 0).0, orange, "{format:?}");
        }
    }

    #[test]
    fn unused_bytes_at_the_end_of_a_line_are_left_out() {
        let bytes = [1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0, 9, 9, 9, 9];
        let picture = picture(&bytes, offer(Format::Xbgr8888, 1, 2, 8)).unwrap();

        assert_eq!(picture.into_raw(), [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn a_display_without_a_layout_is_as_large_as_its_scale_says() {
        let output = Described {
            origin: (1920, 0),
            mode: (3840, 2160),
            scale: 2,
            transform: Some(Transform::_90),
            ..Described::default()
        };
        let place = output.place();

        assert_eq!((place.x, place.y), (1920, 0));
        assert_eq!((place.width, place.height), (1080, 1920));
        assert_eq!(output.pixels(), (2160, 3840));
    }
}
