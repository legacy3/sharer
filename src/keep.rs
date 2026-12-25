//! Folders for new captures, also if the chosen one takes none.

use std::path::{Path, PathBuf};

use anyhow::Result;
use sharer::{
    storage::{default_capture_directory, monthly_capture_directory},
    upload::UploadPayload,
};

/// What became of a new capture.
pub(crate) struct Kept {
    pub path: Option<PathBuf>,
    /// Why the first folder has not taken it.
    pub refusal: Option<anyhow::Error>,
}

/// How a folder gets a new capture.
///
/// One that is uploaded as well must not become the file that everybody can change.
pub(crate) type Save = fn(&mut UploadPayload, &Path) -> Result<PathBuf>;

/// Where a capture goes that would be lost otherwise, the best folder first.
pub(crate) fn refuges(profile: &Path) -> Vec<PathBuf> {
    default_capture_directory()
        .into_iter()
        .chain([profile.join("Captures")])
        .collect()
}

/// Write a new capture into the first folder that takes it.
pub(crate) fn keep<'a>(
    payload: &mut UploadPayload,
    folders: impl IntoIterator<Item = &'a PathBuf>,
    save: Save,
) -> Kept {
    let mut refusal = None;

    for folder in folders {
        match save(payload, &monthly_capture_directory(folder)) {
            Ok(path) => {
                // Another capture may have had the name already. Questions and links name the file.
                if let Some(name) = path.file_name() {
                    payload.filename = name.to_string_lossy().into_owned();
                }

                return Kept {
                    path: Some(path),
                    refusal,
                };
            }

            Err(error) => {
                refusal.get_or_insert(error);
            }
        }
    }

    Kept {
        path: None,
        refusal,
    }
}
