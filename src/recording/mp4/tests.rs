#[cfg(windows)]
use std::{
    io::{Seek as _, SeekFrom},
    process::{Child, Stdio},
    sync::{Arc, atomic::AtomicU64},
};

use std::{
    fs::File,
    io::{Cursor, Write as _},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use super::{
    IDLE, MAX_DIAGNOSTIC_BYTES, Mp4Writer, Queue, complete_length, diagnostic_tail, is_stuck,
};

use crate::recording::{
    Added, Ending, FrameWriter, RecordingCallbacks, RecordingSettings, add_cover, cover, draft,
    record_frames,
};
use sharer::{
    config::{CaptureResolution, RecordingFormat},
    upload::UploadPayload,
};

const TEST_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// Keep a finished recording under a name, for tools that open files.
///
/// Whatever `FFmpeg` has written, it may go out without a question about metadata.
fn save(output: File, length: u64, directory: &Path) -> (UploadPayload, PathBuf) {
    let mut payload = UploadPayload::from_reader(
        output,
        length,
        "test-recording.mp4".into(),
        "video/mp4".into(),
    );
    let saved = payload.save_generated_copy(directory).unwrap();

    UploadPayload::from_path(&saved)
        .unwrap()
        .remove_exif()
        .unwrap();

    (payload, saved)
}

fn assert_decodable(path: &Path) {
    output_of("ffmpeg", &["-xerror", "-i"], path, &["-f", "null", "-"]);
}

/// Run a tool of `FFmpeg` on a file, and return what it prints.
fn output_of(tool: &str, before: &[&str], file: &Path, after: &[&str]) -> Vec<u8> {
    let output = Command::new(tool)
        .args(["-v", "error"])
        .args(before)
        .arg(file)
        .args(after)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    output.stdout
}

#[test]
fn diagnostics_keep_only_a_bounded_tail() {
    let mut messages = vec![b'a'; MAX_DIAGNOSTIC_BYTES * 10];

    messages.extend_from_slice(b"last encoder error");
    let diagnostic = diagnostic_tail(Cursor::new(messages));

    assert_eq!(diagnostic.len(), MAX_DIAGNOSTIC_BYTES);
    assert!(diagnostic.ends_with("last encoder error"));
}

#[test]
fn a_frame_that_a_busy_encoder_missed_is_sent_when_nothing_changes_after_it() {
    let (sender, receiver) = mpsc::sync_channel(1);
    let mut queue = Queue {
        sender,
        missed: None,
    };

    assert_eq!(queue.offer(Some(vec![1])), Some(Added::Kept));
    assert_eq!(queue.offer(Some(vec![2])), Some(Added::Skipped));
    assert_eq!(queue.offer(Some(vec![3])), Some(Added::Skipped));
    assert_eq!(queue.offer(None), Some(Added::Kept));
    assert_eq!(receiver.try_recv(), Ok(Some(vec![1])));

    // The desktop stands still from here on, and the video has to show how it looks.
    assert_eq!(queue.offer(None), Some(Added::Kept));
    assert_eq!(receiver.try_recv(), Ok(Some(vec![3])));
    assert_eq!(queue.offer(None), Some(Added::Kept));
    assert_eq!(receiver.try_recv(), Ok(None));

    drop(receiver);
    assert_eq!(queue.offer(Some(vec![4])), None);
}

#[test]
fn only_a_frame_that_is_not_taken_counts_as_a_stuck_encoder() {
    assert!(!is_stuck(IDLE, 12), "nothing was captured for 12 seconds");
    assert!(!is_stuck(3, 12));
    assert!(is_stuck(2, 12));
}

#[test]
#[ignore = "requires FFmpeg with libx264 on PATH"]
fn a_pause_between_two_frames_does_not_end_the_recording() {
    let mut writer =
        Mp4Writer::new(tempfile::tempfile().unwrap(), (64, 48), 30, TEST_MAX_BYTES).unwrap();
    let frame = || Some(vec![120; 64 * 48 * 4]);

    writer.add_rgba(frame(), 0).unwrap();
    thread::sleep(Duration::from_millis(500));
    // The capture has stood still for longer than FFmpeg may take for one frame.
    writer.started -= Duration::from_secs(12);
    assert_eq!(writer.add_rgba(frame(), 0).unwrap(), Added::Kept);
    assert!(matches!(
        writer.finish(1).unwrap().ending,
        Ending::Requested
    ));
}

#[cfg(unix)]
#[test]
#[ignore = "requires FFmpeg with libx264 on PATH"]
fn an_encoder_that_stops_in_a_frame_ends_the_recording() {
    use rustix::process::{Pid, Signal, kill_process};

    let mut writer = Mp4Writer::new(
        tempfile::tempfile().unwrap(),
        (640, 480),
        30,
        TEST_MAX_BYTES,
    )
    .unwrap();
    // A pipe holds less than this, so the frame waits until FFmpeg reads.
    let frame = || Some(vec![120; 640 * 480 * 4]);

    kill_process(Pid::from_child(&writer.child), Signal::STOP).unwrap();
    assert_eq!(writer.add_rgba(frame(), 0).unwrap(), Added::Kept);
    thread::sleep(Duration::from_millis(500));
    writer.started -= Duration::from_secs(12);
    let error = writer.add_rgba(frame(), 0).unwrap_err();

    assert!(error.to_string().contains("stopped accepting"), "{error}");
}

#[cfg(windows)]
#[test]
fn the_program_that_ends_ffmpeg_comes_from_windows() {
    for root in [r"C:\Windows", r"D:\WinNT"] {
        let program = super::taskkill(Some(root.into())).unwrap();

        assert!(program.is_absolute());
        assert_eq!(program, Path::new(root).join(r"System32\taskkill.exe"));
    }

    assert!(
        super::taskkill(std::env::var_os("SystemRoot"))
            .unwrap()
            .is_file()
    );
    assert_eq!(super::taskkill(None), None);
    assert_eq!(super::taskkill(Some("Windows".into())), None);
}

/// A launcher like the shims of Scoop. What it starts takes its pipes along, and waits.
#[cfg(windows)]
fn launcher() -> Child {
    use std::os::windows::process::CommandExt as _;

    Command::new("cmd")
        .args(["/C", "cmd", "/C", "pause"])
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[cfg(windows)]
#[test]
fn a_launcher_and_its_encoder_are_over_only_if_they_have_ended() {
    let system_root = || std::env::var_os("SystemRoot");
    let nowhere = tempfile::tempdir().unwrap();
    let mut child = launcher();
    let _input = child.stdin.take();
    let stderr = child.stderr.take().unwrap();

    assert!(!super::end_tree(None, &mut child));
    assert!(!super::end_tree(Some(nowhere.path().into()), &mut child));
    assert_eq!(child.try_wait().unwrap(), None);
    assert!(super::end_tree(system_root(), &mut child));
    // The encoder would keep this pipe open.
    diagnostic_tail(stderr);
    child.wait().unwrap();
    assert!(
        super::end_tree(system_root(), &mut child),
        "taskkill does not find it any more"
    );
}

/// Windows cannot end the encoder here, which still has the file and the pipes.
#[cfg(windows)]
#[test]
fn an_encoder_that_nobody_can_end_keeps_its_file_and_holds_nobody_up() {
    const INSIDE: &str = "SHARER_TEST_WITHOUT_TASKKILL";
    const PLACE: u64 = 3;

    if std::env::var_os(INSIDE).is_none() {
        let nowhere = tempfile::tempdir().unwrap();
        let name = thread::current().name().unwrap().to_owned();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name])
            .env(INSIDE, "yes")
            .env("SystemRoot", nowhere.path())
            .status()
            .unwrap();

        assert!(status.success());

        return;
    }

    let mut child = launcher();
    // It waits until this is closed.
    let input = child.stdin.take();
    let stderr = child.stderr.take().unwrap();
    let mut output = tempfile::tempfile().unwrap();
    let mut encoder_output = output.try_clone().unwrap();

    output.write_all(&mp4_box(*b"mdat", 100)).unwrap();
    output.seek(SeekFrom::Start(PLACE)).unwrap();
    let writer = Mp4Writer {
        dimensions: (64, 48),
        child,
        input: None,
        writer: None,
        diagnostic: Some(thread::spawn(move || diagnostic_tail(stderr))),
        output: Some(output),
        started: Instant::now(),
        writing_since: Arc::new(AtomicU64::new(IDLE)),
        file_limit: TEST_MAX_BYTES,
    };
    let error = writer.finish(1).err().unwrap();

    assert!(error.to_string().contains("timed out"), "{error}");
    assert_eq!(encoder_output.stream_position().unwrap(), PLACE);
    drop(input);
}

/// One box of an MP4 file with a body of the given size.
fn mp4_box(kind: [u8; 4], body: u32) -> Vec<u8> {
    let mut bytes = (body + 8).to_be_bytes().to_vec();

    bytes.extend_from_slice(&kind);
    bytes.resize(usize::try_from(body + 8).unwrap(), 0);
    bytes
}

#[test]
fn a_cut_file_ends_after_its_last_complete_fragment() {
    let whole = [
        mp4_box(*b"ftyp", 16),
        mp4_box(*b"moov", 40),
        mp4_box(*b"moof", 24),
        mp4_box(*b"mdat", 100),
        mp4_box(*b"moof", 24),
        mp4_box(*b"mdat", 200),
    ]
    .concat();
    let first = u64::try_from(24 + 48 + 32 + 108).unwrap();
    let second = u64::try_from(whole.len()).unwrap();
    let complete = |bytes: usize, most: u64| {
        let mut file = tempfile::tempfile().unwrap();

        file.write_all(&whole[..bytes]).unwrap();
        complete_length(&mut file, most).unwrap()
    };

    assert_eq!(complete(whole.len(), u64::MAX), second);
    assert_eq!(complete(whole.len() - 1, u64::MAX), first);
    assert_eq!(complete(whole.len(), second - 1), first);
    // The index of the second fragment is there, and its pictures are not.
    assert_eq!(complete(whole.len() - 203, u64::MAX), first);
    assert_eq!(complete(100, u64::MAX), 0, "nothing can be played");
    assert_eq!(complete(0, u64::MAX), 0);
}

#[test]
#[ignore = "requires FFmpeg with libx264 on PATH"]
fn ffmpeg_that_dies_leaves_the_complete_fragments() {
    let mut writer =
        Mp4Writer::new(tempfile::tempfile().unwrap(), (64, 48), 30, TEST_MAX_BYTES).unwrap();

    for _ in 0..90 {
        assert_ne!(
            writer.add_rgba(Some(vec![120; 64 * 48 * 4]), 0).unwrap(),
            Added::Full
        );
        thread::sleep(Duration::from_millis(33));
    }

    writer.child.kill().unwrap();
    let recording = writer.finish(1).unwrap();

    assert!(matches!(recording.ending, Ending::Failed(_)));
    let directory = tempfile::tempdir().unwrap();
    let (_payload, saved) = save(recording.output, recording.length, directory.path());

    assert_decodable(&saved);
}

#[test]
#[ignore = "requires FFmpeg with libx264 and ffprobe on PATH"]
fn slow_capture_produces_a_playable_mp4_with_elapsed_timing() {
    check_timing(|| true);
}

#[test]
#[ignore = "requires FFmpeg with libx264 and ffprobe on PATH"]
fn a_desktop_without_changes_is_recorded_for_as_long_as_it_was() {
    let mut changes = std::iter::once(true).chain(std::iter::repeat(false));

    check_timing(|| changes.next().unwrap());
}

/// Record for a second, with a new frame every tenth of it if something has changed.
fn check_timing(mut has_changed: impl FnMut() -> bool) {
    let dimensions = (65, 49);
    let writer = Mp4Writer::new(
        tempfile::tempfile().unwrap(),
        dimensions,
        30,
        TEST_MAX_BYTES,
    )
    .unwrap();
    let (_sender, receiver) = mpsc::channel();
    let started = Instant::now();
    let mut recording = record_frames(
        writer,
        &receiver,
        RecordingSettings {
            frames_per_second: 30,
            max_bytes: TEST_MAX_BYTES,
            max_seconds: 1,
            capture_resolution: CaptureResolution::Native,
            shows_pointer: true,
            format: RecordingFormat::Mp4,
        },
        RecordingCallbacks {
            now: Instant::now,
            capture: || {
                thread::sleep(Duration::from_millis(100));
                Ok(has_changed()
                    .then(|| vec![255; usize::try_from(dimensions.0 * dimensions.1 * 4).unwrap()]))
            },
        },
    )
    .unwrap();

    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(matches!(recording.ending, Ending::Requested));
    let first = cover::reduced(&[255; 65 * 49 * 4], dimensions).unwrap();

    // Every tool below has to read the file as if it had no cover.
    add_cover(&mut recording, &first, dimensions, TEST_MAX_BYTES).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (payload, saved) = save(recording.output, recording.length, directory.path());
    let metadata = output_of(
        "ffprobe",
        &[
            "-count_frames",
            "-show_entries",
            "stream=codec_name,width,height,nb_read_frames:format=duration",
            "-of",
            "json",
        ],
        &saved,
        &[],
    );
    let metadata: serde_json::Value = serde_json::from_slice(&metadata).unwrap();
    let stream = &metadata["streams"][0];

    assert_eq!(stream["codec_name"], "h264");
    assert_eq!(stream["width"], 66);
    assert_eq!(stream["height"], 50);
    let duration: f64 = metadata["format"]["duration"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let frames: u32 = stream["nb_read_frames"].as_str().unwrap().parse().unwrap();

    assert!(
        (0.7..1.6).contains(&duration),
        "unexpected playback duration: {duration}"
    );
    assert!(
        (5..20).contains(&frames),
        "unexpected frame count: {frames}"
    );
    assert_decodable(&saved);
    assert_eq!(std::fs::metadata(&saved).unwrap().len(), recording.length);
    assert_eq!(payload.mime, "video/mp4");
    let cover = cover::read(&mut File::open(&saved).unwrap())
        .unwrap()
        .unwrap();

    assert_eq!(cover.extent, (66, 50));
    assert_eq!(cover.duration, recording.pace.duration);
}

#[test]
#[ignore = "requires FFmpeg with libx264 on PATH"]
fn a_recording_that_has_just_begun_is_removed_after_a_kill() {
    let folder = tempfile::tempdir().unwrap();
    let (output, draft) = draft::create(folder.path(), "recording.mp4").unwrap();
    let mut writer = Mp4Writer::new(output, (64, 48), 30, TEST_MAX_BYTES).unwrap();

    assert_eq!(
        writer.add_rgba(Some(vec![255; 64 * 48 * 4]), 0).unwrap(),
        Added::Kept
    );
    // Nobody is left who could tidy up.
    std::mem::forget(draft);
    drop(writer);
    assert!(draft::recover(folder.path()).is_empty());
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
#[ignore = "requires FFmpeg with libx264 and ffprobe on PATH"]
fn a_running_recording_outlives_a_kill_up_to_its_last_complete_fragment() {
    let folder = tempfile::tempdir().unwrap();
    let (output, draft) = draft::create(folder.path(), "recording.mp4").unwrap();
    let mut writer = Mp4Writer::new(output, (64, 48), 30, TEST_MAX_BYTES).unwrap();
    let path = draft.as_deref().unwrap().to_owned();

    for step in 0..100_u8 {
        writer.add_rgba(Some(vec![step; 64 * 48 * 4]), 0).unwrap();
        thread::sleep(Duration::from_millis(33));
    }

    std::mem::forget(draft);
    drop(writer);
    let whole = std::fs::read(&path).unwrap();
    let ends = (1..=whole.len())
        .filter(|end| {
            complete_length(&mut Cursor::new(&whole[..*end]), u64::MAX).unwrap()
                == u64::try_from(*end).unwrap()
        })
        .collect::<Vec<_>>();
    let mut most = 0;

    assert!(ends.len() >= 2, "{ends:?}");

    // The file ends wherever the last write had come to.
    for (count, end) in (1..).zip(&ends) {
        for place in [end - 1, *end, end + 5, end + 60] {
            std::fs::write(&path, &whole[..place.min(whole.len())]).unwrap();
            let mut found = draft::recover(folder.path());
            let complete = if place < *end { count - 1 } else { count };

            assert_eq!(found.len(), usize::from(complete > 0));

            if let Some(mut recording) = found.pop() {
                let saved = recording.save_generated_copy(folder.path()).unwrap();
                let frames = output_of(
                    "ffprobe",
                    &[
                        "-count_frames",
                        "-show_entries",
                        "stream=nb_read_frames",
                        "-of",
                        "csv=p=0",
                    ],
                    &saved,
                    &[],
                );
                let frames = String::from_utf8(frames)
                    .unwrap()
                    .trim()
                    .parse::<u32>()
                    .unwrap();

                assert_decodable(&saved);
                assert!(frames >= most, "{frames} frames after {most}");
                most = frames;
                std::fs::remove_file(saved).unwrap();
            }

            assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
        }
    }

    assert!(most > 30, "{most} frames of more than three seconds");
}

#[test]
#[ignore = "requires FFmpeg with libx264 and ffprobe on PATH"]
fn players_are_told_which_colors_the_numbers_mean() {
    const COLORS: [[u8; 4]; 4] = [
        [230, 0, 40, 255],
        [0, 200, 60, 255],
        [20, 60, 230, 255],
        [240, 200, 0, 255],
    ];
    let (width, height) = (256, 64);
    let row = COLORS.map(|color| color.repeat(width / 4)).concat();
    let mut writer =
        Mp4Writer::new(tempfile::tempfile().unwrap(), (256, 64), 30, TEST_MAX_BYTES).unwrap();

    for _ in 0..5 {
        writer.add_rgba(Some(row.repeat(height)), 0).unwrap();
        thread::sleep(Duration::from_millis(33));
    }

    let recording = writer.finish(1).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (_payload, saved) = save(recording.output, recording.length, directory.path());
    let tags = output_of(
        "ffprobe",
        &[
            "-show_entries",
            "stream=color_range,color_space,color_transfer,color_primaries",
            "-of",
            "json",
        ],
        &saved,
        &[],
    );
    let tags: serde_json::Value = serde_json::from_slice(&tags).unwrap();
    let stream = &tags["streams"][0];

    assert_eq!(stream["color_range"], "tv");
    assert_eq!(stream["color_space"], "bt709");
    assert_eq!(stream["color_transfer"], "iec61966-2-1");
    assert_eq!(stream["color_primaries"], "bt709");

    // The numbers have to be what the tags promise.
    let picture = output_of(
        "ffmpeg",
        &["-i"],
        &saved,
        &[
            "-frames:v",
            "1",
            "-vf",
            "scale=in_color_matrix=bt709:in_range=tv",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ],
    );

    for (index, color) in COLORS.iter().enumerate() {
        let pixel = (height / 2 * width + index * width / 4 + width / 8) * 3;
        let shown = &picture[pixel..pixel + 3];

        assert!(
            shown
                .iter()
                .zip(color)
                .all(|(shown, real)| shown.abs_diff(*real) <= 6),
            "{shown:?} instead of {color:?}"
        );
    }
}

#[test]
#[ignore = "requires FFmpeg with libx264 on PATH"]
fn early_capture_failure_terminates_ffmpeg() {
    let writer =
        Mp4Writer::new(tempfile::tempfile().unwrap(), (64, 48), 30, TEST_MAX_BYTES).unwrap();
    let (_sender, receiver) = mpsc::channel();
    let started = Instant::now();
    let result = record_frames(
        writer,
        &receiver,
        RecordingSettings {
            frames_per_second: 30,
            max_bytes: TEST_MAX_BYTES,
            max_seconds: 1,
            capture_resolution: CaptureResolution::Native,
            shows_pointer: true,
            format: RecordingFormat::Mp4,
        },
        RecordingCallbacks {
            now: Instant::now,
            capture: || anyhow::bail!("capture failed"),
        },
    );

    assert!(result.is_err());
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
#[ignore = "requires FFmpeg with libx264 on PATH"]
fn stopping_immediately_still_finishes_the_first_frame() {
    let writer =
        Mp4Writer::new(tempfile::tempfile().unwrap(), (64, 48), 30, TEST_MAX_BYTES).unwrap();
    let (sender, receiver) = mpsc::channel();
    let mut captures = 0;
    let recording = record_frames(
        writer,
        &receiver,
        RecordingSettings {
            frames_per_second: 30,
            max_bytes: TEST_MAX_BYTES,
            max_seconds: 60,
            capture_resolution: CaptureResolution::Native,
            shows_pointer: true,
            format: RecordingFormat::Mp4,
        },
        RecordingCallbacks {
            now: Instant::now,
            capture: || {
                captures += 1;

                // Nothing is kept of a frame that is taken while somebody stops it.
                if captures == 2 {
                    sender.send(()).unwrap();
                }

                Ok(Some(vec![255; 64 * 48 * 4]))
            },
        },
    )
    .unwrap();

    assert_eq!(captures, 2);
    assert!(recording.length > 0);
    let mut writer =
        Mp4Writer::new(tempfile::tempfile().unwrap(), (64, 48), 30, TEST_MAX_BYTES).unwrap();

    assert!(writer.add_rgba(Some(vec![0; 3]), 0).is_err());
}

#[test]
#[ignore = "requires FFmpeg with libx264 on PATH"]
fn file_limit_finishes_a_playable_partial_recording() {
    let max_bytes = 2 * 1024 * 1024;
    let writer = Mp4Writer::new(tempfile::tempfile().unwrap(), (256, 256), 30, max_bytes).unwrap();
    let (_sender, receiver) = mpsc::channel();
    let mut random = 1_u32;
    let recording = record_frames(
        writer,
        &receiver,
        RecordingSettings {
            frames_per_second: 30,
            max_bytes,
            max_seconds: 10,
            capture_resolution: CaptureResolution::Native,
            shows_pointer: true,
            format: RecordingFormat::Mp4,
        },
        RecordingCallbacks {
            now: Instant::now,
            capture: || {
                let mut frame = vec![0; 256 * 256 * 4];

                for pixel in frame.as_chunks_mut::<4>().0 {
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    pixel.copy_from_slice(&random.to_le_bytes());
                    pixel[3] = 255;
                }

                Ok(Some(frame))
            },
        },
    )
    .unwrap();

    assert!(matches!(recording.ending, Ending::FileLimit));
    assert!(recording.length >= 1024 * 1024);
    assert!(recording.length <= max_bytes);
    let directory = tempfile::tempdir().unwrap();
    let (_payload, saved) = save(recording.output, recording.length, directory.path());

    assert_decodable(&saved);
}

#[cfg(windows)]
#[test]
#[ignore = "captures a live desktop region; requires FFmpeg with libx264 and an interactive Windows session"]
fn live_desktop_capture_saves_a_playable_mp4() {
    use sharer::capture::{NormalizedRegion, freeze_displays};

    let screens = freeze_displays().unwrap();
    let region = screens
        .first()
        .unwrap()
        .chosen_region(NormalizedRegion::new([0.05, 0.05, 0.2, 0.2]))
        .unwrap();

    drop(screens);
    let (_sender, receiver) = mpsc::channel();
    let mut recorded = crate::recording::capture_region(
        &region,
        &receiver,
        "desktop-smoke",
        RecordingSettings {
            frames_per_second: 30,
            max_bytes: TEST_MAX_BYTES,
            max_seconds: 10,
            capture_resolution: CaptureResolution::Native,
            shows_pointer: true,
            format: RecordingFormat::Mp4,
        },
        Instant::now,
    )
    .unwrap();

    assert_eq!(recorded.payload.filename, "desktop-smoke-recording.mp4");
    assert_eq!(recorded.payload.mime, "video/mp4");
    assert!(recorded.warning.is_none());
    let directory = tempfile::tempdir().unwrap();
    let saved = recorded
        .payload
        .save_generated_copy(directory.path())
        .unwrap();

    assert_decodable(&saved);
}
