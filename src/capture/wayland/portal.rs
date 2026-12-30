//! A picture of the desktop from the desktop portal, which may ask the user first.

use std::{io::ErrorKind, path::Path};

use anyhow::{Context as _, Result};
use ashpd::{
    PortalError,
    desktop::{ResponseError, screenshot::Screenshot},
};
use image::{DynamicImage, ImageDecoder as _, ImageReader, Limits, RgbaImage};

use super::super::Canceled;
use crate::color::to_srgb;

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

    take(&path)
}

/// Read a picture that the portal hands over, and remove its file.
///
/// Nobody else would ever do that.
/// The file can show the whole desktop, also where `ShareR` cannot read it.
fn take(path: &Path) -> Result<RgbaImage> {
    let picture = read(path);

    match (picture, std::fs::remove_file(path)) {
        (Err(error), Err(kept)) if kept.kind() != ErrorKind::NotFound => {
            Err(error.context("the picture of the desktop portal can be neither read nor removed"))
        }

        // Whoever has the picture does not lose it because its file stays.
        (picture, _) => picture,
    }
}

fn read(path: &Path) -> Result<RgbaImage> {
    const UNREADABLE: &str = "the picture of the desktop portal cannot be read";

    let mut decoder = ImageReader::open(path)
        .context("the picture of the desktop portal cannot be opened")?
        .with_guessed_format()
        .context(UNREADABLE)?
        .into_decoder()
        .context(UNREADABLE)?;
    let mut limits = Limits::default();

    limits.reserve(decoder.total_bytes()).context(UNREADABLE)?;
    decoder.set_limits(limits).context(UNREADABLE)?;

    let profile = decoder.icc_profile().ok().flatten();
    let mut picture = DynamicImage::from_decoder(decoder)
        .context(UNREADABLE)?
        .into_rgba8();

    // The profile is not kept in what is made from this picture.
    to_srgb(&mut picture, profile.as_deref());

    Ok(picture)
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
    use image::{ExtendedColorType, ImageEncoder as _, codecs::png::PngEncoder};

    use super::*;

    #[test]
    fn a_question_that_was_answered_with_no_is_no_failure() {
        let canceled = explain(ashpd::Error::Response(ResponseError::Cancelled));
        let refused = explain(ashpd::Error::Response(ResponseError::Other));

        assert!(canceled.is::<Canceled>());
        assert!(!refused.is::<Canceled>());
        assert_eq!(refused.to_string(), REFUSED);
    }

    fn assert_gone(path: &Path) {
        let found = std::fs::symlink_metadata(path);

        assert_eq!(found.unwrap_err().kind(), ErrorKind::NotFound);
    }

    #[test]
    fn a_picture_of_the_portal_is_taken_out_of_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Screenshot.png");
        let picture = RgbaImage::from_pixel(3, 2, image::Rgba([250, 130, 10, 255]));

        picture.save(&path).unwrap();

        assert_eq!(take(&path).unwrap(), picture);
        assert_gone(&path);
    }

    #[test]
    fn a_picture_in_the_numbers_of_the_display_is_taken_in_srgb() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Screenshot.png");
        let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let mut encoder = PngEncoder::new(std::fs::File::create(&path).unwrap());

        encoder.set_icc_profile(profile).unwrap();
        encoder
            .write_image(&[234, 51, 35, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();

        let [red, green, blue, alpha] = take(&path).unwrap().get_pixel(0, 0).0;

        assert!(
            red >= 252 && green <= 3 && blue <= 3,
            "{red} {green} {blue}"
        );
        assert_eq!(alpha, 255);
    }

    #[test]
    fn a_picture_that_cannot_be_read_does_not_stay_either() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Screenshot.png");

        std::fs::write(&path, b"no picture").unwrap();

        let error = take(&path).unwrap_err();

        assert_eq!(
            error.to_string(),
            "the picture of the desktop portal cannot be read"
        );
        assert_gone(&path);

        // A link to itself cannot even be opened.
        std::os::unix::fs::symlink(&path, &path).unwrap();

        let error = take(&path).unwrap_err();

        assert_eq!(
            error.to_string(),
            "the picture of the desktop portal cannot be opened"
        );
        assert_gone(&path);
    }

    #[test]
    fn only_the_path_that_was_handed_over_is_removed() {
        let folder = tempfile::tempdir().unwrap();
        let (file, link) = (folder.path().join("a.png"), folder.path().join("b.png"));

        std::fs::write(&file, b"no picture").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        take(&link).unwrap_err();

        assert_gone(&link);
        assert_eq!(std::fs::read(&file).unwrap(), b"no picture");
    }

    #[test]
    fn a_file_that_stays_costs_no_picture_and_hides_no_error() {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt as _};

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Screenshot.png");
        let picture = RgbaImage::new(3, 2);

        picture.save(&path).unwrap();
        // Nobody but root can remove a file from such a folder.
        std::fs::set_permissions(folder.path(), Permissions::from_mode(0o500)).unwrap();

        let taken = take(&path);

        std::fs::set_permissions(folder.path(), Permissions::from_mode(0o700)).unwrap();
        assert_eq!(taken.unwrap(), picture);

        // A folder can be opened, but neither read nor removed like a file.
        let error = take(folder.path()).unwrap_err();

        assert!(folder.path().exists());
        assert!(
            format!("{error:#}").starts_with(
                "the picture of the desktop portal can be neither read nor removed: \
                the picture of the desktop portal cannot be read: "
            ),
            "{error:#}"
        );
    }
}
