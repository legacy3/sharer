use std::{fs, io::Write as _, path::Path};

use super::{create, finish, recover};

const FRAMES: &[u8] = b"frames";
const NAME: &str = "report-2.0-recording.webp";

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
    drop(finish(draft.unwrap(), NAME.to_owned()).unwrap());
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
    const FRAGMENT: &[u8] = b"\0\0\0\x08ftyp\0\0\0\x08moov\0\0\0\x08moof\0\0\0\x09mdat!";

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
