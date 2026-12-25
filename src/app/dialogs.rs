//! Native open dialogs that never block the interface.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod system;

use std::{path::PathBuf, pin::pin, time::Duration};

use anyhow::Result;
use futures_util::future::{Either, select};
use gpui_kit::{AnyWindowHandle, AsyncApp};

#[cfg(target_os = "linux")]
use self::linux::ask;
#[cfg(not(target_os = "linux"))]
use self::system::ask;

/// Nobody waits any longer for a drive only because the dialog should start there.
const PATIENCE: Duration = Duration::from_millis(500);

/// What a dialog asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Wanted {
    /// One file to upload.
    File,
    /// The folder for captures, starting from this one if it is there.
    Folder(Option<PathBuf>),
}

impl Wanted {
    const fn title(&self) -> &'static str {
        match self {
            Self::File => "Choose a file to upload",
            Self::Folder(_) => "Choose a capture folder",
        }
    }

    const fn start(&self) -> Option<&PathBuf> {
        match self {
            Self::File => None,
            Self::Folder(start) => start.as_ref(),
        }
    }
}

/// Let the user choose one file to upload, or nothing.
///
/// # Errors
///
/// Returns an error when the system has no dialog to show.
pub(super) async fn pick_upload_file(
    parent: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> Result<Option<PathBuf>> {
    ask(Wanted::File, parent, cx).await
}

/// Let the user choose the capture folder, or nothing.
///
/// # Errors
///
/// Returns an error when the system has no dialog to show.
pub(super) async fn pick_capture_folder(
    current: PathBuf,
    parent: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> Result<Option<PathBuf>> {
    let executor = cx.background_executor();
    let look = executor.spawn(async move { current.is_dir().then_some(current) });
    let start = match select(look, pin!(executor.timer(PATIENCE))).await {
        Either::Left((start, _)) => start,
        Either::Right(_) => None,
    };

    ask(Wanted::Folder(start), parent, cx).await
}
