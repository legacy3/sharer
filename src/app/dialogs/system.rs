//! The dialogs of Windows and macOS, which are always there.

use std::path::PathBuf;

use anyhow::Result;
use gpui_kit::{AnyWindowHandle, AsyncApp};

use super::Wanted;

/// Show the dialog, above its window if there is one.
pub(super) async fn ask(
    wanted: Wanted,
    parent: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> Result<Option<PathBuf>> {
    // Without a parent the dialog crate would fall back to a modal loop.
    #[cfg(target_os = "macos")]
    let Some(window) = parent else {
        return ask_without_parent(&wanted, cx).await;
    };

    let mut dialog = rfd::AsyncFileDialog::new().set_title(wanted.title());

    if let Some(start) = wanted.start() {
        dialog = dialog.set_directory(start);
    }

    let dialog = with_parent(dialog, parent, cx);
    let choice = async move {
        match wanted {
            Wanted::File => dialog.pick_file().await,
            Wanted::Folder(_) => dialog.pick_folder().await,
        }
    };
    // On a Mac it is a sheet of the window. What it says after the window was closed does not
    // count any more.
    #[cfg(target_os = "macos")]
    let choice = super::while_open(window, choice, cx);

    Ok(choice.await.map(|chosen| chosen.path().to_owned()))
}

fn with_parent(
    dialog: rfd::AsyncFileDialog,
    parent: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> rfd::AsyncFileDialog {
    let Some(parent) = parent else {
        return dialog;
    };
    let mut dialog = Some(dialog);
    let owned = parent.update(cx, |_, window, _| {
        dialog.take().map(|dialog| dialog.set_parent(window))
    });

    match owned {
        Ok(Some(dialog)) => dialog,
        Ok(None) | Err(_) => dialog.unwrap_or_default(),
    }
}

#[cfg(target_os = "macos")]
async fn ask_without_parent(wanted: &Wanted, cx: &mut AsyncApp) -> Result<Option<PathBuf>> {
    let is_file = *wanted == Wanted::File;
    let paths = cx.update(|cx| {
        cx.activate(true);
        cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: is_file,
            directories: !is_file,
            multiple: false,
            prompt: Some(if is_file { "Upload" } else { "Choose" }.into()),
        })
    });

    Ok(paths.await??.and_then(|paths| paths.into_iter().next()))
}
