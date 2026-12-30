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
        let directory = monthly_capture_directory(folder);
        let saved = save(payload, &directory);
        // Only the desktop app takes captures, and names them after windows.
        #[cfg(feature = "desktop")]
        let saved = saved.or_else(|error| save_renamed(payload, &directory, save, error));

        match saved {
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

/// Try the same folder once more if it has refused only the name.
#[cfg(feature = "desktop")]
fn save_renamed(
    payload: &mut UploadPayload,
    directory: &Path,
    save: Save,
    error: anyhow::Error,
) -> Result<PathBuf> {
    let Some(neutral) = crate::naming::instead_of_refused(&payload.filename, &error) else {
        return Err(error);
    };
    let refused = std::mem::replace(&mut payload.filename, neutral);
    let saved = save(payload, directory);

    if saved.is_err() {
        // Another folder can still take it.
        payload.filename = refused;
    }

    saved
}

#[cfg(all(test, feature = "desktop"))]
mod tests;
