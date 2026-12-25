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
    storage::{create_profile_directory, local_data_directory},
    upload::UploadPayload,
};
use tempfile::TempPath;

use super::{mp4, webp};

/// What stands behind the name of a recording that is not finished.
const UNFINISHED: &str = ".part";

pub(crate) fn folder() -> Result<PathBuf> {
    Ok(local_data_directory()?.join("Unsaved"))
}

/// Create the file for a new recording. It goes away if that is given up.
pub(super) fn create(folder: &Path, filename: &str) -> Result<(File, Option<TempPath>)> {
    let draft = create_profile_directory(folder).and_then(|()| {
        tempfile::Builder::new()
            .prefix("")
            .suffix(&format!(".{filename}{UNFINISHED}"))
            .tempfile_in(folder)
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

/// Let the next start find a finished recording, should this one end too early.
pub(super) fn finish(draft: TempPath, filename: String) -> Result<UploadPayload> {
    let finished = draft.with_extension("");

    draft.persist(&finished)?;

    UploadPayload::from_recording(&finished, filename)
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
            let (_, filename) = finished.split_once('.')?;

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
