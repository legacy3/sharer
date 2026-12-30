//! Region recording into a temporary WebP or MP4 file.

use std::{
    env,
    fs::File,
    io::{ErrorKind, Seek as _, SeekFrom},
    path::Path,
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use image::DynamicImage;
use sharer::{
    capture::{Canceled, ChosenRegion, RegionCapturer, recording_frame_bytes},
    config::{CaptureResolution, RecordingFormat},
    upload::UploadPayload,
    validate_recording_fps,
};
use tempfile::TempPath;

pub(crate) mod cover;
pub(crate) mod draft;
pub(crate) mod ffmpeg;
mod mp4;
mod webp;

use self::{cover::Cover, webp::WebpWriter};

use crate::naming;

const UNEXPECTED_FRAME_SIZE: &str = "screen capture returned an unexpected recording size";
/// A shorter recording says little about how fast the next ones will be.
const SHORTEST_JUDGED: Duration = Duration::from_secs(2);
/// Browsers show a frame of at most 10 milliseconds for 100.
const SHORTEST_FRAME: Duration = Duration::from_millis(12);

#[derive(Clone, Copy, Debug)]
pub(super) struct RecordingSettings {
    pub(super) frames_per_second: u32,
    pub(super) max_seconds: u32,
    pub(super) max_bytes: u64,
    pub(super) format: RecordingFormat,
    pub(super) capture_resolution: CaptureResolution,
    pub(super) shows_pointer: bool,
}

pub(super) struct RecordedCapture {
    pub(super) payload: UploadPayload,
    pub(super) warning: Option<String>,
}

/// Record until the time is up, the file is full, or something arrives through `stop`.
///
/// Fails with [`Canceled`] if that happens before there is a single frame.
pub(super) fn capture_region(
    region: &ChosenRegion,
    stop: &Receiver<()>,
    filename_stem: &str,
    settings: RecordingSettings,
    now: fn() -> Instant,
) -> Result<RecordedCapture> {
    validate_recording_fps(settings.frames_per_second)?;
    sharer::validate_recording_seconds(settings.max_seconds)?;

    let mut capturer = RegionCapturer::new(
        region,
        settings.capture_resolution,
        settings.shows_pointer,
        now,
    )?;
    let extent = capturer.dimensions();
    let callbacks = RecordingCallbacks {
        now,
        capture: || capturer.capture_rgba(),
    };

    record_in(
        &draft::folder()?,
        extent,
        stop,
        filename_stem,
        settings,
        callbacks,
    )
}

/// Record into this folder. A finished recording stays there until it is saved or discarded.
fn record_in<N, C>(
    folder: &Path,
    extent: (u32, u32),
    stop: &Receiver<()>,
    filename_stem: &str,
    settings: RecordingSettings,
    callbacks: RecordingCallbacks<N, C>,
) -> Result<RecordedCapture>
where
    N: FnMut() -> Instant,
    C: FnMut() -> Result<Option<Vec<u8>>>,
{
    let (output, draft) = draft::create(folder, &filename(filename_stem, settings.format))?;
    // One without a name is where the system has its temporary files.
    let place = draft
        .as_deref()
        .and_then(Path::parent)
        .map_or_else(env::temp_dir, Path::to_owned);
    let recorded = match settings.format {
        RecordingFormat::Webp => {
            let writer = WebpWriter::new(output, extent, settings.max_bytes)?;

            record(writer, &place, stop, filename_stem, settings, callbacks)
        }

        RecordingFormat::Mp4 => {
            let writer = mp4::Mp4Writer::new(
                output,
                extent,
                settings.frames_per_second,
                settings.max_bytes,
            )?;

            record(writer, &place, stop, filename_stem, settings, callbacks)
        }
    };
    let mut recorded = match recorded {
        Ok(recorded) => recorded,
        Err(error) => return Err(leave(draft, settings.format, error, &place)),
    };

    // If that fails, the open file is still as good as before.
    if let Some(draft) = draft
        && let Ok(payload) = draft::finish(draft)
    {
        recorded.payload = payload;
    }

    Ok(recorded)
}

/// Leave what cannot be completed now to the next start, and say so.
///
/// btrfs needs new room for every change, so a full drive refuses even the length of the file.
/// The frames that are there already are still good.
fn leave(
    draft: Option<TempPath>,
    format: RecordingFormat,
    error: anyhow::Error,
    place: &Path,
) -> anyhow::Error {
    if !draft.is_some_and(|draft| draft::leave(draft, format)) {
        return error;
    }

    let first = if is_drive_full(&error) {
        "Free up space there, then quit"
    } else {
        "Quit"
    };

    anyhow::anyhow!(
        "The recording could not be completed: {}. {first} ShareR and start it again to save what \
         there is of it",
        obstacle(&error, place)
    )
}

/// Record until something ends it, and make a named file of what there is.
///
/// `place` is the folder that the file is in until then.
fn record<W, N, C>(
    writer: W,
    place: &Path,
    stop: &Receiver<()>,
    filename_stem: &str,
    settings: RecordingSettings,
    callbacks: RecordingCallbacks<N, C>,
) -> Result<RecordedCapture>
where
    W: FrameWriter<Output = File>,
    N: FnMut() -> Instant,
    C: FnMut() -> Result<Option<Vec<u8>>>,
{
    let RecordingCallbacks { now, mut capture } = callbacks;
    let extent = writer.dimensions();
    let mut first = None;
    let mut animation = record_frames(
        writer,
        stop,
        settings,
        RecordingCallbacks {
            now,
            capture: || {
                let frame = capture()?;

                // A WebP shows its first frame wherever a picture is shown.
                if settings.format == RecordingFormat::Mp4 && first.is_none() {
                    first = frame
                        .as_deref()
                        .and_then(|frame| cover::reduced(frame, extent));
                }

                Ok(frame)
            },
        },
    )?;
    let warning = match &animation.ending {
        Ending::Requested => animation.pace.warning(settings.frames_per_second),

        Ending::FileLimit => Some(format!(
            "The recording reached the {} GB size limit and stopped",
            settings.max_bytes / (1024 * 1024 * 1024)
        )),

        Ending::Failed(error) => Some(ended_early(error, place)),
    };

    // A frame that did not fit on the drive may have left a part of itself at the end.
    animation
        .output
        .set_len(animation.length)
        .context("failed to complete the temporary recording file")?;

    if let Some(first) = first {
        add_cover(&mut animation, &first, extent, settings.max_bytes)?;
    }

    let mime = match settings.format {
        RecordingFormat::Webp => "image/webp",
        RecordingFormat::Mp4 => "video/mp4",
    };

    Ok(RecordedCapture {
        payload: UploadPayload::from_reader(
            animation.output,
            animation.length,
            filename(filename_stem, settings.format),
            mime.to_owned(),
        ),
        warning,
    })
}

/// What a recording is called. The end of it says how to read the file.
fn filename(stem: &str, format: RecordingFormat) -> String {
    let extension = match format {
        RecordingFormat::Webp => "webp",
        RecordingFormat::Mp4 => "mp4",
    };

    format!("{}.{extension}", naming::recording_stem(stem))
}

/// Let the lists show what is in a video. A file that has no room for that stays as it is.
fn add_cover(
    animation: &mut RecordedAnimation<File>,
    first: &DynamicImage,
    extent: (u32, u32),
    max_bytes: u64,
) -> Result<()> {
    let length = animation.length;
    // H.264 needs pairs of lines, so the recorder fills up what is odd.
    let extent = (extent.0.next_multiple_of(2), extent.1.next_multiple_of(2));
    let added = Cover::new(first, extent, animation.pace.duration)
        .and_then(|cover| cover::append(&mut animation.output, length, max_bytes, &cover));

    match added {
        Ok(longer) => animation.length = longer,
        // The recording is worth more than its picture.
        Err(_) => animation.output.set_len(length)?,
    }

    animation.output.seek(SeekFrom::Start(0))?;

    Ok(())
}

struct RecordedAnimation<W> {
    output: W,
    length: u64,
    ending: Ending,
    pace: Pace,
}

/// How fast a recording really was.
#[derive(Clone, Copy, Debug, Default)]
struct Pace {
    /// How often the screen was looked at, and the recording shows what was there.
    frames: u32,
    duration: Duration,
}

impl Pace {
    /// Say if the recording is clearly less smooth than it was meant to be.
    fn warning(self, wanted: u32) -> Option<String> {
        let rate = f64::from(self.frames) / self.duration.as_secs_f64().max(1.0);

        if self.duration < SHORTEST_JUDGED || rate >= f64::from(wanted) * 0.75 {
            return None;
        }

        // The other format would not always help. Which one is faster depends on the computer.
        Some(format!(
            "Recorded at {:.0} instead of {wanted} fps. A smaller region is faster",
            rate.max(1.0)
        ))
    }
}

/// What became of a recording that is shorter than it should be.
fn ended_early(error: &anyhow::Error, place: &Path) -> String {
    format!("The recording ended early: {}", obstacle(error, place))
}

/// What a recording could not get over.
///
/// Its folder can be on another drive than the captures, so a full one has to be named.
fn obstacle(error: &anyhow::Error, place: &Path) -> String {
    if is_drive_full(error) {
        format!("no space is left on the drive with {}", place.display())
    } else {
        format!("{error:#}")
    }
}

fn is_drive_full(error: &anyhow::Error) -> bool {
    error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
        .any(|cause| {
            matches!(
                cause.kind(),
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded
            )
        })
        // FFmpeg writes its own file and can only tell.
        || format!("{error:#}").contains("No space left on device")
}

/// Why a recording that has produced a file is over.
#[derive(Debug)]
enum Ending {
    /// The user stopped it, or its time was up.
    Requested,
    FileLimit,
    /// A frame could not be captured or written. The file holds everything before that.
    Failed(anyhow::Error),
}

struct RecordingCallbacks<N, C> {
    now: N,
    capture: C,
}

/// A recording that is complete, or as much of it as could be written.
struct Finished<W> {
    output: W,
    length: u64,
    /// Why the end of it is missing, if it is.
    ending: Ending,
}

/// What became of a frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Added {
    /// The recording shows it.
    Kept,
    /// The encoder is still busy with the ones before.
    Skipped,
    /// The file has no room for it, and none for later ones.
    Full,
}

trait FrameWriter {
    type Output;

    fn dimensions(&self) -> (u32, u32);

    /// Add the next frame. Without an `image`, it shows the same as the one before.
    ///
    /// The writer may encode it later. A failure is then the one of an earlier frame.
    fn add_rgba(&mut self, image: Option<Vec<u8>>, timestamp: i32) -> Result<Added>;

    /// Close the file. What is complete is kept even if the end could not be written.
    fn finish(self, timestamp: i32) -> Result<Finished<Self::Output>>;
}

fn record_frames<W, N, C>(
    mut writer: W,
    stop: &Receiver<()>,
    settings: RecordingSettings,
    callbacks: RecordingCallbacks<N, C>,
) -> Result<RecordedAnimation<W::Output>>
where
    W: FrameWriter,
    N: FnMut() -> Instant,
    C: FnMut() -> Result<Option<Vec<u8>>>,
{
    let RecordingCallbacks {
        mut now,
        mut capture,
    } = callbacks;
    let RecordingSettings {
        frames_per_second,
        max_seconds,
        ..
    } = settings;
    let dimensions = writer.dimensions();
    let frame_bytes = recording_frame_bytes(dimensions)?;
    let frame_interval = Duration::from_secs_f64(1.0 / f64::from(frames_per_second));
    let started = now();
    let deadline = started
        .checked_add(Duration::from_secs(u64::from(max_seconds)))
        .context("recording duration is too long")?;
    let mut next_frame = started;
    let mut last_timestamp: Option<i32> = None;
    let mut ending = Ending::Requested;
    let mut pace = Pace::default();

    loop {
        let current_time = now();

        // Opening the screen and the encoder takes a while, and nobody waits for them to stop.
        if is_stopped(stop) || (last_timestamp.is_some() && current_time >= deadline) {
            break;
        }

        let elapsed_timestamp =
            duration_timestamp(current_time.saturating_duration_since(started))?;
        let timestamp = match last_timestamp {
            Some(previous) => previous
                .checked_add(1)
                .context("recording duration is too long")?
                .max(elapsed_timestamp),

            None => 0,
        };
        let image = capture_frame(frame_bytes, &mut capture);

        // It can show something that was hidden until the recording was stopped.
        if is_stopped(stop) {
            break;
        }

        let image = match image {
            Ok(image) => image,

            Err(error) if last_timestamp.is_none() => {
                return Err(error.context("failed to capture a recording frame"));
            }

            Err(error) => {
                ending = Ending::Failed(error);

                break;
            }
        };

        // Encoders hold a few bounded frames. Completed ones live in the temporary file, so
        // neither encoding nor finalization retains the entire recording.
        match writer.add_rgba(image, timestamp) {
            Ok(Added::Kept) => pace.frames += 1,

            Ok(Added::Skipped) => {}

            Ok(Added::Full) => {
                ending = Ending::FileLimit;

                break;
            }

            Err(error) if last_timestamp.is_none() => return Err(error),

            Err(error) => {
                ending = Ending::Failed(error);

                break;
            }
        }

        last_timestamp = Some(timestamp);

        next_frame = next_frame
            .checked_add(frame_interval)
            .context("recording duration is too long")?;
        let earliest = current_time + SHORTEST_FRAME;
        let current_time = now();

        // A frame that is a little late is followed by one that is on time again. Without that,
        // timers that wake up late would add up to a lower frame rate.
        if next_frame + frame_interval < current_time {
            next_frame = current_time;
        }

        let next_wake = next_frame.max(earliest).min(deadline);

        match stop.recv_timeout(next_wake.saturating_duration_since(current_time)) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    let last_timestamp = last_timestamp.ok_or_else(|| without_frames(&ending))?;

    pace.duration = now().min(deadline).saturating_duration_since(started);

    let final_timestamp = duration_timestamp(pace.duration)?.max(
        last_timestamp
            .checked_add(1)
            .context("recording duration is too long")?,
    );
    let Finished {
        output,
        length,
        ending,
    } = close(writer, final_timestamp, ending)?;

    Ok(RecordedAnimation {
        output,
        length,
        ending,
        pace,
    })
}

/// Whether the recording was stopped. Only the first call hears of it.
fn is_stopped(stop: &Receiver<()>) -> bool {
    !matches!(stop.try_recv(), Err(TryRecvError::Empty))
}

/// Why there is nothing to save.
fn without_frames(ending: &Ending) -> anyhow::Error {
    match ending {
        Ending::Requested => Canceled.into(),
        _ => anyhow::anyhow!("recording produced no frames"),
    }
}

/// Finish a recording that ended for the given reason.
///
/// A failure counts more than a full file, and the first failure more than a later one.
fn close<W>(writer: W, timestamp: i32, ending: Ending) -> Result<Finished<W::Output>>
where
    W: FrameWriter,
{
    let finished = match (writer.finish(timestamp), ending) {
        (Ok(finished), ending) => Finished {
            ending: match (ending, finished.ending) {
                (Ending::Failed(error), _) | (_, Ending::Failed(error)) => Ending::Failed(error),
                (Ending::FileLimit, _) | (_, Ending::FileLimit) => Ending::FileLimit,
                (Ending::Requested, Ending::Requested) => Ending::Requested,
            },
            ..finished
        },

        // If it cannot be closed, what went wrong first explains more than what followed from it.
        // A full drive is always told, because the next start can save nothing without room there.
        (Err(later), Ending::Failed(first)) if !is_drive_full(&later) => return Err(first),

        (Err(error), _) => return Err(error),
    };

    Ok(finished)
}

fn capture_frame(
    expected_bytes: usize,
    capture: &mut impl FnMut() -> Result<Option<Vec<u8>>>,
) -> Result<Option<Vec<u8>>> {
    let image = capture()?;

    anyhow::ensure!(
        image
            .as_ref()
            .is_none_or(|image| image.len() == expected_bytes),
        UNEXPECTED_FRAME_SIZE
    );
    Ok(image)
}

fn duration_timestamp(elapsed: Duration) -> Result<i32> {
    let milliseconds = elapsed.as_millis();

    i32::try_from(milliseconds).context("recording duration is too long")
}

#[cfg(test)]
mod tests;
