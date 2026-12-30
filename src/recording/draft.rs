//! Recordings that no folder of captures has yet, in a folder of their own.
//!
//! They have names there, so that they outlive a session that ends too early.

use std::{
    ffi::OsStr,
    fs::File,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use sharer::{
    config::RecordingFormat,
    storage::{create_profile_directory, local_data_directory},
    upload::UploadPayload,
};
use tempfile::{NamedTempFile, TempPath};

use super::{mp4, webp};
use crate::naming;

/// What stands behind the name of a recording that is not finished.
const UNFINISHED: &str = ".part";

pub(crate) fn folder() -> Result<PathBuf> {
    Ok(local_data_directory()?.join("Unsaved"))
}

/// Create the file for a new recording. It goes away if that is given up.
pub(super) fn create(folder: &Path, filename: &str) -> Result<(File, Option<TempPath>)> {
    let draft = create_named(folder, filename).or_else(|error| {
        match naming::instead_of_refused(filename, &error) {
            Some(neutral) => create_named(folder, &neutral),
            None => Err(error),
        }
    });

    match draft {
        Ok(draft) => {
            let (file, path) = draft.into_parts();

            Ok((file, Some(path)))
        }

        // Without a name it is only lost if the session ends before it is saved.
        Err(_) => tempfile::tempfile()
            .map(|file| (file, None))
            .context("failed to create a temporary recording file"),
    }
}

fn create_named(folder: &Path, filename: &str) -> Result<NamedTempFile> {
    let mut options = File::options();

    options.read(true).write(true).create_new(true);

    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

    create_profile_directory(folder)?;

    // `tempfile_in` does not say what the system answered, and marks the file as temporary for
    // Windows. That writes such a file to the drive only if the memory runs out, so a power cut
    // could take the whole recording.
    let draft = tempfile::Builder::new()
        .prefix("")
        .suffix(&format!(".{filename}{UNFINISHED}"))
        .make_in(folder, |path| options.open(path))?;

    Ok(draft)
}

/// Let the next start find a finished recording, should this one end too early.
///
/// It is called like its file, whose drive may have refused another name.
pub(super) fn finish(draft: TempPath) -> Result<UploadPayload> {
    let finished = draft.with_extension("");
    let filename = finished
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(filename_in)
        .context("a recording has no name")?
        .to_owned();

    draft.persist(&finished)?;

    UploadPayload::from_recording(&finished, filename)
}

/// What a recording is called, behind the part that tells its file from all others.
fn filename_in(name: &str) -> Option<&str> {
    name.split_once('.').map(|(_, filename)| filename)
}

/// Let the next start close a recording for which that was not possible now.
///
/// Returns false if nothing can be seen in it yet. That file goes away.
pub(super) fn leave(mut draft: TempPath, format: RecordingFormat) -> bool {
    let opened = File::options().read(true).open(&draft);
    let is_empty = opened.is_ok_and(|mut file| match format {
        // Whether the first frame is complete can wait until the file is closed.
        RecordingFormat::Webp => file
            .metadata()
            .is_ok_and(|file| file.len() <= webp::HEADER_BYTES),

        RecordingFormat::Mp4 => {
            mp4::complete_length(&mut file, u64::MAX).is_ok_and(|length| length == 0)
        }
    });

    draft.disable_cleanup(!is_empty);

    !is_empty
}

/// Take up the recordings of a session that ended too early.
///
/// An unfinished one is closed after its last complete picture, so nothing may be recording yet.
pub(crate) fn recover(folder: &Path) -> Vec<UploadPayload> {
    let Ok(opened) = Dir::open_ambient_dir(folder, ambient_authority()) else {
        return Vec::new();
    };
    let Ok(files) = opened.entries() else {
        return Vec::new();
    };
    // Some get another name now. The system may list them once more under that.
    let names = files
        .flatten()
        .filter_map(|file| file.file_name().into_string().ok())
        .collect::<Vec<_>>();

    names
        .iter()
        .filter_map(|name| {
            let finished = match name.strip_suffix(UNFINISHED) {
                // One that cannot be read or written now waits for the next start.
                Some(finished) => close(&opened, name, finished).ok()?.then_some(finished)?,
                None => name,
            };
            let filename = filename_in(finished)?;

            // The system puts files of its own into folders that somebody looks at.
            Path::new(filename).extension()?;

            UploadPayload::from_recording(&folder.join(finished), filename.to_owned()).ok()
        })
        .collect()
}

/// Make a finished recording of an unfinished one, as far as it goes.
///
/// Returns false if nothing can be seen in it yet. That file is removed.
fn close(folder: &Dir, name: &str, finished: &str) -> Result<bool> {
    let mut file = folder.open_with(name, OpenOptions::new().read(true).write(true))?;
    let length = match Path::new(finished).extension().and_then(OsStr::to_str) {
        Some("webp") => webp::repair(&mut file)?,
        Some("mp4") => mp4::complete_length(&mut file, u64::MAX)?,
        _ => 0,
    };

    if length == 0 {
        drop(file);
        folder.remove_file(name)?;

        return Ok(false);
    }

    // Players stumble over a part of a picture.
    file.set_len(length)?;
    drop(file);
    folder.rename(name, folder, finished)?;

    Ok(true)
}

#[cfg(test)]
mod tests;
