//! A region of a display while it is recorded.

use std::{
    fmt, mem, slice,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use image::RgbaImage;
use windows::{
    Win32::Graphics::{
        Direct3D11::{
            D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
            D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext,
            ID3D11Multithread, ID3D11Texture2D,
        },
        Dxgi::Common::{
            DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
            DXGI_SAMPLE_DESC,
        },
    },
    core::Interface as _,
};
use windows_capture::{
    capture::{Context, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
};

use super::{Capture, FRAME_TIMEOUT, Screen};
use crate::capture::{CropBounds, Lines, Pointer, frozen::red_first, scrgb::Iris};

/// The newest picture of the region, on its way from the capture to the recording.
///
/// Windows only sends a picture when something on the display changes.
/// So the last one is right until another comes, and it must not get lost.
struct Reel {
    newest: Mutex<Newest>,
    changed: Condvar,
}

struct Newest {
    texture: ID3D11Texture2D,
    is_unread: bool,
    /// Why there will be no more pictures.
    failure: Option<&'static str>,
}

impl Reel {
    fn lock(&self) -> MutexGuard<'_, Newest> {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, reason: &'static str) {
        self.lock().failure = Some(reason);
        self.changed.notify_all();
    }

    /// Exchange a texture that was read for the newest picture, if there is another one.
    fn exchange(&self, read: &mut ID3D11Texture2D, patience: Duration) -> Result<bool> {
        let (mut newest, _) = self
            .changed
            .wait_timeout_while(self.lock(), patience, |newest| {
                !newest.is_unread && newest.failure.is_none()
            })
            .unwrap_or_else(PoisonError::into_inner);

        if let Some(reason) = newest.failure {
            bail!(reason);
        }

        if newest.is_unread {
            mem::swap(&mut newest.texture, read);
        }

        Ok(mem::take(&mut newest.is_unread))
    }
}

/// What the capture has to know, and whom it tells that it has begun.
struct Plan {
    region: CropBounds,
    format: DXGI_FORMAT,
    ready: mpsc::Sender<Reader>,
}

/// Copies the region out of every picture of the display.
struct Projector {
    region: CropBounds,
    context: ID3D11DeviceContext,
    reel: Arc<Reel>,
}

impl Projector {
    /// Make the way from a capture to a recording. The other end is for the recording.
    fn connect(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        region: CropBounds,
        format: DXGI_FORMAT,
    ) -> Result<(Self, Reader)> {
        share_between_threads(&context)?;

        let reel = Arc::new(Reel {
            newest: Mutex::new(Newest {
                texture: readable_texture(&device, region, format)?,
                is_unread: false,
                failure: None,
            }),
            changed: Condvar::new(),
        });
        let reader = Reader {
            region,
            texture: readable_texture(&device, region, format)?,
            device,
            context: context.clone(),
            reel: Arc::clone(&reel),
        };
        let projector = Self {
            region,
            context,
            reel,
        };

        Ok((projector, reader))
    }

    /// Replace the newest picture, also if nobody has read it.
    fn project(&self, picture: &ID3D11Texture2D) {
        let mut newest = self.reel.lock();

        copy_region(&self.context, picture, self.region, &newest.texture);
        newest.is_unread = true;
        drop(newest);
        self.reel.changed.notify_all();
    }
}

impl GraphicsCaptureApiHandler for Projector {
    type Flags = Plan;
    type Error = anyhow::Error;

    fn new(context: Context<Self::Flags>) -> Result<Self> {
        let Context {
            flags:
                Plan {
                    region,
                    format,
                    ready,
                },
            device,
            device_context,
        } = context;
        let (projector, reader) = Self::connect(device, device_context, region, format)?;

        // The recording waits for this, unless it has given up.
        let _ = ready.send(reader);

        Ok(projector)
    }

    // Windows calls this from a handler of its own, which a panic must not cross.
    // The graphics chip copies, so nobody waits for the bytes here.
    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        control: InternalCaptureControl,
    ) -> Result<()> {
        let CropBounds {
            x,
            y,
            width,
            height,
        } = self.region;

        if x.saturating_add(width) > frame.width() || y.saturating_add(height) > frame.height() {
            self.reel.fail("the display has another size now");
            control.stop();

            return Ok(());
        }

        self.project(frame.as_raw_texture());

        Ok(())
    }

    fn on_closed(&mut self) -> Result<()> {
        self.reel.fail("the display was disconnected");

        Ok(())
    }
}

/// The end of the capture that the recording holds.
struct Reader {
    region: CropBounds,
    /// The picture that was read last. It is not the one that the capture writes into.
    texture: ID3D11Texture2D,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    reel: Arc<Reel>,
}

impl Reader {
    /// Look at the bytes of the picture that was read last.
    #[expect(unsafe_code, reason = "Direct3D lends its memory")]
    fn look<T>(&self, bytes_per_pixel: usize, see: impl FnOnce(Lines<'_>) -> T) -> Result<T> {
        let mut memory = D3D11_MAPPED_SUBRESOURCE::default();
        let CropBounds { width, height, .. } = self.region;

        // SAFETY: The texture was made for this, and nothing else has mapped it.
        unsafe {
            self.context
                .Map(&self.texture, 0, D3D11_MAP_READ, 0, Some(&raw mut memory))
        }
        .context("the graphics driver did not hand over the picture")?;

        let stride = memory.RowPitch as usize;
        let length = stride * (height as usize - 1) + width as usize * bytes_per_pixel;
        // SAFETY: The texture has so many lines at this distance, and they stay until `Unmap`.
        let bytes = unsafe { slice::from_raw_parts(memory.pData.cast::<u8>(), length) };
        let seen = see(Lines {
            width,
            height,
            bytes,
            stride,
        });

        // SAFETY: It was mapped above, and what was seen cannot borrow from it.
        unsafe { self.context.Unmap(&self.texture, 0) };

        Ok(seen)
    }

    /// Notice that no more pictures can come, because the driver was restarted or replaced.
    #[expect(unsafe_code, reason = "Direct3D is a COM interface")]
    fn ensure_device(&self) -> Result<()> {
        // SAFETY: The call takes nothing and returns a number.
        unsafe { self.device.GetDeviceRemovedReason() }.context("the graphics driver was restarted")
    }
}

/// How the numbers of the display become a picture.
enum Drawing {
    Ordinary,
    Light(Iris),
}

/// One open capture of a region, from which every frame of a recording is taken.
pub(in crate::capture) struct Film {
    reader: Reader,
    drawing: Drawing,
    now: fn() -> Instant,
    /// When the last picture was drawn. Nothing before the first one.
    drawn: Option<Instant>,
    /// What an error begins with. It names the display.
    failure: String,
    capture: Capture<Projector>,
}

impl Film {
    /// Begin to capture a region of a display, given in pixels of the display.
    ///
    /// `now` tells how much time lies between the pictures.
    pub(in crate::capture) fn open(
        device: &str,
        region: CropBounds,
        pointer: Pointer,
        now: fn() -> Instant,
    ) -> Result<Self> {
        ensure!(region.width > 0 && region.height > 0, "the region is empty");

        let screen = Screen::find([device])?
            .pop()
            .context("the display was disconnected")?;
        let failure = screen.failure();
        let (ready, reader) = mpsc::channel();
        let (drawing, format) = match screen.range {
            Some(range) => (
                Drawing::Light(Iris::new(range)),
                DXGI_FORMAT_R16G16B16A16_FLOAT,
            ),

            None => (Drawing::Ordinary, DXGI_FORMAT_B8G8R8A8_UNORM),
        };
        let plan = Plan {
            region,
            format,
            ready,
        };
        let capture = Capture::start(&screen, pointer, plan).with_context(|| failure.clone())?;
        let reader = reader.recv().with_context(|| failure.clone())?;

        Ok(Self {
            reader,
            drawing,
            now,
            drawn: None,
            failure,
            capture,
        })
    }

    /// Draw the newest picture. Nothing comes back if it would be the last one again.
    pub(in crate::capture) fn capture(&mut self) -> Result<Option<RgbaImage>> {
        self.next().with_context(|| self.failure.clone())
    }

    fn next(&mut self) -> Result<Option<RgbaImage>> {
        let patience = if self.drawn.is_none() {
            FRAME_TIMEOUT
        } else {
            Duration::ZERO
        };
        let Reader { reel, texture, .. } = &mut self.reader;
        let is_new = reel.exchange(texture, patience)?;

        if !is_new {
            ensure!(!self.capture.is_over(), "Windows ended the capture");
            self.reader.ensure_device()?;
            ensure!(self.drawn.is_some(), "the display sent no picture in time");
        }

        let is_settled = match &self.drawing {
            Drawing::Ordinary => true,
            Drawing::Light(iris) => iris.is_settled(),
        };

        if !is_new && is_settled {
            return Ok(None);
        }

        let now = (self.now)();
        let passed = self
            .drawn
            .replace(now)
            .map_or(Duration::ZERO, |drawn| now.saturating_duration_since(drawn));

        match &mut self.drawing {
            Drawing::Ordinary => self.reader.look(4, red_first)?,
            Drawing::Light(iris) => self.reader.look(8, |light| Ok(iris.draw(light, passed)))?,
        }
        .map(Some)
    }
}

impl fmt::Debug for Film {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Film")
            .field("region", &self.reader.region)
            .finish_non_exhaustive()
    }
}

/// Let the capture copy while the recording reads. Direct3D allows only one of them otherwise.
#[expect(unsafe_code, reason = "Direct3D is a COM interface")]
fn share_between_threads(context: &ID3D11DeviceContext) -> Result<()> {
    let threads = context
        .cast::<ID3D11Multithread>()
        .context("the graphics driver has no protection for threads")?;

    // SAFETY: The call takes and returns plain numbers. The answer is what was set before.
    let _ = unsafe { threads.SetMultithreadProtected(true) };

    Ok(())
}

/// A texture of the size of a region that a program can read.
#[expect(unsafe_code, reason = "Direct3D is a COM interface")]
fn readable_texture(
    device: &ID3D11Device,
    region: CropBounds,
    format: DXGI_FORMAT,
) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: region.width,
        Height: region.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0.cast_unsigned(),
        MiscFlags: 0,
    };
    let mut texture = None;

    // SAFETY: Both structures belong to this function and outlive the call.
    unsafe { device.CreateTexture2D(&raw const description, None, Some(&raw mut texture)) }
        .context("the graphics driver has no memory for the recording")?;

    texture.context("the graphics driver made no texture")
}

/// Copy a region that lies inside of a picture. The graphics chip does it later.
#[expect(unsafe_code, reason = "Direct3D is a COM interface")]
fn copy_region(
    context: &ID3D11DeviceContext,
    picture: &ID3D11Texture2D,
    region: CropBounds,
    copy: &ID3D11Texture2D,
) {
    let part = D3D11_BOX {
        left: region.x,
        top: region.y,
        front: 0,
        right: region.x + region.width,
        bottom: region.y + region.height,
        back: 1,
    };

    // SAFETY: Both textures belong to the device of the context and have the same format.
    // Direct3D keeps them for as long as it copies.
    unsafe { context.CopySubresourceRegion(copy, 0, 0, 0, 0, picture, 0, Some(&raw const part)) };
}

#[cfg(test)]
mod tests;
