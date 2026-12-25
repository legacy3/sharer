//! A picture of the desktop from the desktop portal, which may ask the user first.

use anyhow::{Context as _, Result};
use ashpd::{
    PortalError,
    desktop::{ResponseError, screenshot::Screenshot},
};
use image::RgbaImage;

use super::super::Canceled;

const NO_PORTAL: &str = "This desktop has no way to take a screenshot. \
    Install xdg-desktop-portal and the part of it that belongs to your desktop.";
const REFUSED: &str = "The desktop did not allow the screenshot. \
    Look for ShareR in the privacy settings of your desktop.";

/// Ask for one picture of all displays. Waits as long as a question of the desktop is open.
pub(super) fn capture_desktop() -> Result<RgbaImage> {
    let answer = tokio::runtime::Builder::new_current_thread()
        .build()
        .context("failed to ask the desktop portal")?
        .block_on(ask());
    let address = answer.map_err(explain)?;
    let path = url::Url::parse(&address)
        .ok()
        .and_then(|address| address.to_file_path().ok())
        .context("the desktop portal returned no file")?;
    let picture = image::ImageReader::open(&path)
        .context("the picture of the desktop portal cannot be opened")?
        .with_guessed_format()?
        .decode()
        .context("the picture of the desktop portal cannot be read");
    // The portal hands the file over, and nobody else would ever remove it.
    let _ = std::fs::remove_file(path);

    Ok(picture?.into_rgba8())
}

async fn ask() -> Result<String, ashpd::Error> {
    let answer = Screenshot::request()
        .interactive(false)
        .modal(true)
        .send()
        .await?
        .response()?;

    Ok(answer.uri().as_str().to_owned())
}

fn explain(error: ashpd::Error) -> anyhow::Error {
    use ashpd::Error::{Portal, PortalNotFound, Response, Zbus};

    match error {
        Response(ResponseError::Cancelled) | Portal(PortalError::Cancelled(_)) => Canceled.into(),

        Response(ResponseError::Other) | Portal(PortalError::NotAllowed(_)) => {
            anyhow::anyhow!(REFUSED)
        }

        PortalNotFound(_) | Zbus(_) => anyhow::anyhow!(NO_PORTAL),

        error => anyhow::Error::new(error).context("the desktop portal took no screenshot"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_that_was_answered_with_no_is_no_failure() {
        let canceled = explain(ashpd::Error::Response(ResponseError::Cancelled));
        let refused = explain(ashpd::Error::Response(ResponseError::Other));

        assert!(canceled.is::<Canceled>());
        assert!(!refused.is::<Canceled>());
        assert_eq!(refused.to_string(), REFUSED);
    }
}
