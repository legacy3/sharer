//! The dialog of the desktop, or the one of GTK where the desktop has none.

use std::{future::ready, path::PathBuf, pin::pin};

use anyhow::{Context as _, Result};
use ashpd::{
    PortalError, WindowIdentifier,
    desktop::file_chooser::SelectedFiles,
    zbus::{Connection, fdo::DBusProxy},
};
use futures_util::{
    StreamExt as _,
    future::{Either, select},
};
use gpui_kit::{AnyWindowHandle, AsyncApp};
use gtk::prelude::*;
use raw_window_handle::{HasDisplayHandle as _, HasWindowHandle as _};

use super::Wanted;
use crate::app::native::gtk_thread;

impl Wanted {
    const fn accept(&self) -> &'static str {
        match self {
            Self::File => "Upload",
            Self::Folder(_) => "Choose",
        }
    }

    const fn is_folder(&self) -> bool {
        matches!(self, Self::Folder(_))
    }
}

/// Show the dialog, above its window if there is one.
///
/// Small desktops have no portal, but the tray already needs GTK.
pub(super) async fn ask(
    wanted: Wanted,
    parent: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> Result<Option<PathBuf>> {
    let parent = identify(parent, cx).await;

    match while_portal_runs(ask_portal(&wanted, parent)).await {
        Ok(chosen) => address_to_path(chosen),
        Err(error) if is_cancel(&error) => Ok(None),
        Err(_) => ask_gtk(wanted).await,
    }
}

/// The name by which the portal knows a window of this program.
async fn identify(parent: Option<AnyWindowHandle>, cx: &mut AsyncApp) -> Option<WindowIdentifier> {
    let (window, display) = parent?
        .update(cx, |_, window, _| {
            Some((
                window.window_handle().ok()?.as_raw(),
                window.display_handle().ok()?.as_raw(),
            ))
        })
        .ok()??;

    WindowIdentifier::from_raw_handle(&window, Some(&display)).await
}

async fn ask_portal(
    wanted: &Wanted,
    parent: Option<WindowIdentifier>,
) -> Result<Option<String>, ashpd::Error> {
    let answer = SelectedFiles::open_file()
        .identifier(parent)
        .title(wanted.title())
        .accept_label(wanted.accept())
        .modal(true)
        .directory(wanted.is_folder())
        .current_folder::<&PathBuf>(wanted.start())?
        .send()
        .await?
        .response()?;

    Ok(answer.uris().first().map(|uri| uri.as_str().to_owned()))
}

/// Wait for an answer of the portal for as long as that one is there.
///
/// Its successor knows nothing of the dialog.
async fn while_portal_runs(
    answer: impl Future<Output = Result<Option<String>, ashpd::Error>>,
) -> Result<Option<String>, ashpd::Error> {
    let bus = Connection::session().await?;
    let owners = DBusProxy::new(&bus)
        .await?
        .receive_name_owner_changed_with_args(&[(0, "org.freedesktop.portal.Desktop")])
        .await?;
    // The question can start the portal, and then there was none before.
    let end = owners.any(|change| {
        ready(
            change
                .args()
                .is_ok_and(|change| change.old_owner().is_some()),
        )
    });

    match select(pin!(answer), pin!(end)).await {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => Err(ashpd::Error::NoResponse),
    }
}

/// Some desktops report a closed dialog in another way than a pressed "Cancel".
const fn is_cancel(error: &ashpd::Error) -> bool {
    matches!(
        error,
        ashpd::Error::Response(_) | ashpd::Error::Portal(PortalError::Cancelled(_))
    )
}

fn address_to_path(address: Option<String>) -> Result<Option<PathBuf>> {
    let Some(address) = address else {
        return Ok(None);
    };

    url::Url::parse(&address)
        .ok()
        .and_then(|address| address.to_file_path().ok())
        .context("the chosen place is not a folder or file of this computer")
        .map(Some)
}

async fn ask_gtk(wanted: Wanted) -> Result<Option<PathBuf>> {
    let (answer, answered) = async_channel::bounded(1);

    gtk_thread::run(move |is_ready| {
        if let Err(error) = is_ready {
            let _ = answer.try_send(Err(error));
        } else {
            open_dialog(&wanted, answer);
        }
    })?;

    answered.recv().await.context("GTK closed its dialog")?
}

fn open_dialog(wanted: &Wanted, answer: async_channel::Sender<Result<Option<PathBuf>>>) {
    let dialog = gtk::FileChooserDialog::with_buttons(
        Some(wanted.title()),
        None::<&gtk::Window>,
        if wanted.is_folder() {
            gtk::FileChooserAction::SelectFolder
        } else {
            gtk::FileChooserAction::Open
        },
        &[
            ("Cancel", gtk::ResponseType::Cancel),
            (wanted.accept(), gtk::ResponseType::Accept),
        ],
    );

    dialog.set_default_response(gtk::ResponseType::Accept);

    if let Some(start) = wanted.start() {
        dialog.set_current_folder(start);
    }

    dialog.connect_response(move |dialog, response| {
        let chosen = (response == gtk::ResponseType::Accept)
            .then(|| dialog.filename())
            .flatten();
        let _ = answer.try_send(Ok(chosen));

        dialog.close();
    });
    dialog.present();
}

#[cfg(test)]
mod tests {
    use ashpd::desktop::ResponseError;

    use super::*;

    #[test]
    fn a_dismissed_dialog_is_no_missing_dialog() {
        assert!(is_cancel(&ashpd::Error::Response(ResponseError::Cancelled)));
        assert!(is_cancel(&ashpd::Error::Response(ResponseError::Other)));
        assert!(!is_cancel(&ashpd::Error::NoResponse));
    }

    #[test]
    fn the_answer_of_the_portal_is_a_path_with_all_its_letters() -> Result<()> {
        let chosen = address_to_path(Some("file:///home/me/Holiday%20%C3%A4.png".to_owned()))?;

        assert_eq!(chosen, Some(PathBuf::from("/home/me/Holiday \u{e4}.png")));
        assert_eq!(address_to_path(None)?, None);
        assert!(address_to_path(Some("smb://server/share".to_owned())).is_err());

        Ok(())
    }
}
