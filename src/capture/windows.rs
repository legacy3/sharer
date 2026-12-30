//! Pictures of the displays, through Windows.Graphics.Capture.

use std::{fmt::Display, panic::resume_unwind, sync::mpsc, thread, time::Duration};

use anyhow::{Context as _, Result, anyhow};
use image::RgbaImage;
use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiError, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl},
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
};

use super::{
    CaptureColorMode, FrozenLight, Lines, Pointer, RegionPixels,
    frozen::red_first,
    not_captured,
    scrgb::{HalfFloats, Range},
};
use crate::upload::UploadPayload;

mod displays;
mod film;

pub(super) use film::Film;

const FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// A display, and whether it shows HDR.
struct Screen {
    monitor: Monitor,
    /// How bright an HDR display is. Nothing for all others.
    range: Option<Range>,
}

impl Screen {
    /// Find displays by the names that Windows gives them.
    fn find<'a>(devices: impl IntoIterator<Item = &'a str>) -> Result<Vec<Self>> {
        let monitors = Monitor::enumerate()
            .map_err(flat)
            .context("Windows did not list the displays")?;
        let high_range = displays::high_range();

        devices
            .into_iter()
            .map(|device| {
                let monitor = monitors
                    .iter()
                    .copied()
                    .find(|monitor| monitor.device_name().is_ok_and(|name| name == device))
                    .context("the display was disconnected")
                    .with_context(|| not_captured(None))?;
                let range = high_range
                    .iter()
                    .find(|display| display.device == device)
                    .map(|display| display.range);

                Ok(Self { monitor, range })
            })
            .collect()
    }

    /// The numbers that Windows has to deliver for this display.
    const fn colors(&self) -> ColorFormat {
        if self.range.is_some() {
            ColorFormat::Rgba16F
        } else {
            ColorFormat::Bgra8
        }
    }

    /// What an error about this display begins with.
    fn failure(&self) -> String {
        not_captured(self.monitor.name().ok())
    }
}

/// A capture that Windows runs on a thread of its own. It ends with this.
///
/// Every capture has a new graphics device.
/// One that was kept would be of no use any more after an update of its driver.
/// `windows-capture` asks for a hardware device, with Direct3D feature level 11.0 or newer.
struct Capture<H>(Option<CaptureControl<H, anyhow::Error>>)
where
    H: GraphicsCaptureApiHandler + Send + 'static;

impl<H> Capture<H>
where
    H: GraphicsCaptureApiHandler<Error = anyhow::Error, Flags: Send> + Send + 'static,
{
    fn start(screen: &Screen, pointer: Pointer, flags: H::Flags) -> Result<Self> {
        let settings = Settings::new(
            screen.monitor,
            supported_pointer(pointer),
            supported_border(),
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            screen.colors(),
            flags,
        );
        let control = H::start_free_threaded(settings).map_err(refusal)?;

        Ok(Self(Some(control)))
    }

    /// Whether Windows ended the capture.
    fn is_over(&self) -> bool {
        self.0.as_ref().is_none_or(CaptureControl::is_finished)
    }
}

impl<H> Drop for Capture<H>
where
    H: GraphicsCaptureApiHandler + Send + 'static,
{
    fn drop(&mut self) {
        // What it says in the end no longer matters.
        let _ = self.0.take().map(CaptureControl::stop);
    }
}

/// The library repeats the cause in its texts, and `anyhow` would add it once more.
fn flat(error: impl Display) -> anyhow::Error {
    anyhow!("{error}")
}

/// Why Windows did not begin to capture.
///
/// Windows still lists a display after somebody left a remote session, but it cannot be captured.
fn refusal(error: GraphicsCaptureApiError<anyhow::Error>) -> anyhow::Error {
    match error {
        GraphicsCaptureApiError::ItemConvertFailed => {
            anyhow!("Windows has no display to capture right now")
        }

        other => flat(other),
    }
}

// The first versions of Windows 10 cannot leave out the pointer, and none can leave out the border.
// A capture that asks for something that Windows does not know does not start at all.
fn supported_pointer(wanted: Pointer) -> CursorCaptureSettings {
    let is_known = GraphicsCaptureApi::is_cursor_settings_supported().unwrap_or(false);

    match wanted {
        _ if !is_known => CursorCaptureSettings::Default,
        Pointer::Shown => CursorCaptureSettings::WithCursor,
        Pointer::Hidden => CursorCaptureSettings::WithoutCursor,
    }
}

/// Windows 11 can draw the border nevertheless.
///
/// Leaving it out needs a permission that nobody asks for here.
/// Microsoft ties that permission to the manifest of a package.
/// Another program that captures the same display can also demand the border.
fn supported_border() -> DrawBorderSettings {
    if GraphicsCaptureApi::is_border_settings_supported().unwrap_or(false) {
        DrawBorderSettings::WithoutBorder
    } else {
        DrawBorderSettings::Default
    }
}

/// The bytes of a whole display, without gaps between the lines.
struct Pixels {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

impl Pixels {
    fn copy(frame: &mut Frame) -> Result<Self> {
        let (width, height) = (frame.width(), frame.height());
        let mut buffer = frame.buffer().map_err(flat)?;
        let mut packed = Vec::new();
        let bytes = if buffer.has_padding() {
            let _ = buffer.as_nopadding_buffer(&mut packed);

            packed
        } else {
            buffer.as_raw_buffer().to_vec()
        };

        Ok(Self {
            width,
            height,
            bytes,
        })
    }

    fn into_light(self) -> Result<HalfFloats> {
        HalfFloats::new(self.width, self.height, self.bytes)
    }

    fn into_picture(self) -> Result<RgbaImage> {
        red_first(Lines {
            width: self.width,
            height: self.height,
            bytes: &self.bytes,
            stride: self.width as usize * 4,
        })
    }
}

/// Takes the first picture of a display and ends the capture.
struct Shutter {
    taken: mpsc::Sender<Result<Pixels>>,
}

impl GraphicsCaptureApiHandler for Shutter {
    type Flags = mpsc::Sender<Result<Pixels>>;
    type Error = anyhow::Error;

    fn new(context: Context<Self::Flags>) -> Result<Self> {
        Ok(Self {
            taken: context.flags,
        })
    }

    // Windows calls this from a handler of its own, which a panic must not cross.
    // So it only copies, and everything else happens on the thread that waits.
    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        control: InternalCaptureControl,
    ) -> Result<()> {
        control.stop();

        // Nobody waits any more if the display needed too long.
        let _ = self.taken.send(Pixels::copy(frame));

        Ok(())
    }

    fn on_closed(&mut self) -> Result<()> {
        let _ = self
            .taken
            .send(Err(anyhow!("the display was disconnected")));

        Ok(())
    }
}

/// A display whose picture is on its way.
pub(super) struct Exposure {
    range: Option<Range>,
    taken: mpsc::Receiver<Result<Pixels>>,
    /// What an error begins with. It names the display.
    failure: String,
    _capture: Capture<Shutter>,
}

impl Exposure {
    /// Wait for the picture. The light of an HDR display comes with it if a file can need it.
    pub(super) fn develop(self) -> Result<(RgbaImage, Option<FrozenLight>)> {
        let (pixels, range) = self.finish()?;

        match range {
            Some(range) => Ok(FrozenLight::split(pixels.into_light()?, range)),
            None => Ok((pixels.into_picture()?, None)),
        }
    }

    fn start(screen: &Screen, pointer: Pointer) -> Result<Self> {
        let failure = screen.failure();
        let (sender, taken) = mpsc::channel();
        let capture = Capture::start(screen, pointer, sender).with_context(|| failure.clone())?;

        Ok(Self {
            range: screen.range,
            taken,
            failure,
            _capture: capture,
        })
    }

    fn finish(self) -> Result<(Pixels, Option<Range>)> {
        let pixels = match self.taken.recv_timeout(FRAME_TIMEOUT) {
            Ok(taken) => taken,
            Err(_) => Err(anyhow!("the display sent no picture in time")),
        };

        Ok((pixels.with_context(|| self.failure)?, self.range))
    }
}

/// Start to capture displays, without the pointer.
///
/// All of them start at the same time, so that their pictures show the same moment.
pub(super) fn expose(devices: &[String]) -> Result<Vec<Exposure>> {
    let screens = Screen::find(devices.iter().map(String::as_str))?;

    thread::scope(|scope| {
        let starts = screens
            .into_iter()
            .map(|screen| scope.spawn(move || Exposure::start(&screen, Pointer::Hidden)))
            .collect::<Vec<_>>();

        starts
            .into_iter()
            .map(|start| start.join().unwrap_or_else(|panic| resume_unwind(panic)))
            .collect()
    })
}

/// Where the pointer is, in pixels of the desktop.
#[expect(unsafe_code, reason = "Windows writes into memory of the caller")]
pub(super) fn pointer() -> Option<(i32, i32)> {
    let mut place = POINT::default();

    // SAFETY: Windows only writes into this place, which lives longer than the call.
    unsafe { GetCursorPos(&raw mut place) }.ok()?;

    Some((place.x, place.y))
}

/// Capture a whole display, with the pointer.
pub(super) fn capture_display(
    device: &str,
    color_mode: CaptureColorMode,
) -> Result<(UploadPayload, Option<String>)> {
    let screen = Screen::find([device])?
        .pop()
        .context("the display was disconnected")?;
    let (pixels, range) = Exposure::start(&screen, Pointer::Shown)?.finish()?;
    let pixels = match range {
        Some(range) => RegionPixels::develop(pixels.into_light()?, range, color_mode),
        None => RegionPixels::plain(pixels.into_picture()?),
    };

    pixels.encode("screenshot")
}

#[cfg(test)]
mod tests;
