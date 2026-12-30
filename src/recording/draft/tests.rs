use std::{
    fs,
    io::{self, Write as _},
    path::Path,
};

use sharer::config::RecordingFormat;

use super::{create, create_named, finish, leave, recover};

const FRAMES: &[u8] = b"frames";
const NAME: &str = "report-2.0-recording.webp";
/// The shortest video of which something can be seen.
const FRAGMENT: &[u8] = b"\0\0\0\x08ftyp\0\0\0\x08moov\0\0\0\x08moof\0\0\0\x09mdat!";

fn names_in(folder: &Path) -> Vec<String> {
    let mut names = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();

    names.sort();
    names
}

/// Write a recording, and let the program end without another word.
fn leave_behind(folder: &Path) {
    let (mut file, draft) = create(folder, NAME).unwrap();

    file.write_all(FRAMES).unwrap();
    drop(finish(draft.unwrap()).unwrap());
}

/// Let the program end while it writes a recording.
fn break_off(folder: &Path, filename: &str, content: &[u8]) {
    let (mut file, draft) = create(folder, filename).unwrap();

    file.write_all(content).unwrap();
    std::mem::forget(draft);
}

#[test]
fn only_recordings_that_show_something_are_taken_up() {
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("Unsaved");

    leave_behind(&folder);
    leave_behind(&folder);
    break_off(&folder, NAME, b"");
    break_off(&folder, NAME, b"RIFF");
    break_off(
        &folder,
        "recording.mp4",
        b"\0\0\0\x08ftyp\0\0\0\x08moov\0\0",
    );
    fs::write(folder.join(".DS_Store"), "").unwrap();
    assert_eq!(names_in(&folder).len(), 6);

    let found = recover(&folder);

    assert_eq!(found.len(), 2);

    for recording in found {
        assert_eq!(recording.filename, NAME);
        assert_eq!(recording.len(), FRAMES.len() as u64);
        recording.discard();
    }

    assert_eq!(names_in(&folder), [".DS_Store"]);
}

#[test]
fn an_unfinished_recording_is_taken_up_only_once() {
    let folder = tempfile::tempdir().unwrap();

    // Many of them, so that the system has a reason to list one twice.
    for _ in 0..200 {
        break_off(
            folder.path(),
            "recording.mp4",
            &[FRAGMENT, b"\0\0\0\x08mo"].concat(),
        );
    }

    let found = recover(folder.path());

    assert_eq!(found.len(), 200);
    assert!(
        found
            .iter()
            .all(|recording| recording.filename == "recording.mp4"
                && recording.mime == "video/mp4"
                && recording.len() == u64::try_from(FRAGMENT.len()).unwrap())
    );
    // Until they are saved, another start finds the same.
    drop(found);
    assert_eq!(recover(folder.path()).len(), 200);
    assert_eq!(names_in(folder.path()).len(), 200);
}

#[test]
fn a_recording_that_is_given_up_goes_away() {
    let folder = tempfile::tempdir().unwrap();
    let (file, draft) = create(folder.path(), NAME).unwrap();

    assert_eq!(names_in(folder.path()).len(), 1);
    drop((file, draft));
    assert_eq!(names_in(folder.path()), [""; 0]);
}

#[test]
fn only_a_recording_that_may_show_something_is_left_to_the_next_start() {
    let folder = tempfile::tempdir().unwrap();
    let without_pictures = &FRAGMENT[..16];

    for (format, content, stays) in [
        (RecordingFormat::Webp, [0; 44].as_slice(), false),
        (RecordingFormat::Webp, &[0; 45], true),
        (RecordingFormat::Mp4, b"", false),
        (RecordingFormat::Mp4, without_pictures, false),
        (RecordingFormat::Mp4, FRAGMENT, true),
    ] {
        let (mut file, draft) = create(folder.path(), NAME).unwrap();
        let draft = draft.unwrap();
        let path = draft.to_path_buf();

        file.write_all(content).unwrap();
        drop(file);

        assert_eq!(leave(draft, format), stays, "{content:?}");
        assert_eq!(path.exists(), stays, "{content:?}");
    }
}

/// A window can have an emoji in its title that a Mac does not know yet.
#[test]
fn a_recording_whose_name_is_refused_outlives_the_program_under_another_one() {
    // No system takes one that is this long.
    let refused = format!("{}.mp4", "a".repeat(300));
    let folder = tempfile::tempdir().unwrap();
    let error = create_named(folder.path(), &refused).unwrap_err();

    // Rust has no kind of error for such an emoji. A Mac says it only with this number.
    assert!(
        error
            .downcast_ref::<io::Error>()
            .is_some_and(|error| error.raw_os_error().is_some())
    );

    break_off(folder.path(), &refused, FRAGMENT);
    let found = recover(folder.path());

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].filename, "recording.mp4");
    assert_eq!(found[0].mime, "video/mp4");

    // One that is saved right away is called the same, or that name would be refused again.
    let (_, draft) = create(folder.path(), &refused).unwrap();

    assert_eq!(finish(draft.unwrap()).unwrap().filename, "recording.mp4");
}

#[test]
fn a_profile_that_takes_no_file_is_no_reason_not_to_record() {
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("Unsaved");

    fs::write(&folder, "").unwrap();
    let (mut file, draft) = create(&folder, NAME).unwrap();

    file.write_all(FRAMES).unwrap();
    assert!(draft.is_none());
    assert!(recover(&folder).is_empty());
}

#[cfg(unix)]
#[test]
fn a_recording_in_the_profile_can_only_be_read_by_its_owner() {
    use std::os::unix::fs::PermissionsExt as _;

    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("Unsaved");

    leave_behind(&folder);
    let modes = [folder.clone(), folder.join(&names_in(&folder)[0])]
        .map(|path| fs::metadata(path).unwrap().permissions().mode() & 0o777);

    assert_eq!(modes, [0o700, 0o600]);
}

/// Windows writes a temporary file to the drive only if it runs out of memory.
///
/// A power cut would take the whole recording, and programs that make backups skip such a file.
#[cfg(windows)]
#[test]
fn a_recording_is_no_temporary_file_for_windows() {
    use std::os::windows::fs::MetadataExt as _;

    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_TEMPORARY;

    let attributes = |path: &Path| fs::metadata(path).unwrap().file_attributes();
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("Unsaved");
    let (mut file, draft) = create(&folder, "recording.mp4").unwrap();
    let draft = draft.unwrap();

    file.write_all(FRAGMENT).unwrap();
    assert_eq!(attributes(&draft) & FILE_ATTRIBUTE_TEMPORARY, 0);
    drop(file);
    std::mem::forget(draft);

    let mut found = recover(&folder);
    let recording = found.first_mut().unwrap();
    let saved = recording
        .move_generated(&profile.path().join("Captures"))
        .unwrap();

    assert_eq!(attributes(&saved) & FILE_ATTRIBUTE_TEMPORARY, 0);
    assert_eq!(names_in(&folder), [""; 0], "it was moved");
}
