//! ScreenCaptureKit-backed capture for macOS.

use std::{
    fmt,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use core_graphics::{
    event::CGEvent,
    event_source::{CGEventSource, CGEventSourceStateID},
    window::{
        create_window_list, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
        kCGWindowListOptionOnScreenOnly,
    },
};
use image::RgbaImage;
use num_traits::ToPrimitive as _;
use objc2_core_graphics::kCGColorSpaceSRGB;
use screencapturekit::{
    cm::SCFrameStatus,
    prelude::*,
    screenshot_manager::{CGImage, CGImageExt, SCScreenshotManager},
    shareable_content::SCShareableContentInfo,
    stream::configuration::SCCaptureResolutionType,
};

use super::{
    CaptureColorMode, CapturedScreen, ChosenRegion, DISPLAYS_CHANGED, DesktopBounds, Pointer,
    ScreenInUse, WindowRegion, bounded_selector_preview, encode_sdr_png, intersect_bounds,
    recording_frame_bytes, resize_rgba,
};
use crate::config::{CaptureResolution, ResizeQuality};
use crate::upload::UploadPayload;

const FRAME_TIMEOUT: Duration = Duration::from_secs(5);

struct PreparedDisplay {
    filter: SCContentFilter,
    desktop_bounds: DesktopBounds,
    pixel_size: (u32, u32),
    window_regions: Vec<WindowRegion>,
}

#[derive(Default)]
struct FrameState {
    frame: Option<CMSampleBuffer>,
    error: Option<String>,
}

#[derive(Default)]
struct FrameMailbox {
    state: Mutex<FrameState>,
    ready: Condvar,
}

impl FrameMailbox {
    fn replace_frame(&self, frame: CMSampleBuffer) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        state.frame = Some(frame);
        self.ready.notify_one();
    }

    fn set_error(&self, error: String) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        state.error = Some(error);
        self.ready.notify_all();
    }

    fn next_frame(&self) -> Result<CMSampleBuffer> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (state, timed_out) = self
            .ready
            .wait_timeout_while(state, FRAME_TIMEOUT, |state| {
                state.frame.is_none() && state.error.is_none()
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(error) = &state.error {
            anyhow::bail!("ScreenCaptureKit stream stopped: {error}");
        }

        if timed_out.timed_out() {
            anyhow::bail!("timed out waiting for a ScreenCaptureKit frame");
        }

        // Idle ScreenCaptureKit callbacks contain no image. Retain the latest
        // complete sample so a static desktop remains recordable at the caller's
        // frame cadence. Cloning only retains the native buffer, not its pixels.
        state
            .frame
            .clone()
            .context("ScreenCaptureKit signaled without providing a frame")
    }
}

/// Persistent native stream used by animated region recording.
pub struct RegionCapturer {
    stream: SCStream,
    mailbox: Arc<FrameMailbox>,
    width: u32,
    height: u32,
}

impl RegionCapturer {
    /// Start a recording stream, checking physical dimensions before allocating frames.
    ///
    /// `shows_pointer` puts the mouse pointer into every frame.
    /// The system knows the time between the frames itself, so `now` is not needed here.
    ///
    /// # Errors
    ///
    /// Returns an error when the display has changed, a frame is too large, or the capture fails.
    pub fn new(
        chosen: &ChosenRegion,
        capture_resolution: CaptureResolution,
        shows_pointer: bool,
        now: fn() -> Instant,
    ) -> Result<Self> {
        let _ = now;
        let region = chosen.region;
        let prepared = prepare_display_of(chosen)?;
        let (width, height) = match capture_resolution {
            CaptureResolution::Native => (
                scaled_dimension(
                    region.width(),
                    prepared.pixel_size.0,
                    prepared.desktop_bounds.width,
                )?,
                scaled_dimension(
                    region.height(),
                    prepared.pixel_size.1,
                    prepared.desktop_bounds.height,
                )?,
            ),

            CaptureResolution::Logical => (region.width(), region.height()),
        };

        recording_frame_bytes((width, height))?;
        let local_x = region.x().saturating_sub(prepared.desktop_bounds.x);
        let local_y = region.y().saturating_sub(prepared.desktop_bounds.y);
        let source_rect = CGRect::new(
            f64::from(local_x),
            f64::from(local_y),
            f64::from(region.width()),
            f64::from(region.height()),
        );
        let configuration = recording_configuration(source_rect, (width, height), shows_pointer);
        let mailbox = Arc::new(FrameMailbox::default());
        let error_mailbox = Arc::clone(&mailbox);
        let delegate = ErrorHandler::new(move |error| error_mailbox.set_error(error.to_string()));
        let mut stream = SCStream::new_with_delegate(&prepared.filter, &configuration, delegate);
        let frame_mailbox = Arc::clone(&mailbox);
        let handler = stream.add_output_handler(
            move |sample: CMSampleBuffer, output_type: SCStreamOutputType| {
                if output_type == SCStreamOutputType::Screen
                    && sample.is_valid()
                    && sample.is_data_ready()
                    && sample.frame_status().is_none_or(SCFrameStatus::has_content)
                    // The binding cannot read the status, and an idle sample has no picture.
                    && sample.image_buffer().is_some()
                {
                    frame_mailbox.replace_frame(sample);
                }
            },
            SCStreamOutputType::Screen,
        );

        anyhow::ensure!(
            handler.is_some(),
            "ScreenCaptureKit rejected the frame handler"
        );
        stream
            .start_capture()
            .context("failed to start the ScreenCaptureKit recording stream")?;

        Ok(Self {
            stream,
            mailbox,
            width,
            height,
        })
    }

    /// Return the newest available stream frame as tightly packed RGBA pixels.
    ///
    /// There always is one, but it can be the same as before.
    ///
    /// # Errors
    ///
    /// Returns an error when the stream stops, sends nothing in time, or sends an invalid frame.
    pub fn capture_rgba(&mut self) -> Result<Option<Vec<u8>>> {
        sample_buffer_rgba(&self.mailbox.next_frame()?, self.width, self.height).map(Some)
    }

    /// Return the physical pixel dimensions emitted by this capture source.
    #[must_use]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

impl fmt::Debug for RegionCapturer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RegionCapturer")
            .field("backend", &"ScreenCaptureKit")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl Drop for RegionCapturer {
    fn drop(&mut self) {
        let _ = self.stream.stop_capture();
    }
}

/// What a recording asks the system for.
///
/// The length of the queue is left to the system, which wants room for at least three frames.
/// The mailbox always holds on to one of them.
/// The frames would come in the colors of the display, but a recording is saved as sRGB.
fn recording_configuration(
    source_rect: CGRect,
    (width, height): (u32, u32),
    shows_pointer: bool,
) -> SCStreamConfiguration {
    SCStreamConfiguration::new()
        .with_width(width)
        .with_height(height)
        .with_source_rect(source_rect)
        .with_pixel_format(PixelFormat::BGRA)
        .with_color_space_name(&srgb())
        .with_capture_resolution_type(SCCaptureResolutionType::Best)
        .with_shows_cursor(shows_pointer)
}

/// The name of sRGB in Core Graphics.
#[expect(unsafe_code, reason = "Core Graphics has it only as a C constant")]
fn srgb() -> String {
    // SAFETY: the constant is there as soon as Core Graphics is loaded, and never changes.
    unsafe { kCGColorSpaceSRGB }.to_string()
}

/// Where the pointer is, in points of the desktop.
pub(super) fn pointer() -> Option<(i32, i32)> {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok()?;
    let place = CGEvent::new(source).ok()?.location();

    Some((place.x.floor().to_i32()?, place.y.floor().to_i32()?))
}

pub(super) fn capture_display(
    screen: ScreenInUse,
    color_mode: CaptureColorMode,
    capture_resolution: CaptureResolution,
    resize_quality: ResizeQuality,
) -> Result<UploadPayload> {
    let _ = color_mode;
    let prepared = prepare_screen(screen)?;
    let image = capture_image(&prepared, Pointer::Shown)?;
    let image = if capture_resolution == CaptureResolution::Logical {
        resize_rgba(
            &image,
            prepared.desktop_bounds.width,
            prepared.desktop_bounds.height,
            resize_quality,
        )
    } else {
        image
    };

    encode_sdr_png(image, "screenshot.png")
}

pub(super) fn capture_region_source(preview_pixel_budget: u64) -> Result<CapturedScreen> {
    let prepared = prepare_primary_display()?;
    let preview = bounded_selector_preview(
        capture_image(&prepared, Pointer::Hidden)?,
        preview_pixel_budget,
    );

    Ok(CapturedScreen::new(
        preview,
        None,
        prepared.desktop_bounds,
        prepared.window_regions,
    ))
}

pub(super) fn windows_of(screen: ScreenInUse) -> Option<Vec<WindowRegion>> {
    Some(prepare_screen(screen).ok()?.window_regions)
}

fn capture_image(prepared: &PreparedDisplay, pointer: Pointer) -> Result<RgbaImage> {
    let configuration = SCStreamConfiguration::new()
        .with_width(prepared.pixel_size.0)
        .with_height(prepared.pixel_size.1)
        .with_pixel_format(PixelFormat::BGRA)
        .with_capture_resolution_type(SCCaptureResolutionType::Best)
        .with_shows_cursor(pointer == Pointer::Shown);
    let image = SCScreenshotManager::capture_image(&prepared.filter, &configuration)
        .context("failed to capture the display with ScreenCaptureKit")?;

    rgba_image(&image)
}

fn rgba_image(image: &CGImage) -> Result<RgbaImage> {
    let width = u32::try_from(image.width()).context("captured display is too wide")?;
    let height = u32::try_from(image.height()).context("captured display is too tall")?;
    let pixels = image
        .rgba_data()
        .context("failed to read ScreenCaptureKit screenshot pixels")?;

    RgbaImage::from_raw(width, height, pixels)
        .context("ScreenCaptureKit returned an invalid RGBA screenshot")
}

fn prepare_primary_display() -> Result<PreparedDisplay> {
    prepare_display(distance_from_origin)
}

fn prepare_screen(screen: ScreenInUse) -> Result<PreparedDisplay> {
    prepare_display(|display| {
        if desktop_bounds(display).is_some_and(|bounds| screen.is_on(bounds)) {
            -1.
        } else {
            distance_from_origin(display)
        }
    })
}

/// The main display is the one where the desktop begins.
fn distance_from_origin(display: &SCDisplay) -> f64 {
    let frame = display.frame();

    frame.origin.x.abs() + frame.origin.y.abs()
}

/// Only the display on which the region was chosen will do.
fn prepare_display_of(chosen: &ChosenRegion) -> Result<PreparedDisplay> {
    prepare_display(|display| {
        if desktop_bounds(display).is_some_and(|bounds| chosen.is_on(bounds)) {
            0.0
        } else {
            f64::INFINITY
        }
    })
}

fn prepare_display(score: impl Fn(&SCDisplay) -> f64) -> Result<PreparedDisplay> {
    let content = SCShareableContent::create()
        .with_on_screen_windows_only(true)
        .with_exclude_desktop_windows(true)
        .get()
        .context("failed to enumerate ScreenCaptureKit content; allow Screen Recording access")?;
    let display = content
        .displays()
        .into_iter()
        .min_by(|left, right| score(left).total_cmp(&score(right)))
        .context("ScreenCaptureKit returned no displays")?;

    anyhow::ensure!(score(&display).is_finite(), DISPLAYS_CHANGED);
    let desktop_bounds = desktop_bounds(&display).context("display has invalid bounds")?;
    let window_regions = visible_window_regions(&content, desktop_bounds);
    let own_apps = content
        .applications()
        .into_iter()
        .filter(|application| {
            u32::try_from(application.process_id()).ok() == Some(std::process::id())
        })
        .collect::<Vec<_>>();
    let own_app_refs = own_apps.iter().collect::<Vec<_>>();
    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_applications(&own_app_refs, &[])
        .try_build()
        .context("failed to configure ScreenCaptureKit display capture")?;
    let pixel_size = SCShareableContentInfo::for_filter(&filter).map_or_else(
        || (display.width(), display.height()),
        |info| info.pixel_size(),
    );

    anyhow::ensure!(
        pixel_size.0 > 0 && pixel_size.1 > 0,
        "display has no capturable pixels"
    );

    Ok(PreparedDisplay {
        filter,
        desktop_bounds,
        pixel_size,
        window_regions,
    })
}

fn desktop_bounds(display: &SCDisplay) -> Option<DesktopBounds> {
    bounds_from_rect(display.frame())
}

fn bounds_from_rect(rect: CGRect) -> Option<DesktopBounds> {
    let x = rect.origin.x.round().to_i32()?;
    let y = rect.origin.y.round().to_i32()?;
    let width = rect.size.width.round().to_u32()?;
    let height = rect.size.height.round().to_u32()?;

    (width > 0 && height > 0).then_some(DesktopBounds {
        x,
        y,
        width,
        height,
    })
}

fn scaled_dimension(points: u32, display_pixels: u32, display_points: u32) -> Result<u32> {
    anyhow::ensure!(display_points > 0, "display has no logical extent");
    let scaled = u64::from(points)
        .saturating_mul(u64::from(display_pixels))
        .div_ceil(u64::from(display_points));
    let scaled = u32::try_from(scaled).context("capture region is too large")?;

    anyhow::ensure!(scaled > 0, "capture region has no physical pixels");
    Ok(scaled)
}

fn visible_window_regions(
    content: &SCShareableContent,
    display_bounds: DesktopBounds,
) -> Vec<WindowRegion> {
    let Some(display_width) = display_bounds.width.to_f32() else {
        return Vec::new();
    };
    let Some(display_height) = display_bounds.height.to_f32() else {
        return Vec::new();
    };
    let own_pid = std::process::id();

    ordered_windows(content)
        .into_iter()
        .filter(|window| {
            window.is_on_screen()
                && window.window_layer() == 0
                && window.owning_application().is_none_or(|application| {
                    u32::try_from(application.process_id()).ok() != Some(own_pid)
                })
        })
        .filter_map(|window| {
            let title = window.title()?.trim().to_owned();

            (!title.is_empty()).then_some((window, title))
        })
        .filter_map(|(window, title)| {
            intersect_bounds(bounds_from_rect(window.frame())?, display_bounds)
                .map(|bounds| (bounds, title))
        })
        .filter_map(|(bounds, title)| {
            let x = (bounds.x - display_bounds.x).to_f32()? / display_width;
            let y = (bounds.y - display_bounds.y).to_f32()? / display_height;
            let width = bounds.width.to_f32()? / display_width;
            let height = bounds.height.to_f32()? / display_height;

            (width > 0.02 && height > 0.02).then_some(WindowRegion {
                bounds: [x, y, width, height],
                desktop_bounds: bounds,
                title,
            })
        })
        .collect()
}

fn ordered_windows(content: &SCShareableContent) -> Vec<SCWindow> {
    let mut windows = content.windows();
    let Some(window_ids) = create_window_list(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    ) else {
        return windows;
    };
    let ranks = window_ids
        .iter()
        .enumerate()
        .map(|(rank, window_id)| (*window_id, rank))
        .collect::<std::collections::BTreeMap<_, _>>();

    windows.sort_by_key(|window| {
        ranks
            .get(&window.window_id())
            .copied()
            .unwrap_or(usize::MAX)
    });
    windows
}

fn sample_buffer_rgba(sample: &CMSampleBuffer, width: u32, height: u32) -> Result<Vec<u8>> {
    let pixel_buffer = sample
        .image_buffer()
        .context("ScreenCaptureKit frame contains no pixel buffer")?;
    let guard = pixel_buffer
        .lock_read_only()
        .map_err(|code| anyhow::anyhow!("failed to lock ScreenCaptureKit pixels ({code})"))?;

    anyhow::ensure!(
        guard.width() == usize::try_from(width)? && guard.height() == usize::try_from(height)?,
        "ScreenCaptureKit returned an unexpected frame size"
    );
    let row_bytes = usize::try_from(width)?.saturating_mul(4);

    anyhow::ensure!(
        guard.bytes_per_row() >= row_bytes,
        "ScreenCaptureKit frame stride is invalid"
    );
    let source = guard.as_slice();
    let capacity = usize::try_from(height)?.saturating_mul(row_bytes);
    let mut rgba = Vec::with_capacity(capacity);

    for row in source
        .chunks_exact(guard.bytes_per_row())
        .take(usize::try_from(height)?)
    {
        for &[blue, green, red, alpha] in row[..row_bytes].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[red, green, blue, alpha]);
        }
    }

    anyhow::ensure!(
        rgba.len() == capacity,
        "ScreenCaptureKit frame data is incomplete"
    );
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use screencapturekit::{
        cm::{CMSampleBuffer, CMSampleBufferExt, CMTime},
        cv::CVPixelBuffer,
        prelude::{CGRect, SCStreamConfiguration},
    };

    use super::{FrameMailbox, recording_configuration, scaled_dimension, srgb};

    fn frame(width: usize) -> CMSampleBuffer {
        let buffer = CVPixelBuffer::create(width, 1, u32::from_be_bytes(*b"BGRA")).unwrap();

        CMSampleBuffer::create_for_image_buffer(&buffer, CMTime::ZERO, CMTime::new(1, 30)).unwrap()
    }

    #[test]
    fn idle_recording_reuses_latest_native_sample_without_consuming_it() {
        let mailbox = FrameMailbox::default();
        let first = frame(1);
        let first_pointer = first.as_ptr();

        mailbox.replace_frame(first);
        assert_eq!(mailbox.next_frame().unwrap().as_ptr(), first_pointer);
        assert_eq!(mailbox.next_frame().unwrap().as_ptr(), first_pointer);

        let replacement = frame(2);
        let replacement_pointer = replacement.as_ptr();

        mailbox.replace_frame(replacement);
        assert_eq!(mailbox.next_frame().unwrap().as_ptr(), replacement_pointer);
        assert_eq!(mailbox.next_frame().unwrap().as_ptr(), replacement_pointer);
    }

    #[test]
    fn stopped_stream_error_takes_precedence_over_retained_frame() {
        let mailbox = FrameMailbox::default();

        mailbox.replace_frame(frame(1));
        mailbox.set_error("permission revoked".to_owned());

        for _ in 0..2 {
            assert!(
                mailbox
                    .next_frame()
                    .unwrap_err()
                    .to_string()
                    .contains("permission revoked")
            );
        }
    }

    #[test]
    fn recording_leaves_the_length_of_the_queue_to_the_system() {
        let configuration = recording_configuration(CGRect::new(0., 0., 8., 8.), (8, 8), true);

        assert_eq!(
            configuration.queue_depth(),
            SCStreamConfiguration::new().queue_depth()
        );
    }

    #[test]
    fn recording_asks_for_the_colors_in_which_it_is_saved() {
        let configuration = recording_configuration(CGRect::new(0., 0., 8., 8.), (8, 8), true);

        assert_eq!(configuration.color_space_name(), Some(srgb()));
    }

    #[test]
    fn retina_recording_dimensions_round_up_before_the_size_limit() {
        assert_eq!(scaled_dimension(101, 3840, 1920).unwrap(), 202);
        assert_eq!(scaled_dimension(101, 3840, 2560).unwrap(), 152);
        assert!(scaled_dimension(1, 3840, 0).is_err());
        assert!(scaled_dimension(0, 3840, 1920).is_err());
        assert!(scaled_dimension(u32::MAX, 2, 1).is_err());
    }
}
