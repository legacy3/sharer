//! Bounded frame delivery to an external H.264 encoder.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write as _},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::{ffi::OsString, path::PathBuf};

use anyhow::{Context as _, Result};

use super::{Added, Ending, Finished, FrameWriter, UNEXPECTED_FRAME_SIZE};
use sharer::capture::recording_frame_bytes;

const ENCODER_TIMEOUT: Duration = Duration::from_secs(10);
/// Stands in `writing_since` while no frame is being written.
const IDLE: u64 = u64::MAX;
const MAX_DIAGNOSTIC_BYTES: usize = 8192;
// FFmpeg's -fs can overshoot by a packet and final muxing data. Reject any
// oversized result as well, so it can never enter the save/upload pipeline.
const FINALIZATION_RESERVE: u64 = 1024 * 1024;

/// The next frame, or nothing if the last one stays for longer.
///
/// `FFmpeg` gets that one again. After a pause, it could not tell how long it stayed.
type Next = Option<Vec<u8>>;

/// The way of the frames to `FFmpeg`. Nobody ever waits for it.
struct Queue {
    sender: SyncSender<Next>,
    /// The latest frame, if there was no room for it.
    ///
    /// If nothing changes after it, it still has to be the last one that somebody sees.
    missed: Next,
}

impl Queue {
    /// Returns nothing if nobody takes frames any more.
    fn offer(&mut self, image: Next) -> Option<Added> {
        let is_new = image.is_some();
        let missed = self.missed.take();

        match self.sender.try_send(image.or(missed)) {
            Ok(()) => Some(Added::Kept),

            Err(TrySendError::Full(frame)) => {
                self.missed = frame;

                // One that shows nothing new is not missed by anybody.
                Some(if is_new { Added::Skipped } else { Added::Kept })
            }

            Err(TrySendError::Disconnected(_)) => None,
        }
    }
}

/// Whether `FFmpeg` takes too long for one frame. Both times are seconds of the recording.
///
/// A pause between two frames is no fault of `FFmpeg`, however long it is.
/// If Windows sleeps in the middle of a frame, that time still counts. This is likely if `FFmpeg`
/// cannot keep up, because it is busy with a frame nearly all the time then.
const fn is_stuck(writing_since: u64, now: u64) -> bool {
    writing_since != IDLE && now.saturating_sub(writing_since) >= ENCODER_TIMEOUT.as_secs()
}

pub(super) struct Mp4Writer {
    dimensions: (u32, u32),
    child: Child,
    input: Option<Queue>,
    writer: Option<JoinHandle<std::io::Result<()>>>,
    diagnostic: Option<JoinHandle<String>>,
    output: Option<File>,
    started: Instant,
    writing_since: Arc<AtomicU64>,
    file_limit: u64,
}

impl Mp4Writer {
    pub(super) fn new(
        output: File,
        dimensions: (u32, u32),
        frames_per_second: u32,
        max_bytes: u64,
    ) -> Result<Self> {
        let file_limit = max_bytes
            .checked_sub(FINALIZATION_RESERVE)
            .filter(|limit| *limit > 0)
            .context("MP4 recording limit must exceed the finalization reserve")?;

        Self::with_limit(output, dimensions, frames_per_second, file_limit)
    }

    fn with_limit(
        output: File,
        dimensions: (u32, u32),
        frames_per_second: u32,
        file_limit: u64,
    ) -> Result<Self> {
        recording_frame_bytes(dimensions)?;
        sharer::validate_recording_fps(frames_per_second)?;
        let executable = super::ffmpeg::find().context(
            "FFmpeg was not found; install it, place it beside ShareR, or choose WebP in Settings",
        )?;
        let target = output
            .try_clone()
            .context("failed to share the temporary MP4 file with FFmpeg")?;
        let child = encoder_command(&executable, dimensions, frames_per_second, file_limit, target.into()).spawn()
            .with_context(|| format!("could not start FFmpeg at {}; install FFmpeg with libx264, or choose WebP in Settings", executable.display()))?;
        let mut encoder = Self {
            dimensions,
            child,
            input: None,
            writer: None,
            diagnostic: None,
            output: Some(output),
            started: Instant::now(),
            writing_since: Arc::new(AtomicU64::new(IDLE)),
            file_limit,
        };
        let stderr = encoder
            .child
            .stderr
            .take()
            .context("FFmpeg stderr unavailable")?;

        encoder.diagnostic = Some(
            thread::Builder::new()
                .name("sharer-ffmpeg-errors".into())
                .spawn(move || diagnostic_tail(stderr))?,
        );
        let mut stdin = encoder
            .child
            .stdin
            .take()
            .context("FFmpeg stdin unavailable")?;
        // At most one queued frame, one being written, and one that is captured or waits.
        // A slow encoder drops new frames instead of building up a recording in RAM.
        let (sender, receiver) = mpsc::sync_channel::<Next>(1);
        let writing_since = Arc::clone(&encoder.writing_since);
        let started = encoder.started;

        encoder.writer = Some(
            thread::Builder::new()
                .name("sharer-ffmpeg-input".into())
                .spawn(move || {
                    let mut frame = Vec::new();

                    while let Ok(next) = receiver.recv() {
                        if let Some(next) = next {
                            frame = next;
                        }

                        writing_since.store(started.elapsed().as_secs(), Ordering::Relaxed);
                        let written = stdin.write_all(&frame);

                        writing_since.store(IDLE, Ordering::Relaxed);
                        written?;
                    }

                    Ok(())
                })?,
        );
        encoder.input = Some(Queue {
            sender,
            missed: None,
        });

        Ok(encoder)
    }

    /// Wait for `FFmpeg` to end, but not forever.
    fn wait(&mut self) -> Result<ExitStatus> {
        let deadline = Instant::now() + ENCODER_TIMEOUT;

        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }

            anyhow::ensure!(
                Instant::now() < deadline,
                "FFmpeg timed out finishing the recording"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether `FFmpeg` ended because of the size limit. Everything else is a failure.
    fn exited(&mut self, status: ExitStatus) -> Result<Added> {
        anyhow::ensure!(
            status.success() && self.output_length()? >= self.file_limit,
            "FFmpeg stopped before the recording was finished: {}",
            self.explanation()
        );

        Ok(Added::Full)
    }

    /// Wait until everything is written, and check that it is.
    fn complete(&mut self) -> Result<()> {
        let status = self.wait()?;
        let sent = self
            .writer
            .take()
            .context("FFmpeg input worker unavailable")?
            .join()
            .map_err(|error| {
                anyhow::anyhow!("FFmpeg input worker stopped unexpectedly: {error:?}")
            })?;

        anyhow::ensure!(
            status.success(),
            "FFmpeg could not finish the recording: {}",
            self.explanation()
        );
        let length = self.output_length()?;

        // Reaching -fs intentionally closes the pipe before all queued input is read.
        if length < self.file_limit {
            sent.context("failed to send recording frames to FFmpeg")?;
        }

        anyhow::ensure!(length > 0, "FFmpeg produced an empty recording");
        anyhow::ensure!(
            length <= self.file_limit + FINALIZATION_RESERVE,
            "MP4 recording exceeds the configured file limit"
        );

        Ok(())
    }

    /// The last words of `FFmpeg`, once it has ended.
    fn explanation(&mut self) -> String {
        let words = self
            .diagnostic
            .take()
            .and_then(|worker| worker.join().ok())
            .unwrap_or_default();

        // Everything after the first line follows from it.
        words
            .lines()
            .next()
            .unwrap_or("it gave no reason, but it needs libx264")
            .to_owned()
    }

    /// End `FFmpeg` and everything that talks to it. Returns false if some of it may go on.
    fn stop(&mut self) -> bool {
        // PATH can resolve to a launcher (for example, a Scoop shim).
        // Terminate its encoder child too, before joining the pipe workers.
        #[cfg(windows)]
        let is_over = !matches!(self.child.try_wait(), Ok(None))
            || end_tree(std::env::var_os("SystemRoot"), &mut self.child);
        #[cfg(not(windows))]
        let is_over = true;

        if !is_over {
            // That child can keep the pipes open, so nobody waits for the workers.
            self.writer.take();
            self.diagnostic.take();
        }

        // Killing first also unblocks a pipe writer on every early-error path.
        let _ = self.child.kill();
        let _ = self.child.wait();

        self.input.take();

        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }

        if let Some(diagnostic) = self.diagnostic.take() {
            let _ = diagnostic.join();
        }

        is_over
    }

    fn output_length(&self) -> Result<u64> {
        Ok(self
            .output
            .as_ref()
            .context("MP4 output unavailable")?
            .metadata()?
            .len())
    }
}

/// End a process with everything that it has started. Returns false if some of it may go on.
#[cfg(windows)]
fn end_tree(system_root: Option<OsString>, process: &mut Child) -> bool {
    use std::os::windows::process::CommandExt as _;

    let is_ended = taskkill(system_root).is_some_and(|program| {
        Command::new(program)
            .args(["/PID", &process.id().to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    });

    // It is a failure for taskkill if the process ends by itself in the meantime.
    is_ended || !matches!(process.try_wait(), Ok(None))
}

/// The program of Windows that ends a process with everything that it has started.
///
/// Its name alone would also find a program beside `ShareR`.
/// Without the folder of Windows there is none, because `taskkill` does not run then.
#[cfg(windows)]
fn taskkill(system_root: Option<OsString>) -> Option<PathBuf> {
    system_root
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .map(|root| root.join("System32").join("taskkill.exe"))
}

fn encoder_command(
    executable: &Path,
    dimensions: (u32, u32),
    fps: u32,
    file_limit: u64,
    output: Stdio,
) -> Command {
    let mut command = Command::new(executable);

    command.args(["-hide_banner", "-loglevel", "error", "-nostats", "-nostdin"]);
    command.args([
        "-filter_threads",
        "4",
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgba",
    ]);
    command.args(["-video_size", &format!("{}x{}", dimensions.0, dimensions.1)]);
    command.args(["-framerate", &fps.to_string()]);
    // Rawvideo's default frame-count timestamps would speed up recordings when
    // capture falls behind. Timestamp packet arrival instead.
    command.args([
        "-use_wallclock_as_timestamps",
        "1",
        "-probesize",
        "32",
        "-analyzeduration",
        "0",
    ]);
    command.args(["-threads", "1", "-i", "pipe:0", "-an"]);
    command.args(["-c:v", "libx264", "-threads", "2", "-preset", "veryfast"]);
    command.args([
        "-tune",
        "zerolatency",
        "-crf",
        "23",
        "-bf",
        "0",
        "-refs",
        "1",
        "-rc-lookahead",
        "0",
    ]);
    // Without a tag, players guess the matrix from the size of the video, and most guesses are
    // BT.709. FFmpeg writes BT.601 unless it is told otherwise.
    command.args([
        "-vf",
        "pad=ceil(iw/2)*2:ceil(ih/2)*2,\
         scale=out_color_matrix=bt709:out_range=tv,\
         setparams=color_primaries=bt709:color_trc=iec61966-2-1",
        "-pix_fmt",
        "yuv420p",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "iec61966-2-1",
        "-color_range",
        "tv",
    ]);
    command.args(["-fps_mode", "vfr", "-g", &(fps * 2).to_string()]);
    // Small fragments and no global index keep muxing memory independent of
    // recording length. Each fragment's media and packet index can be released.
    command.args([
        "-movflags",
        "+frag_keyframe+empty_moov+default_base_moof+skip_trailer",
    ]);
    command.args(["-frag_duration", "1000000", "-frag_size", "1048576"]);
    command.args(["-fs", &file_limit.to_string(), "-f", "mp4", "pipe:1"]);
    command
        .stdin(Stdio::piped())
        .stdout(output)
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;

        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    command
}

impl FrameWriter for Mp4Writer {
    type Output = File;

    fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    fn add_rgba(&mut self, image: Option<Vec<u8>>, _timestamp: i32) -> Result<Added> {
        if let Some(image) = &image {
            anyhow::ensure!(
                image.len() == recording_frame_bytes(self.dimensions)?,
                UNEXPECTED_FRAME_SIZE
            );
        }

        if let Some(status) = self.child.try_wait()? {
            return self.exited(status);
        }

        anyhow::ensure!(
            !is_stuck(
                self.writing_since.load(Ordering::Relaxed),
                self.started.elapsed().as_secs()
            ),
            "FFmpeg stopped accepting recording frames"
        );

        let added = self
            .input
            .as_mut()
            .context("FFmpeg input unavailable")?
            .offer(image);

        if let Some(added) = added {
            return Ok(added);
        }

        // FFmpeg has closed the pipe, so it is about to say why.
        let status = self.wait()?;

        self.exited(status)
    }

    fn finish(mut self, _timestamp: i32) -> Result<Finished<File>> {
        // Closing the channel drains the bounded queue, then closes stdin so
        // FFmpeg can finish its last fragment. Never wait indefinitely on a codec.
        self.input.take();
        let completed = self.complete();

        // Nobody may write any more once the length is known.
        let is_over = self.stop();
        let mut output = self.output.take().context("MP4 output unavailable")?;
        let (length, ending) = match completed {
            Ok(()) => (output.metadata()?.len(), Ending::Requested),

            // An encoder that goes on writes wherever a look into the file would leave off.
            // The next start takes up what there is.
            Err(problem) if !is_over => return Err(problem),

            Err(problem) => {
                let most = self.file_limit + FINALIZATION_RESERVE;
                let length = complete_length(&mut output, most)?;

                if length == 0 {
                    return Err(problem);
                }

                (length, Ending::Failed(problem))
            }
        };

        output.seek(SeekFrom::Start(0))?;

        Ok(Finished {
            output,
            length,
            ending,
        })
    }
}

impl Drop for Mp4Writer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The part of a fragmented file that can be played, however its end looks.
///
/// Returns zero if not even one fragment is complete.
pub(super) fn complete_length(file: &mut (impl Read + Seek), most: u64) -> Result<u64> {
    let end = file.seek(SeekFrom::End(0))?.min(most);
    let mut position = 0;
    let mut complete = 0;

    while position + 8 <= end {
        let mut header = [0; 16];

        file.seek(SeekFrom::Start(position))?;
        file.read_exact(&mut header[..8])?;
        let mut length = u64::from(u32::from_be_bytes(header[..4].try_into()?));

        if length == 1 && position + 16 <= end {
            file.read_exact(&mut header[8..])?;
            length = u64::from_be_bytes(header[8..].try_into()?);
        }

        let Some(next) = position
            .checked_add(length)
            .filter(|next| length >= 8 && *next <= end)
        else {
            break;
        };

        position = next;

        // The pictures of a fragment follow its index.
        if &header[4..8] == b"mdat" {
            complete = position;
        }
    }

    Ok(complete)
}

fn diagnostic_tail(mut reader: impl Read) -> String {
    let mut tail = Vec::with_capacity(MAX_DIAGNOSTIC_BYTES);
    let mut buffer = [0; 4096];

    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,

            Ok(count) => {
                let excess = (tail.len() + count).saturating_sub(MAX_DIAGNOSTIC_BYTES);

                tail.drain(..excess);
                tail.extend_from_slice(&buffer[..count]);
            }

            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}

            Err(_) => break,
        }
    }

    String::from_utf8_lossy(&tail).trim().to_owned()
}

#[cfg(test)]
mod tests;
