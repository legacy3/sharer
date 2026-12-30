use std::{
    io::{Error, ErrorKind},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use sharer::upload::UploadPayload;

use super::keep;

/// A window can have an emoji in its title that is newer than the system.
const TITLE: &str = "Monday-again-\u{1fae9}.png";

/// Keep a capture with that title in one of two folders.
///
/// Returns its name, where it is, and why the first folder has not taken it.
fn kept(folder: &Path, save: super::Save) -> (String, Option<PathBuf>, Option<String>) {
    let folders = ["first", "second"].map(|name| folder.join(name));
    let mut payload =
        UploadPayload::from_bytes(vec![1, 2, 3], TITLE.to_owned(), "image/png".to_owned());
    let kept = keep(&mut payload, &folders, save);

    (
        payload.filename,
        kept.path,
        kept.refusal.map(|error| format!("{error:#}")),
    )
}

/// What the drive of a Mac says to a name with a character that it does not know.
fn save_like_a_mac(payload: &mut UploadPayload, folder: &Path) -> Result<PathBuf> {
    if !payload.filename.is_ascii() {
        return Err(Error::from(ErrorKind::InvalidFilename))
            .context("failed to create local capture");
    }

    payload.save_generated_copy(folder)
}

#[test]
fn a_capture_whose_name_is_refused_is_saved_under_another_one() {
    let directory = tempfile::tempdir().unwrap();
    let (name, path, refusal) = kept(directory.path(), save_like_a_mac);
    let path = path.unwrap();

    assert_eq!(name, "screenshot.png");
    assert_eq!(path.file_name().unwrap(), "screenshot.png");
    assert!(path.starts_with(directory.path().join("first")));
    assert_eq!(refusal, None, "the folder has it");
    assert_eq!(std::fs::read(path).unwrap(), [1, 2, 3]);

    // The next one with such a title gets a number, like any other.
    assert_eq!(
        kept(directory.path(), save_like_a_mac).0,
        "screenshot-1.png"
    );
}

/// The capture keeps its own name then, because another folder or a later attempt can take it.
#[test]
fn a_full_drive_is_no_reason_for_another_name() {
    let directory = tempfile::tempdir().unwrap();
    let full = Error::from(ErrorKind::StorageFull).to_string();
    let saves: [super::Save; 2] = [
        |payload, _| {
            assert_eq!(payload.filename, TITLE);

            Err(Error::from(ErrorKind::StorageFull).into())
        },
        // What the user can do something about counts more than the name.
        |payload, _| {
            Err(if payload.filename == TITLE {
                Error::from(ErrorKind::InvalidFilename).into()
            } else {
                Error::from(ErrorKind::StorageFull).into()
            })
        },
    ];

    for save in saves {
        let (name, path, refusal) = kept(directory.path(), save);

        assert_eq!((name.as_str(), path), (TITLE, None));
        assert_eq!(refusal.as_ref(), Some(&full));
    }
}

/// Until it is complete, the copy of a recording has a longer name than the recording itself.
#[test]
fn a_recording_whose_name_is_refused_is_copied_under_another_one() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("captures");
    // Every drive takes this one, but none takes the longer one.
    let title = format!("{}.webp", "a".repeat(240));
    let draft = directory.path().join(format!("a1b2c3.{title}"));

    std::fs::write(&draft, [4, 5, 6]).unwrap();
    let mut recording = UploadPayload::from_recording(&draft, title).unwrap();
    let kept = keep(
        &mut recording,
        [&folder],
        UploadPayload::save_generated_copy,
    );

    assert!(kept.refusal.is_none(), "{:?}", kept.refusal);
    let path = kept.path.unwrap();

    assert_eq!(recording.filename, "recording.webp");
    assert_eq!(path.file_name().unwrap(), "recording.webp");
    assert_eq!(std::fs::read(path).unwrap(), [4, 5, 6]);
}
