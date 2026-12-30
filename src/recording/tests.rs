//! Decoder roundtrips and stopping conditions without a native desktop session.

use std::{
    cell::Cell,
    fs::File,
    io::{Cursor, ErrorKind, Read as _, Seek, SeekFrom, Write},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

use webp_animation::Decoder;

use super::{
    Added, Ending, Finished, FrameWriter, Pace, RecordingCallbacks, RecordingSettings, cover,
    draft, duration_timestamp, ended_early, leave, record, record_frames, record_in,
    webp::{HEADER_BYTES, WebpWriter},
};
use sharer::{
    capture::Canceled,
    config::{CaptureResolution, RecordingFormat},
};

const TEST_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// A frame of 2 x 2 pixels that is different from the ones before and after it.
fn frame(number: u8) -> Vec<u8> {
    [number.wrapping_mul(90), 40, 40, 255].repeat(4)
}

/// The length of a recording of these frames.
fn length_of(frames: impl IntoIterator<Item = Vec<u8>>) -> u64 {
    let mut writer = WebpWriter::new(Cursor::new(Vec::new()), (2, 2), TEST_MAX_BYTES).unwrap();

    for (index, frame) in (0..).zip(frames) {
        writer.add_rgba(Some(frame), index * 20).unwrap();
    }

    writer.finish(1_000).unwrap().length
}

fn settings() -> RecordingSettings {
    RecordingSettings {
        frames_per_second: 60,
        max_seconds: 1,
        max_bytes: TEST_MAX_BYTES,
        capture_resolution: CaptureResolution::Native,
        shows_pointer: true,
        format: RecordingFormat::Webp,
    }
}

fn advancing_clock() -> impl FnMut() -> Instant {
    let started = Instant::now();
    let mut elapsed = Duration::ZERO;

    move || {
        let current = started + elapsed;

        elapsed += Duration::from_millis(100);

        current
    }
}

#[test]
fn timestamps_use_real_elapsed_milliseconds() {
    assert_eq!(duration_timestamp(Duration::ZERO).unwrap(), 0);
    assert_eq!(
        duration_timestamp(Duration::from_micros(16_999)).unwrap(),
        16
    );
    assert_eq!(duration_timestamp(Duration::from_secs(1)).unwrap(), 1_000);
    assert!(duration_timestamp(Duration::from_millis(u64::MAX)).is_err());
}

#[test]
fn budget_stop_preserves_frames_and_reports_the_limit() {
    let one_frame = length_of([frame(0)]);
    let writer = WebpWriter::new(Cursor::new(Vec::new()), (2, 2), one_frame).unwrap();
    let (_sender, receiver) = mpsc::channel();
    let mut captures = 0;
    let animation = record_frames(
        writer,
        &receiver,
        RecordingSettings {
            max_seconds: 60,
            ..settings()
        },
        RecordingCallbacks {
            now: advancing_clock(),
            capture: || {
                captures += 1;

                Ok(Some(frame(captures)))
            },
        },
    )
    .unwrap();

    assert!(matches!(animation.ending, Ending::FileLimit));
    assert_eq!(animation.length, one_frame);
    // Frames are encoded while the next ones are captured, but not without a limit.
    assert!((2..=8).contains(&captures), "{captures} frames");
    let bytes = animation.output.into_inner();

    assert_eq!(Decoder::new(&bytes).unwrap().into_iter().count(), 1);
}

#[test]
fn a_request_to_stop_keeps_every_frame_before_it_and_its_time() {
    let writer = WebpWriter::new(Cursor::new(Vec::new()), (2, 2), TEST_MAX_BYTES).unwrap();
    let (sender, receiver) = mpsc::channel();
    let mut captures = 0;
    let animation = record_frames(
        writer,
        &receiver,
        settings(),
        RecordingCallbacks {
            now: advancing_clock(),
            capture: || {
                captures += 1;

                // What this one shows may have appeared after the request.
                if captures == 3 {
                    sender.send(()).unwrap();
                }

                Ok(Some(frame(captures)))
            },
        },
    )
    .unwrap();
    let bytes = animation.output.into_inner();
    let frames: Vec<_> = Decoder::new(&bytes).unwrap().into_iter().collect();

    assert!(matches!(animation.ending, Ending::Requested));
    assert_eq!(captures, 3);
    assert_eq!(frames.len(), 2);
    assert_ne!(frames[0].data(), frames[1].data());
    assert_eq!(frames[0].timestamp(), 300);
    assert_eq!(frames[1].timestamp(), 600);
}

/// Opening the screen and the encoder takes a while, and so can the first frame.
#[test]
fn a_recording_that_is_stopped_before_its_first_frame_is_canceled() {
    for stops_during_capture in [false, true] {
        let (sender, receiver) = mpsc::channel();
        let mut captures = 0;

        if !stops_during_capture {
            sender.send(()).unwrap();
        }

        let result = record_frames(
            Busy(0),
            &receiver,
            settings(),
            RecordingCallbacks {
                now: advancing_clock(),
                capture: || {
                    captures += 1;
                    sender.send(()).unwrap();

                    Ok(Some(frame(0)))
                },
            },
        );

        assert!(result.is_err_and(|error| error.is::<Canceled>()));
        assert_eq!(captures, u32::from(stops_during_capture));
    }
}

#[test]
fn duration_limit_stops_without_a_stop_message() {
    let writer = WebpWriter::new(Cursor::new(Vec::new()), (2, 2), TEST_MAX_BYTES).unwrap();
    let (_sender, receiver) = mpsc::channel();
    let mut captures = 0;
    let animation = record_frames(
        writer,
        &receiver,
        settings(),
        RecordingCallbacks {
            now: advancing_clock(),
            capture: || {
                captures += 1;

                Ok(Some(frame(captures)))
            },
        },
    )
    .unwrap();

    assert!(matches!(animation.ending, Ending::Requested));
    assert_eq!(captures, 5);
    let bytes = animation.output.into_inner();

    let frames: Vec<_> = Decoder::new(&bytes).unwrap().into_iter().collect();

    assert_eq!(frames.len(), 5);
    assert_eq!(frames.last().unwrap().timestamp(), 1_000);
}

#[test]
fn slow_first_capture_still_finishes_within_the_duration_limit() {
    let writer = WebpWriter::new(Cursor::new(Vec::new()), (2, 2), TEST_MAX_BYTES).unwrap();
    let (_sender, receiver) = mpsc::channel();
    let started = Instant::now();
    let elapsed = Cell::new(Duration::ZERO);
    let animation = record_frames(
        writer,
        &receiver,
        settings(),
        RecordingCallbacks {
            now: || started + elapsed.get(),
            capture: || {
                elapsed.set(Duration::from_secs(10));

                Ok(Some(vec![255; 16]))
            },
        },
    )
    .unwrap();
    let bytes = animation.output.into_inner();
    let frames: Vec<_> = Decoder::new(&bytes).unwrap().into_iter().collect();

    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].timestamp(), 1_000);
}

#[test]
fn temporary_recording_remains_readable_until_owned_file_is_dropped() {
    let mut writer =
        WebpWriter::new(tempfile::tempfile().unwrap(), (2, 2), TEST_MAX_BYTES).unwrap();

    writer.add_rgba(Some(frame(0)), 0).unwrap();
    let Finished {
        mut output, length, ..
    } = writer.finish(20).unwrap();
    let mut bytes = Vec::new();

    output.read_to_end(&mut bytes).unwrap();
    assert_eq!(length, u64::try_from(bytes.len()).unwrap());
    assert_eq!(Decoder::new(&bytes).unwrap().into_iter().count(), 1);
}

#[test]
fn frames_of_another_size_are_refused() {
    let huge = WebpWriter::new(Cursor::new(Vec::new()), (16_383, 16_383), TEST_MAX_BYTES);
    let mut writer = WebpWriter::new(Cursor::new(Vec::new()), (2, 2), TEST_MAX_BYTES).unwrap();

    assert!(huge.is_err());
    assert!(writer.add_rgba(Some(vec![0; 12]), 0).is_err());
    writer.add_rgba(Some(frame(0)), 0).unwrap();
    assert!(writer.add_rgba(Some(vec![0; 12]), 20).is_err());
}

/// Record while `capture` answers with the given frames, one after the other.
fn animation_of(frames: Vec<anyhow::Result<Option<Vec<u8>>>>) -> anyhow::Result<(Vec<u8>, Ending)> {
    let writer = WebpWriter::new(Cursor::new(Vec::new()), (2, 2), TEST_MAX_BYTES)?;
    let (_sender, receiver) = mpsc::channel();
    let mut frames = frames.into_iter();
    let recording = record_frames(
        writer,
        &receiver,
        settings(),
        RecordingCallbacks {
            now: advancing_clock(),
            capture: || frames.next().unwrap(),
        },
    )?;

    Ok((recording.output.into_inner(), recording.ending))
}

#[test]
fn a_frame_that_fails_later_keeps_everything_before_it() {
    for (last, reason) in [
        (
            Err(anyhow::anyhow!("the display is gone")),
            "the display is gone",
        ),
        (Ok(Some(vec![255; 4])), super::UNEXPECTED_FRAME_SIZE),
    ] {
        let (bytes, ending) =
            animation_of(vec![Ok(Some(frame(0))), Ok(Some(frame(1))), last]).unwrap();

        assert_eq!(Decoder::new(&bytes).unwrap().into_iter().count(), 2);
        assert!(
            matches!(&ending, Ending::Failed(error) if error.to_string() == reason),
            "{ending:?}"
        );
    }
}

#[test]
fn a_recording_without_a_single_frame_fails() {
    let error = animation_of(vec![Err(anyhow::anyhow!("the display is gone"))]).unwrap_err();

    assert_eq!(
        format!("{error:#}"),
        "failed to capture a recording frame: the display is gone"
    );
}

/// A drive with room for `capacity` bytes. The last write leaves a part of itself.
struct SmallDrive<F> {
    file: F,
    capacity: u64,
    /// Whether a change of what is there needs room as well, as on btrfs.
    copies_on_write: bool,
}

impl<F> Write for SmallDrive<F>
where
    F: Write + Seek,
{
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let position = self.file.stream_position()?;
        let taken = if self.copies_on_write {
            let end = self.file.seek(SeekFrom::End(0))?;

            self.file.seek(SeekFrom::Start(position))?;
            end
        } else {
            position
        };
        let room = usize::try_from(self.capacity.saturating_sub(taken))
            .unwrap()
            .min(bytes.len());

        if room == 0 && !bytes.is_empty() {
            return Err(ErrorKind::StorageFull.into());
        }

        self.file.write(&bytes[..room])
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<F> Seek for SmallDrive<F>
where
    F: Seek,
{
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(position)
    }
}

#[test]
fn a_full_drive_keeps_every_frame_before_it() {
    let two_frames = length_of([frame(0), frame(1)]);

    // The third frame gets a part of its header onto the drive, or nothing at all.
    for spare in [0, 9] {
        let drive = SmallDrive {
            file: Cursor::new(Vec::new()),
            capacity: two_frames + spare,
            copies_on_write: false,
        };
        let (_sender, receiver) = mpsc::channel();
        let mut number = 0;
        let recording = record_frames(
            WebpWriter::new(drive, (2, 2), TEST_MAX_BYTES).unwrap(),
            &receiver,
            RecordingSettings {
                max_seconds: 60,
                ..settings()
            },
            RecordingCallbacks {
                now: advancing_clock(),
                capture: || {
                    number += 1;

                    Ok(Some(frame(number - 1)))
                },
            },
        )
        .unwrap();
        let bytes = recording.output.file.into_inner();

        assert_eq!(recording.length, two_frames);
        assert_eq!(u64::try_from(bytes.len()).unwrap(), two_frames + spare);
        assert_eq!(
            Decoder::new(&bytes[..usize::try_from(two_frames).unwrap()])
                .unwrap()
                .into_iter()
                .count(),
            2
        );
        let Ending::Failed(error) = recording.ending else {
            panic!("{:?}", recording.ending);
        };

        assert_eq!(
            ended_early(&error, Path::new("Unsaved")),
            "The recording ended early: no space is left on the drive with Unsaved"
        );
    }
}

/// The drive takes neither another frame nor how long the file is.
#[test]
fn a_recording_that_a_full_drive_cannot_complete_waits_for_the_next_start() {
    const NO_ROOM: &str = "no space is left on the drive with";

    let two_frames = length_of([frame(0), frame(1)]);

    for (capacity, shown, files, frames) in [
        (two_frames, u8::MAX, 1, 2),
        (two_frames + 9, u8::MAX, 1, 2),
        // The display is gone before another frame finds the drive full.
        (two_frames, 2, 1, 2),
        // The next start sees that not even the first frame is complete.
        (HEADER_BYTES + 9, u8::MAX, 1, 0),
        (HEADER_BYTES, u8::MAX, 0, 0),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let folder = profile.path().join("Unsaved");
        let (file, draft) = draft::create(&folder, "a desktop-recording.webp").unwrap();
        let drive = SmallDrive {
            file,
            capacity,
            copies_on_write: true,
        };
        let (_sender, receiver) = mpsc::channel();
        let mut number = 0;
        let error = record_frames(
            WebpWriter::new(drive, (2, 2), TEST_MAX_BYTES).unwrap(),
            &receiver,
            RecordingSettings {
                max_seconds: 60,
                ..settings()
            },
            RecordingCallbacks {
                now: advancing_clock(),
                capture: || {
                    number += 1;
                    anyhow::ensure!(number <= shown, "the display is gone");

                    Ok(Some(frame(number - 1)))
                },
            },
        )
        .err()
        .unwrap();
        let told = leave(draft, RecordingFormat::Webp, error, &folder).to_string();

        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), files);
        assert_eq!(told.contains(NO_ROOM), files == 1, "{told}");

        let mut found = draft::recover(&folder);

        assert_eq!(found.len(), usize::from(frames > 0));

        if let Some(recording) = found.first_mut() {
            let saved = recording.move_generated(profile.path()).unwrap();
            let bytes = std::fs::read(saved).unwrap();

            assert_eq!(Decoder::new(&bytes).unwrap().into_iter().count(), frames);
        }

        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }
}

#[test]
fn a_recording_that_cannot_be_completed_keeps_its_file() {
    let folder = tempfile::tempdir().unwrap();
    let (_sender, receiver) = mpsc::channel();
    let mut clock = advancing_clock();
    let captures = Cell::new(0);
    // A WebP cannot show a frame for five hours, not even as its last one.
    let error = record_in(
        folder.path(),
        (2, 2),
        &receiver,
        "a desktop",
        RecordingSettings {
            max_seconds: 24 * 60 * 60,
            ..settings()
        },
        RecordingCallbacks {
            now: || {
                let hours = if captures.get() < 3 { 0 } else { 5 };

                clock() + Duration::from_secs(hours * 60 * 60)
            },
            capture: || {
                captures.set(captures.get() + 1);

                Ok(Some(frame(captures.get())))
            },
        },
    )
    .err()
    .unwrap();

    assert_eq!(
        error.to_string(),
        "The recording could not be completed: recording frame duration is too long. Quit ShareR \
         and start it again to save what there is of it"
    );

    let mut found = draft::recover(folder.path());

    assert_eq!(found.len(), 1);

    let saved = found[0].move_generated(folder.path()).unwrap();
    let bytes = std::fs::read(saved).unwrap();

    assert_eq!(Decoder::new(&bytes).unwrap().into_iter().count(), 3);
}

#[test]
fn a_canceled_recording_leaves_no_file() {
    let folder = tempfile::tempdir().unwrap();
    let (sender, receiver) = mpsc::channel();

    sender.send(()).unwrap();
    let result = record_in(
        folder.path(),
        (2, 2),
        &receiver,
        "a desktop",
        settings(),
        RecordingCallbacks {
            now: advancing_clock(),
            capture: || Ok(Some(frame(0))),
        },
    );

    assert!(result.is_err_and(|error| error.is::<Canceled>()));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

/// The user has to make room there, and the captures can be on another drive.
#[test]
fn a_recording_that_fills_a_drive_names_its_own_folder_there() {
    let profile = tempfile::tempdir().unwrap();
    let [usable, blocked] = ["Unsaved", "file"].map(|name| profile.path().join(name));

    std::fs::write(&blocked, "").unwrap();

    for (folder, place) in [
        (&usable, usable.clone()),
        // Nothing can be written there, so the recording goes where the system has room for it.
        (&blocked, std::env::temp_dir()),
    ] {
        let (_sender, receiver) = mpsc::channel();
        let full = std::io::Error::from(ErrorKind::StorageFull);
        let mut frames = [Ok(Some(frame(0))), Err(full)].into_iter();
        let recorded = record_in(
            folder,
            (2, 2),
            &receiver,
            "a desktop",
            settings(),
            RecordingCallbacks {
                now: advancing_clock(),
                capture: || Ok(frames.next().unwrap()?),
            },
        )
        .unwrap();
        let warning = recorded.warning.unwrap();

        assert!(
            warning.ends_with(&format!("the drive with {}", place.display())),
            "{warning}"
        );
    }
}

/// Takes every third frame, like an encoder that is too slow.
struct Busy(u32);

impl FrameWriter for Busy {
    type Output = ();

    fn dimensions(&self) -> (u32, u32) {
        (2, 2)
    }

    fn add_rgba(&mut self, _image: Option<Vec<u8>>, _timestamp: i32) -> anyhow::Result<Added> {
        self.0 += 1;

        Ok(if self.0 % 3 == 1 {
            Added::Kept
        } else {
            Added::Skipped
        })
    }

    fn finish(self, _timestamp: i32) -> anyhow::Result<Finished<()>> {
        Ok(Finished {
            output: (),
            length: 1,
            ending: Ending::Requested,
        })
    }
}

#[test]
fn only_frames_that_the_recording_shows_count_for_its_pace() {
    let (_sender, receiver) = mpsc::channel();
    let animation = record_frames(
        Busy(0),
        &receiver,
        RecordingSettings {
            max_seconds: 9,
            ..settings()
        },
        RecordingCallbacks {
            now: advancing_clock(),
            capture: || Ok(Some(frame(0))),
        },
    )
    .unwrap();

    // The clock allows for 15 frames in this time.
    assert_eq!(animation.pace.duration, Duration::from_secs(9));
    assert_eq!(animation.pace.frames, 15);
}

#[test]
fn a_recording_that_is_clearly_too_slow_says_so() {
    for (frames, seconds, warning) in [
        (300, 10, None),
        (226, 10, None),
        (
            124,
            10,
            Some("Recorded at 12 instead of 30 fps. A smaller region is faster"),
        ),
        (
            1,
            10,
            Some("Recorded at 1 instead of 30 fps. A smaller region is faster"),
        ),
        // The first frames of a recording take longer than the rest.
        (4, 1, None),
        (0, 0, None),
    ] {
        let pace = Pace {
            frames,
            duration: Duration::from_secs(seconds),
        };

        assert_eq!(pace.warning(30).as_deref(), warning, "{pace:?}");
    }
}

/// Writes the same few bytes for every recording.
struct Stub;

impl FrameWriter for Stub {
    type Output = File;

    fn dimensions(&self) -> (u32, u32) {
        (2, 2)
    }

    fn add_rgba(&mut self, _image: Option<Vec<u8>>, _timestamp: i32) -> anyhow::Result<Added> {
        Ok(Added::Kept)
    }

    fn finish(self, _timestamp: i32) -> anyhow::Result<Finished<File>> {
        let mut output = tempfile::tempfile()?;

        output.write_all(b"a video")?;

        Ok(Finished {
            output,
            length: 7,
            ending: Ending::Requested,
        })
    }
}

#[test]
fn a_video_shows_its_first_frame_in_the_lists() {
    // A WebP needs no cover, because everything that shows pictures shows its first frame.
    for (format, name, has_cover) in [
        (RecordingFormat::Mp4, "a desktop-recording.mp4", true),
        (RecordingFormat::Webp, "a desktop-recording.webp", false),
    ] {
        let (_sender, receiver) = mpsc::channel();
        let mut frames = [None, Some([200, 90, 30, 255]), Some([0, 0, 255, 255])].into_iter();
        let mut recording = record(
            Stub,
            Path::new("Unsaved"),
            &receiver,
            "a desktop",
            RecordingSettings {
                format,
                ..settings()
            },
            RecordingCallbacks {
                now: advancing_clock(),
                capture: || Ok(frames.next().flatten().map(|color| color.repeat(4))),
            },
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let saved = recording
            .payload
            .save_generated_copy(directory.path())
            .unwrap();
        let cover = cover::read(&mut File::open(&saved).unwrap()).unwrap();

        assert!(std::fs::read(&saved).unwrap().starts_with(b"a video"));
        assert_eq!(recording.payload.filename, name);
        assert_eq!(cover.is_some(), has_cover);

        if let Some(cover) = cover {
            let still = image::load_from_memory(&cover.still).unwrap().into_rgb8();
            let [red, _, blue] = still.get_pixel(1, 1).0;

            assert_eq!(cover.extent, (2, 2));
            assert!(
                red > 150 && blue < 80,
                "the first frame is orange: {still:?}"
            );
        }
    }
}

/// The computer is shut down before a slow drive has all of it.
#[test]
fn a_finished_recording_waits_for_the_next_start_until_it_is_saved() {
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("Unsaved");
    let (_sender, receiver) = mpsc::channel();
    let mut number = 0;
    let recorded = record_in(
        &folder,
        (2, 2),
        &receiver,
        "a desktop",
        settings(),
        RecordingCallbacks {
            now: advancing_clock(),
            capture: || {
                number += 1;

                Ok(Some(frame(number)))
            },
        },
    )
    .unwrap();
    let length = recorded.payload.len();

    drop(recorded);
    let mut found = draft::recover(&folder);
    let recording = found.first_mut().unwrap();

    assert_eq!(recording.filename, "a desktop-recording.webp");
    assert_eq!(recording.mime, "image/webp");
    assert_eq!(recording.len(), length);

    let captures = tempfile::tempdir().unwrap();
    let saved = recording.move_generated(captures.path()).unwrap();

    assert_eq!(std::fs::metadata(saved).unwrap().len(), length);
    assert!(draft::recover(&folder).is_empty(), "it is saved only once");
}
