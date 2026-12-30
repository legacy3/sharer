//! Cross-platform clipboard ingestion and result copying.

use std::{
    borrow::Cow,
    fmt,
    io::{BufRead, Cursor, ErrorKind, Seek},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak, mpsc},
    thread,
};

use anyhow::{Context, Result, bail, ensure};
use arboard::{Clipboard, ImageData};
use image::{DynamicImage, ImageDecoder as _, ImageFormat, ImageReader, RgbaImage};

use crate::{
    color::to_srgb,
    upload::{UploadPayload, web_link},
};

const UNREADABLE: &str = "it is damaged, or it is not an image";
const NO_LONGER_THERE: &str = "it no longer exists";
const UNREAD: &str = "The clipboard could not be read";

type SharedClipboard = Mutex<Option<Clipboard>>;

static SESSION: Mutex<Weak<SharedClipboard>> = Mutex::new(Weak::new());

/// Keep copied data available while the application is running.
///
/// Linux hosts clipboard data in its owning process.
/// Retain a session across clipboard calls, including while the window is hidden.
/// The first operation opens the clipboard lazily.
/// The last session releases ownership after any active operation finishes.
/// Release allows the platform's clipboard-manager handoff.
/// Persistence after process exit depends on the platform and clipboard manager.
#[must_use]
pub struct ClipboardSession {
    _owner: Arc<SharedClipboard>,
}

impl ClipboardSession {
    /// Start or share the process's clipboard lifetime.
    pub fn new() -> Self {
        let mut session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);

        Self {
            _owner: shared_owner(&mut session),
        }
    }
}

impl fmt::Debug for ClipboardSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ClipboardSession")
            .finish_non_exhaustive()
    }
}

impl Default for ClipboardSession {
    fn default() -> Self {
        Self::new()
    }
}

/// A clipboard for tests of the interface.
///
/// Without it a test would need a display, and it would replace what the developer has copied.
#[cfg(feature = "driver")]
pub mod stand_in {
    use std::cell::RefCell;

    thread_local! {
        static HELD: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// Catch everything that this thread copies from now on.
    pub fn install() {
        HELD.set(Some(String::new()));
    }

    /// What stands for an image that was in no file yet.
    pub const IMAGE: &str = "the image of a capture";

    /// The link or the path that was copied last, or [`IMAGE`].
    #[must_use]
    pub fn read() -> Option<String> {
        HELD.with_borrow(Clone::clone)
            .filter(|held| !held.is_empty())
    }

    /// Returns whether the stand-in has it, so that the real clipboard must not change.
    pub(super) fn take(value: &str) -> bool {
        HELD.with_borrow_mut(|held| {
            let held = held.as_mut();
            let is_installed = held.is_some();

            if let Some(held) = held {
                value.clone_into(held);
            }

            is_installed
        })
    }
}

fn shared_owner(session: &mut Weak<SharedClipboard>) -> Arc<SharedClipboard> {
    let owner = session
        .upgrade()
        .unwrap_or_else(|| Arc::new(Mutex::new(None)));

    *session = Arc::downgrade(&owner);

    owner
}

fn with_clipboard<T>(operation: impl FnOnce(&mut Clipboard) -> Result<T>) -> Result<T> {
    let owner = {
        let mut session = SESSION
            .try_lock()
            .map_err(|error| anyhow::anyhow!("clipboard is busy or unavailable: {error}"))?;

        shared_owner(&mut session)
    };
    // Clipboard calls can originate from the UI or the upload worker. Do not
    // make the UI wait for another operation, and serialize Windows access.
    let mut clipboard = lock_clipboard(&owner)?;

    if clipboard.is_none() {
        *clipboard = Some(Clipboard::new().context("clipboard is unavailable")?);
    }

    operation(clipboard.as_mut().context("clipboard is unavailable")?)
}

/// Take the shared clipboard, or say that somebody else is using it.
///
/// Nobody knows in which state a panic has left it, so the next operation opens a new one.
fn lock_clipboard(owner: &SharedClipboard) -> Result<MutexGuard<'_, Option<Clipboard>>> {
    match owner.try_lock() {
        Ok(clipboard) => Ok(clipboard),

        Err(TryLockError::Poisoned(broken)) => {
            let mut clipboard = broken.into_inner();

            *clipboard = None;
            owner.clear_poison();

            Ok(clipboard)
        }

        Err(TryLockError::WouldBlock) => bail!("clipboard is busy"),
    }
}

/// Read the clipboard, preferring copied files, then images, then text.
///
/// # Errors
///
/// Returns an error when the clipboard is unavailable or contains no supported data.
pub fn read_payload() -> Result<UploadPayload> {
    with_clipboard(read_payload_from)
}

fn read_payload_from(clipboard: &mut Clipboard) -> Result<UploadPayload> {
    let mut failure = None;

    if let Some(files) = offered(clipboard.get().file_list(), &mut failure)?
        && !files.is_empty()
    {
        ensure!(
            files.len() == 1,
            "Several files cannot be uploaded at once. Copy a single file instead."
        );

        return copied_file(&files[0]);
    }

    if let Some(image) = offered(clipboard.get_image(), &mut failure)? {
        let width = u32::try_from(image.width).context("clipboard image is too wide")?;
        let height = u32::try_from(image.height).context("clipboard image is too tall")?;
        let rgba = RgbaImage::from_raw(width, height, image.bytes.into_owned())
            .context("clipboard returned an invalid RGBA image")?;
        let mut bytes = Vec::new();

        DynamicImage::ImageRgba8(rgba)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .context("failed to encode clipboard image")?;

        return Ok(UploadPayload::from_bytes(
            bytes,
            "clipboard.png".to_owned(),
            "image/png".to_owned(),
        ));
    }

    if let Some(text) = offered(clipboard.get_text(), &mut failure)?
        && !text.is_empty()
    {
        return Ok(UploadPayload::from_bytes(
            text.into_bytes(),
            "clipboard.txt".to_owned(),
            "text/plain; charset=utf-8".to_owned(),
        ));
    }

    match failure {
        Some(failure) => Err(failure).context(UNREAD),
        None => bail!("The clipboard contains no file, image, or text"),
    }
}

/// The clipboard has only the path, and the file can be gone by now.
fn copied_file(path: &Path) -> Result<UploadPayload> {
    match path.metadata() {
        Ok(found) if found.is_dir() => {
            bail!("Folders cannot be uploaded. Copy a single file instead.")
        }

        Err(error) if error.kind() == ErrorKind::NotFound => {
            bail!("The copied file is no longer there. Copy it again.")
        }

        _ => UploadPayload::from_path(path),
    }
}

/// What the clipboard has in one of its forms, if it has that one.
///
/// An app often offers the same in several forms, so a broken one only counts as `failure`.
/// While another app holds the clipboard or does not answer, nobody knows what is in it.
fn offered<T>(
    content: Result<T, arboard::Error>,
    failure: &mut Option<arboard::Error>,
) -> Result<Option<T>> {
    match content {
        Ok(content) => Ok(Some(content)),

        Err(arboard::Error::ContentNotAvailable) => Ok(None),

        Err(arboard::Error::ClipboardOccupied) => {
            bail!("{UNREAD}: another app is using it. Try again")
        }

        // It would not answer for the other forms either, and each of them takes as long.
        Err(arboard::Error::TimedOut) => {
            bail!("{UNREAD}: the app you copied from does not answer. Copy it again")
        }

        Err(error) => {
            failure.get_or_insert(error);

            Ok(None)
        }
    }
}

/// Replace clipboard text with the link of an upload.
///
/// A record of an older version can have the link just as the host has sent it.
/// It is brought into its safe spelling here, see [`web_link`].
/// Keep a [`ClipboardSession`] alive to retain ownership between operations.
///
/// # Errors
///
/// Returns an error if this is no web address, or if the clipboard cannot be opened or changed.
pub fn copy_link(link: &str) -> Result<()> {
    copy_text(&web_link(link)?)
}

/// Replace clipboard text with `text` as it is.
/// Keep a [`ClipboardSession`] alive to retain ownership between operations.
///
/// # Errors
///
/// Returns an error if the clipboard cannot be opened or changed.
pub fn copy_text(text: &str) -> Result<()> {
    #[cfg(feature = "driver")]
    if stand_in::take(text) {
        return Ok(());
    }

    with_clipboard(|clipboard| taken(clipboard.set_text(text)))
}

/// Put a local file on the clipboard so it can be pasted into another application.
/// Keep a [`ClipboardSession`] alive to retain ownership between operations.
///
/// The drive may answer so late that nobody wants the file any more. That leaves everything as it is.
///
/// # Errors
///
/// Returns an error when the path is not a file or the clipboard cannot be changed.
pub fn copy_file(path: &Path, is_wanted: impl FnOnce() -> bool) -> Result<()> {
    ensure!(path.is_file(), NO_LONGER_THERE);

    if !is_wanted() {
        return Ok(());
    }

    #[cfg(feature = "driver")]
    if stand_in::take(&path.to_string_lossy()) {
        return Ok(());
    }

    with_clipboard(|clipboard| taken(clipboard.set().file_list(&[path])))
}

/// Say why the clipboard did not take something, after the words that name it.
fn taken(result: Result<(), arboard::Error>) -> Result<()> {
    result.map_err(|error| match error {
        arboard::Error::ClipboardOccupied => {
            anyhow::anyhow!("another app is using the clipboard. Try again")
        }

        // An X server passes on 16 MiB. A photo that fills a large screen can have more.
        arboard::Error::TooLarge => {
            anyhow::anyhow!("it is too large for the clipboard. Use Copy file instead")
        }

        error => anyhow::Error::from(error).context("the clipboard did not take it"),
    })
}

/// Where an image for the clipboard comes from.
#[derive(Debug)]
pub enum ImageSource {
    File(PathBuf),
    /// The content of a file.
    Content(Vec<u8>),
}

/// Whether [`copy_image`] takes a file with this name.
///
/// Animations and recordings are files: an application that pastes them needs all of it.
#[must_use]
pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// Put an image on the clipboard, to be pasted into a document or a message.
///
/// Decoding a large one takes a moment, so that happens on a thread of its own.
/// If the image is no longer wanted after that, everything stays as it is.
/// The answer arrives when the clipboard has the image. Without an answer that thread has failed.
/// Keep a [`ClipboardSession`] alive to retain ownership between operations.
#[must_use]
pub fn copy_image(
    source: ImageSource,
    is_wanted: impl FnOnce() -> bool + Send + 'static,
) -> mpsc::Receiver<Result<()>> {
    let (done, outcome) = mpsc::channel();

    #[cfg(feature = "driver")]
    if stand_in::take(&match &source {
        ImageSource::File(path) => path.to_string_lossy(),
        ImageSource::Content(_) => stand_in::IMAGE.into(),
    }) {
        let _ = done.send(Ok(()));

        return outcome;
    }

    // Without a thread the sender is dropped, which is told as a failure.
    let _ = thread::Builder::new()
        .name("sharer-image-copy".to_owned())
        .spawn(move || {
            let copied = decode_source(source).and_then(|image| {
                if is_wanted() {
                    put_image(image)
                } else {
                    Ok(())
                }
            });
            let _ = done.send(copied);
        });

    outcome
}

fn decode_source(source: ImageSource) -> Result<RgbaImage> {
    match source {
        ImageSource::File(path) => {
            ensure!(path.is_file(), NO_LONGER_THERE);

            decode_image(ImageReader::open(path)?)
        }

        ImageSource::Content(bytes) => decode_image(ImageReader::new(Cursor::new(bytes))),
    }
}

/// The pixels of an image the right way up, in sRGB.
///
/// The clipboard gets only the numbers, so the color profile of the file does not come along.
///
/// The decoder names chunks and markers, which help nobody who wants to paste an image.
fn decode_image(source: ImageReader<impl BufRead + Seek>) -> Result<RgbaImage> {
    let reader = source.with_guessed_format()?;

    ensure!(
        matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)),
        UNREADABLE
    );
    let Ok(mut decoder) = reader.into_decoder() else {
        bail!(UNREADABLE);
    };
    let profile = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation()?;
    let Ok(mut image) = DynamicImage::from_decoder(decoder) else {
        bail!(UNREADABLE);
    };

    image.apply_orientation(orientation);
    let mut image = image.into_rgba8();

    to_srgb(&mut image, profile.as_deref());

    Ok(image)
}

fn put_image(image: RgbaImage) -> Result<()> {
    let image = ImageData {
        width: usize::try_from(image.width())?,
        height: usize::try_from(image.height())?,
        bytes: Cow::Owned(image.into_raw()),
    };

    with_clipboard(|clipboard| taken(clipboard.set_image(image)))
}

#[cfg(test)]
mod tests {
    use image::ImageEncoder as _;

    use super::*;

    #[test]
    fn an_image_of_a_display_is_copied_in_srgb() {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();

        encoder.set_icc_profile(profile).unwrap();
        encoder
            .write_image(&[234, 51, 35, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let image = decode_source(ImageSource::Content(bytes)).unwrap();
        let [red, green, blue, alpha] = image.get_pixel(0, 0).0;

        assert!(
            red >= 253 && green <= 3 && blue <= 3,
            "{red} {green} {blue}"
        );
        assert_eq!(alpha, 255);
    }

    #[test]
    fn an_image_is_copied_the_right_way_up() {
        // Two pixels side by side, with the note that a camera held upright writes.
        let turned = [
            b"II*\0\x08\0\0\0\x01\0".as_slice(),
            b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0",
        ]
        .concat();
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);

        encoder.set_exif_metadata(turned).unwrap();
        encoder
            .write_image(
                &[255, 0, 0, 255, 0, 0, 255, 255],
                2,
                1,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        let image = decode_source(ImageSource::Content(bytes)).unwrap();

        assert_eq!(image.dimensions(), (1, 2));
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn only_an_image_is_copied_as_one() {
        for (name, expected) in [
            ("capture.png", true),
            ("photo.JPG", true),
            ("photo.jpeg", true),
            ("recording.webp", false),
            ("recording.mp4", false),
            ("png", false),
        ] {
            assert_eq!(is_image(Path::new(name)), expected, "{name}");
        }

        let content = |bytes: &[u8]| decode_source(ImageSource::Content(bytes.to_vec()));

        assert!(content(b"<html>").is_err());
        assert!(content(b"\x89PNG\r\n\x1a\n").is_err());
        assert!(
            copy_image(ImageSource::File("/nowhere/capture.png".into()), || true)
                .recv()
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn nothing_changes_for_something_that_is_no_longer_wanted() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("capture.png");

        image::RgbaImage::new(1, 1).save(&path).unwrap();
        // The clipboard of this computer would say that there is none, or it would be replaced.
        copy_file(&path, || false).unwrap();
        copy_image(ImageSource::File(path), || false)
            .recv()
            .unwrap()
            .unwrap();
    }

    #[test]
    fn a_copied_path_without_a_file_is_explained() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("notes.txt");
        let words = |path: &Path| copied_file(path).unwrap_err().to_string();

        assert_eq!(
            words(directory.path()),
            "Folders cannot be uploaded. Copy a single file instead."
        );
        assert_eq!(
            words(&file),
            "The copied file is no longer there. Copy it again."
        );
        std::fs::write(&file, "notes").unwrap();
        assert_eq!(copied_file(&file).unwrap().filename, "notes.txt");
    }

    #[test]
    fn a_clipboard_that_cannot_be_read_is_not_called_empty() {
        let mut failure = None;

        assert_eq!(offered(Ok("text"), &mut failure).unwrap(), Some("text"));
        assert_eq!(
            offered::<()>(Err(arboard::Error::ContentNotAvailable), &mut failure).unwrap(),
            None
        );
        assert!(failure.is_none(), "another form may be there");

        // The text of a table is still useful if its picture is broken.
        assert_eq!(
            offered::<()>(Err(arboard::Error::ConversionFailure), &mut failure).unwrap(),
            None
        );
        assert!(matches!(failure, Some(arboard::Error::ConversionFailure)));
        let error = offered::<()>(Err(arboard::Error::ClipboardOccupied), &mut failure);

        assert_eq!(
            error.unwrap_err().to_string(),
            "The clipboard could not be read: another app is using it. Try again"
        );
        let error = offered::<()>(Err(arboard::Error::TimedOut), &mut failure);

        assert_eq!(
            error.unwrap_err().to_string(),
            "The clipboard could not be read: the app you copied from does not answer. Copy it again"
        );
        let error = taken(Err(arboard::Error::ClipboardOccupied));

        assert_eq!(
            error.unwrap_err().to_string(),
            "another app is using the clipboard. Try again"
        );
    }

    #[test]
    fn a_fault_in_one_operation_does_not_end_the_clipboard() {
        let owner = Arc::new(SharedClipboard::default());
        let faulty = Arc::clone(&owner);
        let operation = std::thread::spawn(move || {
            let _clipboard = faulty.lock().unwrap();

            panic!("a fault of the platform");
        });

        assert!(operation.join().is_err());
        assert!(owner.is_poisoned());

        let clipboard = lock_clipboard(&owner).unwrap();

        assert!(clipboard.is_none());
        assert!(lock_clipboard(&owner).is_err(), "somebody is using it");
        drop(clipboard);
        assert!(!owner.is_poisoned());
    }
}
