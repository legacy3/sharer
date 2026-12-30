//! Host-agnostic multipart upload protocol.

use std::{
    fmt,
    io::{Cursor, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail};
#[cfg(unix)]
use cap_std::fs::OpenOptionsExt as _;
use cap_std::{
    ambient_authority,
    fs::{Dir, File, OpenOptions},
};
use futures_util::{StreamExt as _, future};
use reqwest::{
    Client, Url,
    header::{HeaderMap, HeaderName, HeaderValue},
    multipart,
};
use serde::Deserialize;

use crate::{proxy::windows_https_proxy, validate_lifetime};

mod metadata;
mod problem;
mod providers;
mod retention;
mod secrets;
mod stays;
mod transfer;

use metadata::{MetadataFormat, read_header, sniff, strip_in_place, strip_to_file, tells_nothing};
use problem::Details;
use secrets::{deletions_in, is_same_link, keys_in, without_all};
use transfer::{Rejected, Transfer, Unanswered, UploadCancelled, interrupted};

pub use metadata::RECORDING_COVER_ID;
pub use problem::{Explanation, is_key_refused, is_upload_timeout};
pub use providers::UploaderKind;
pub use retention::{LitterboxRetention, Retention};
pub use secrets::address_without_secrets;
pub use stays::MetadataStays;
pub use transfer::{UploadCancellation, is_upload_cancelled, is_upload_unanswered};

const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const UPLOAD_CHUNK_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long nothing may be sent or received.
///
/// What the system still has in its buffers counts as silence, and a slow line needs time for it.
const SILENCE_TIMEOUT: Duration = Duration::from_mins(1);
/// How long an upload waits at its end for what the system still does.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug)]
struct UploadTimeouts {
    connect: Duration,
    /// How long nothing may be sent or received.
    silence: Duration,
}

const DEFAULT_UPLOAD_TIMEOUTS: UploadTimeouts = UploadTimeouts {
    connect: CONNECT_TIMEOUT,
    silence: SILENCE_TIMEOUT,
};

/// Owned provider configuration passed to the upload worker.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct UploadTarget {
    pub kind: UploaderKind,
    pub litterbox_retention: LitterboxRetention,
    pub custom_url: String,
    pub credential: String,
    pub header_name: String,
    pub header_value: String,
    /// Canonical endpoint explicitly authorized to receive the custom header.
    pub header_endpoint: String,
}

impl UploadTarget {
    /// Whether both lead to the same host. Another key or another lifetime changes nothing there.
    ///
    /// The settings store an address as it was typed, and `ShareR --init` as the parser spells it.
    #[must_use]
    pub fn is_same_host(&self, other: &Self) -> bool {
        let [own, others] = [self, other].map(|target| {
            canonical_uploader_endpoint(&target.custom_url)
                .unwrap_or_else(|_| target.custom_url.clone())
        });

        self.kind == other.kind && (self.kind != UploaderKind::Custom || own == others)
    }

    /// Change the custom endpoint, dropping a header authorized for another endpoint.
    ///
    /// # Errors
    ///
    /// Returns an error when the new endpoint is not an HTTP(S) URL.
    pub fn set_custom_url(&mut self, endpoint: &str) -> Result<()> {
        let endpoint = canonical_uploader_endpoint(endpoint)?;

        if !self.header_name.is_empty() && self.header_endpoint != endpoint {
            self.header_name.clear();
            self.header_value.clear();
            self.header_endpoint.clear();
        }

        self.custom_url = endpoint;
        Ok(())
    }

    /// Authorize an explicitly supplied custom header for the current endpoint.
    ///
    /// # Errors
    ///
    /// Returns an error when the header or endpoint is invalid.
    pub fn authorize_custom_header(&mut self, name: &str, value: &str) -> Result<()> {
        validate_upload_header(name, value)?;
        let endpoint = if name.trim().is_empty() {
            String::new()
        } else {
            canonical_uploader_endpoint(&self.custom_url)?
        };

        name.trim().clone_into(&mut self.header_name);
        value.clone_into(&mut self.header_value);
        self.header_endpoint = endpoint;
        Ok(())
    }

    /// Whether the address has a login, and the custom header is another one.
    ///
    /// A request has room for one of them, and the header would be left out without a word.
    #[must_use]
    pub fn has_two_logins(&self) -> bool {
        self.header_name
            .trim()
            .eq_ignore_ascii_case("authorization")
            && self.has_login()
    }

    /// Validate endpoint, credential, and custom-header requirements.
    ///
    /// # Errors
    ///
    /// Returns an error when the selected provider is unavailable, incomplete, or malformed.
    pub fn validate(&self) -> Result<()> {
        if let Some(message) = self.kind.retirement_message() {
            anyhow::bail!(message);
        }

        if self.kind == UploaderKind::Custom {
            validate_uploader_url(&self.custom_url)?;
            validate_upload_header(&self.header_name, &self.header_value)?;
            anyhow::ensure!(
                self.header_name.is_empty()
                    || canonical_uploader_endpoint(&self.custom_url)? == self.header_endpoint,
                "custom request header is authorized for a different endpoint; re-enter the header for this endpoint"
            );
            anyhow::ensure!(
                !self.has_two_logins(),
                "the name and password in the address fill the Authorization header already; remove them or the header"
            );
        }

        anyhow::ensure!(
            !self.kind.requires_credential() || !self.credential.trim().is_empty(),
            "{} requires a credential",
            self.kind.name()
        );

        if self.kind == UploaderKind::Imgur {
            // Imgur gets its key in a header as it is, and a header does not take every letter. Here
            // the key can still be changed.
            let _ = self.kind.headers(self)?;
        }

        Ok(())
    }

    /// Whether the address of the own server begins with a name or a password.
    #[must_use]
    pub fn has_login(&self) -> bool {
        parse_uploader_url(&self.custom_url)
            .is_ok_and(|address| !address.username().is_empty() || address.password().is_some())
    }
}

impl fmt::Debug for UploadTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UploadTarget")
            .field("kind", &self.kind)
            .field("litterbox_retention", &self.litterbox_retention)
            .field("custom_url_configured", &!self.custom_url.is_empty())
            .field("credential_configured", &!self.credential.is_empty())
            .field("header_name", &self.header_name)
            .field("header_value", &"[redacted]")
            .field(
                "header_endpoint_configured",
                &!self.header_endpoint.is_empty(),
            )
            .finish()
    }
}

/// Network route used for an upload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UploadRoute {
    Direct,
    Socks5(String),
}

/// Data ready to be sent as the multipart `file` field.
#[derive(Debug)]
pub struct UploadPayload {
    body: PayloadBody,
    pub filename: String,
    pub mime: String,
}

enum PayloadBody {
    Bytes(Vec<u8>),
    File { file: File, length: u64 },
    Reader { reader: SharedReader, length: u64 },
}

/// A reader that a second attempt can read again, once the first one is over.
#[derive(Clone)]
struct SharedReader(Arc<Mutex<Source<dyn ReadSeek>>>);

struct Source<R>
where
    R: ?Sized,
{
    /// Where a recording is until a folder of captures has it. Another start finds it there.
    recording: Option<Place>,
    reader: R,
}

/// A folder, and the name of a file in it.
struct Place(Dir, PathBuf);

impl SharedReader {
    fn new<R>(reader: R) -> Self
    where
        R: ReadSeek + 'static,
    {
        Self::with_recording(reader, None)
    }

    fn with_recording<R>(reader: R, recording: Option<Place>) -> Self
    where
        R: ReadSeek + 'static,
    {
        Self(Arc::new(Mutex::new(Source { recording, reader })))
    }

    fn lock(&self) -> MutexGuard<'_, Source<dyn ReadSeek + 'static>> {
        // A read that has panicked leaves nothing but a position behind.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Read for SharedReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.lock().reader.read(buffer)
    }
}

impl Seek for SharedReader {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.lock().reader.seek(position)
    }
}

trait ReadSeek: Read + Seek + Send {}

impl<T> ReadSeek for T where T: Read + Seek + Send {}

impl fmt::Debug for PayloadBody {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bytes(bytes) => formatter
                .debug_tuple("Bytes")
                .field(&format_args!("{} bytes", bytes.len()))
                .finish(),

            Self::File { length, .. } => formatter
                .debug_struct("File")
                .field("length", length)
                .finish_non_exhaustive(),

            Self::Reader { length, .. } => formatter
                .debug_struct("Reader")
                .field("length", length)
                .finish_non_exhaustive(),
        }
    }
}

/// The folder of a file, and the name that it has there.
///
/// Nothing that is opened by this name lies outside of the folder.
fn locate(path: &Path) -> Result<Place> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path.file_name().context("it has no name")?;
    let folder = Dir::open_ambient_dir(parent, ambient_authority())?;

    Ok(Place(folder, name.into()))
}

/// Open a file for reading. `path` leads to it without a link.
fn open(path: &Path) -> Result<File> {
    let Place(folder, name) = locate(path)?;

    Ok(folder.open(name)?)
}

impl UploadPayload {
    /// Create an in-memory payload for generated or clipboard content.
    #[must_use]
    pub fn from_bytes(bytes: Vec<u8>, filename: String, mime: String) -> Self {
        Self {
            body: PayloadBody::Bytes(bytes),
            filename,
            mime,
        }
    }

    /// Create a payload backed by an owned seekable reader without copying its contents.
    #[must_use]
    pub fn from_reader<R>(reader: R, length: u64, filename: String, mime: String) -> Self
    where
        R: Read + Seek + Send + 'static,
    {
        Self {
            body: PayloadBody::Reader {
                reader: SharedReader::new(reader),
                length,
            },
            filename,
            mime,
        }
    }

    /// Take up a finished recording that no folder has yet.
    ///
    /// Its file at `path` stays there until the payload is saved or discarded, also if `ShareR`
    /// ends before that.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read.
    pub fn from_recording(path: &Path, filename: String) -> Result<Self> {
        let place = locate(path)?;
        let Self { body, mime, .. } = Self::from_path(path)?;
        let PayloadBody::File { file, length } = body else {
            unreachable!("from_path always creates a file-backed payload");
        };

        Ok(Self {
            body: PayloadBody::Reader {
                reader: SharedReader::with_recording(file, Some(place)),
                length,
            },
            filename,
            mime,
        })
    }

    /// Give the content up. Nobody needs the file of a recording any more.
    pub fn discard(self) {
        self.discard_recording();
    }

    /// Return the number of bytes in the payload body.
    #[must_use]
    pub fn len(&self) -> u64 {
        match &self.body {
            PayloadBody::Bytes(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            PayloadBody::File { length, .. } | PayloadBody::Reader { length, .. } => *length,
        }
    }

    /// When the opened file was changed last.
    ///
    /// Generated content has no such time, and not every drive knows it.
    #[must_use]
    pub fn modified(&self) -> Option<SystemTime> {
        match &self.body {
            PayloadBody::File { file, .. } => {
                let modified = file.metadata().ok()?.modified().ok()?;

                Some(modified.into_std())
            }

            PayloadBody::Bytes(_) | PayloadBody::Reader { .. } => None,
        }
    }

    /// Return whether the payload body is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The content of a PNG or JPEG image that is in memory.
    #[must_use]
    pub fn image(&self) -> Option<&[u8]> {
        match &self.body {
            PayloadBody::Bytes(bytes)
                if matches!(self.mime.as_str(), "image/png" | "image/jpeg") =>
            {
                Some(bytes)
            }

            _ => None,
        }
    }

    /// The content of a plain text that is in memory.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match &self.body {
            PayloadBody::Bytes(bytes) if self.mime.starts_with("text/plain") => {
                std::str::from_utf8(bytes).ok()
            }

            _ => None,
        }
    }

    /// The same generated content once more, without copying it.
    ///
    /// It can be read again as soon as nobody reads the first one any more.
    /// Returns `None` for a file, which is on the disk anyway.
    #[must_use]
    pub fn share(&mut self) -> Option<Self> {
        let length = self.len();

        if let PayloadBody::Bytes(bytes) = &mut self.body {
            self.body = PayloadBody::Reader {
                reader: SharedReader::new(Cursor::new(std::mem::take(bytes))),
                length,
            };
        }

        let PayloadBody::Reader { reader, .. } = &self.body else {
            return None;
        };

        Some(Self {
            body: PayloadBody::Reader {
                reader: reader.clone(),
                length,
            },
            filename: self.filename.clone(),
            mime: self.mime.clone(),
        })
    }

    /// Open a file for streaming without transcoding it, retaining HDR and other metadata.
    ///
    /// # Errors
    ///
    /// Returns an error when the path cannot be read.
    pub fn from_path(path: &Path) -> Result<Self> {
        // This comes before opening it: a pipe would keep everybody waiting, and Windows
        // opens no folder.
        let found = path.metadata().map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                anyhow::anyhow!("There is no file at {}", path.display())
            } else {
                anyhow::Error::new(error).context(format!("Could not look at {}", path.display()))
            }
        })?;

        anyhow::ensure!(
            !found.is_dir(),
            "Folders cannot be uploaded. Choose a single file instead."
        );
        anyhow::ensure!(
            found.is_file(),
            "{} is a device and not a file",
            path.display()
        );
        // A link can lead into another folder. Some drives of Windows tell no real path.
        let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());

        Self::from_opened(path, open(&target))
    }

    /// The same for a file that `ShareR` has saved itself.
    ///
    /// Another program can have put a link in its place.
    /// One that leads out of the folder is refused, because nobody has chosen what is there.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read, or is such a link.
    pub fn from_capture(path: &Path) -> Result<Self> {
        let Place(folder, name) =
            locate(path).with_context(|| format!("Could not look at {}", path.display()))?;
        let found = folder.metadata(&name).map_err(|error| {
            let is_link = || {
                folder
                    .symlink_metadata(&name)
                    .is_ok_and(|found| found.is_symlink())
            };

            if error.kind() == ErrorKind::NotFound {
                anyhow::anyhow!("There is no file at {}", path.display())
            } else if is_link() {
                anyhow::anyhow!("{} is a link that leads out of its folder", path.display())
            } else {
                anyhow::Error::new(error).context(format!("Could not look at {}", path.display()))
            }
        })?;

        anyhow::ensure!(
            found.is_file(),
            "{} is a device and not a file",
            path.display()
        );

        Self::from_opened(path, folder.open(name).map_err(Into::into))
    }

    /// Load a generated capture from a temporary file into memory.
    ///
    /// The returned payload can be saved after its temporary source file is removed.
    ///
    /// # Errors
    ///
    /// Returns an error when the path cannot be read or its size cannot fit in memory.
    pub fn from_generated_path(path: &Path) -> Result<Self> {
        let mut payload = Self::from_path(path)?;
        let capacity = usize::try_from(payload.len()).context("generated capture is too large")?;
        let PayloadBody::File { file, .. } = &mut payload.body else {
            unreachable!("from_path always creates a file-backed payload");
        };
        let mut bytes = Vec::with_capacity(capacity);

        file.read_to_end(&mut bytes)
            .context("failed to buffer generated capture")?;
        payload.body = PayloadBody::Bytes(bytes);

        Ok(payload)
    }

    /// Remove identifying EXIF, XMP, IPTC, comments, and PNG text without recompressing pixels.
    ///
    /// JPEG, PNG, WebP, and GIF are detected from their bytes, including renamed images.
    /// Color profiles, the gain map of an HDR picture, and how a photo has to be turned stay.
    /// What lies behind the picture goes, for example the film of a motion photo.
    /// File and reader payloads stay streamed.
    ///
    /// # Errors
    ///
    /// Photos and videos of other formats lead to [`MetadataStays`].
    /// A video that holds nothing but its pictures does not, like a recording of `ShareR`.
    /// So do images that are damaged, or that could look different without their metadata.
    /// If the content is unknown, the name decides whether it is a photo or a video.
    /// Any other error is about reading the file. The payload is the same as before in both cases.
    pub fn remove_exif(&mut self) -> Result<()> {
        let (header, count) = self.inspect(read_header)?;
        let Some(format) = sniff(&header) else {
            if let Some(name) = stays::format(&header) {
                let is_harmless = match name {
                    "MP4" => self.inspect(tells_nothing)?,
                    // Plain sound comes in the same containers, and only a name of its own tells
                    // that. A video that is called .mp3 is still a video.
                    "WMV" => self.mime == "audio/x-ms-wma",
                    "RealMedia" => self.mime == "audio/x-pn-realaudio",
                    _ => false,
                };

                if is_harmless {
                    return Ok(());
                }

                return Err(MetadataStays::Format(name).into());
            }

            let claimed = match MetadataFormat::claimed(&self.mime) {
                Some(claimed) => Some(MetadataStays::File {
                    format: claimed.name(),
                    reason: "its content is something else".into(),
                }),

                None => stays::claimed(&self.mime, &header[..count]),
            };

            return claimed.map_or(Ok(()), |stays| Err(stays.into()));
        };
        let stripped_body = match &mut self.body {
            PayloadBody::Bytes(bytes) => strip_in_place(bytes, format).map(|_| None),
            PayloadBody::File { file, length } => strip_to_file(file, *length, format),
            PayloadBody::Reader { reader, length } => strip_to_file(reader, *length, format),
        }
        .map_err(|error| stays::explain(format.name(), error))?;

        if self.mime != format.mime() {
            format.mime().clone_into(&mut self.mime);
        }

        if let Some((reader, length)) = stripped_body {
            self.body = PayloadBody::Reader {
                reader: SharedReader::new(reader),
                length,
            };
        }

        Ok(())
    }

    /// Save an in-memory generated capture without replacing an existing file.
    ///
    /// A numeric suffix is added when the requested filename already exists.
    /// Nothing has that name before it is complete, because `ShareR` can end at any time.
    /// Whatever another program does to that file, this payload stays as it is.
    ///
    /// # Errors
    ///
    /// Returns an error for non-generated payloads, unsafe filenames, or filesystem failures.
    pub fn save_generated_copy(&mut self, directory: &Path) -> Result<PathBuf> {
        self.save_generated(directory, false, HAND_OVER)
    }

    /// The same for a capture that nobody uploads any more.
    ///
    /// The file of a recording is moved if that is possible. A copy takes time and space.
    /// This payload then reads the file that every other program can change.
    ///
    /// # Errors
    ///
    /// Returns an error for non-generated payloads, unsafe filenames, or filesystem failures.
    pub fn move_generated(&mut self, directory: &Path) -> Result<PathBuf> {
        self.save_generated(directory, true, HAND_OVER)
    }

    /// Whether this is a recording that another start of `ShareR` finds in its file.
    #[must_use]
    pub fn outlives_program(&self) -> bool {
        matches!(&self.body, PayloadBody::Reader { reader, .. } if reader.lock().recording.is_some())
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> Option<&[u8]> {
        match &self.body {
            PayloadBody::Bytes(bytes) => Some(bytes),
            PayloadBody::File { .. } | PayloadBody::Reader { .. } => None,
        }
    }

    /// Give a generated capture a file with its name. Only a recording can be moved.
    fn save_generated(
        &mut self,
        directory: &Path,
        may_move: bool,
        hand_over: HandOver,
    ) -> Result<PathBuf> {
        if matches!(self.body, PayloadBody::File { .. }) {
            bail!("only generated in-memory captures can be stored locally");
        }

        let filename = PathBuf::from(&self.filename);

        anyhow::ensure!(
            filename.file_name() == Some(filename.as_os_str()),
            "generated capture filename is not a plain filename"
        );

        Dir::create_ambient_dir_all(directory, ambient_authority())
            .with_context(|| format!("failed to create {}", directory.display()))?;
        let output = Dir::open_ambient_dir(directory, ambient_authority())
            .with_context(|| format!("failed to open {}", directory.display()))?;
        let mut part = format!(".{}.part", self.filename);

        if let PayloadBody::Reader { reader, .. } = &self.body {
            let mut source = reader.lock();

            if let Some(Place(folder, recording)) = &source.recording {
                // The last session may have ended while it was copied, and left a part behind.
                // The start of its own name tells that from a part which another program is just
                // writing. The rest can be a title that this drive refuses.
                let own = recording.file_prefix().unwrap_or_default();

                part = format!(".{}.{}.part", own.display(), self.filename);
                let _ = output.remove_file(&part);

                // On another drive it has to be copied.
                if may_move
                    && let Ok(name) = publish(&output, &filename, |name| {
                        folder.rename(recording, &output, name)
                    })
                {
                    source.recording = None;

                    return Ok(directory.join(name));
                }
            }
        }

        let (part, mut file) = create_new(&output, Path::new(&part))?;

        // A network drive can take every byte and tell only afterwards that it is full.
        let written = self
            .write_to(&mut file)
            .and_then(|()| hand_over(&file).context("failed to write local capture"));

        drop(file);

        let saved = written.and_then(|()| {
            publish(&output, &filename, |name| {
                output.rename(&part, &output, name)
            })
        });

        match saved {
            Ok(name) => {
                self.discard_recording();

                Ok(directory.join(name))
            }

            Err(error) => {
                let _ = output.remove_file(&part);

                Err(error)
            }
        }
    }

    fn write_to(&mut self, file: &mut impl Write) -> Result<()> {
        match &mut self.body {
            PayloadBody::Bytes(bytes) => file
                .write_all(bytes)
                .context("failed to write local capture"),

            PayloadBody::Reader { reader, .. } => {
                let copied = reader
                    .rewind()
                    .and_then(|()| std::io::copy(reader, file))
                    .context("failed to stream local capture");
                let rewound = reader.rewind().context("failed to rewind local capture");

                copied.and(rewound)
            }

            PayloadBody::File { .. } => Err(anyhow::anyhow!(
                "only generated in-memory captures can be stored locally"
            )),
        }
    }

    /// Remove the file of a recording, unless a folder of captures has got it.
    fn discard_recording(&self) {
        if let PayloadBody::Reader { reader, .. } = &self.body
            && let Some(Place(folder, name)) = reader.lock().recording.take()
        {
            let _ = folder.remove_file(name);
        }
    }

    /// A payload with the name of `path`, whose file is open already.
    fn from_opened(path: &Path, file: Result<File>) -> Result<Self> {
        let filename = path
            .file_name()
            .context("selected upload path has no filename")?
            .to_string_lossy()
            .into_owned();
        let file = file.with_context(|| format!("Could not open {}", path.display()))?;
        let length = file
            .metadata()
            .with_context(|| format!("Could not look at {}", path.display()))?
            .len();
        let mime = mime_guess::from_path(path)
            .first_or_octet_stream()
            .essence_str()
            .to_owned();

        Ok(Self {
            body: PayloadBody::File { file, length },
            filename,
            mime,
        })
    }

    /// Look into the content, wherever it is.
    fn inspect<T>(&mut self, look: fn(&mut dyn ReadSeek, u64) -> Result<T>) -> Result<T> {
        let length = self.len();

        match &mut self.body {
            PayloadBody::Bytes(bytes) => look(&mut Cursor::new(bytes.as_slice()), length),
            PayloadBody::File { file, .. } => look(file, length),
            PayloadBody::Reader { reader, .. } => look(reader, length),
        }
    }

    fn into_part_with_progress<F>(
        self,
        transfer: Arc<Transfer>,
        progress: F,
    ) -> Result<multipart::Part>
    where
        F: Fn(u64, u64) + Send + 'static,
    {
        let (reader, length) = match self.body {
            PayloadBody::Bytes(bytes) => {
                let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);

                (PayloadReader::Bytes(Cursor::new(bytes)), length)
            }

            PayloadBody::File { file, length } => (PayloadReader::File(file), length),

            PayloadBody::Reader { mut reader, length } => {
                reader
                    .rewind()
                    .context("failed to rewind the upload payload")?;

                (PayloadReader::Reader(reader), length)
            }
        };
        // The host is told this length. Another program can still be adding to the file, and more
        // than this would take the place of the end of the request.
        let reader = ProgressReader::new(reader.take(length), length, progress);
        let stream = futures_util::stream::unfold(Some(reader), move |state| {
            let transfer = Arc::clone(&transfer);

            async move {
                let mut reader = state?;
                let mut buffer = vec![0_u8; UPLOAD_CHUNK_BYTES];
                let read = reader.read(&mut buffer);

                transfer.step();

                if reader.is_at_end() {
                    transfer.sent();
                }

                match read {
                    Ok(0) => None,

                    Ok(read) => {
                        buffer.truncate(read);
                        Some((Ok::<_, std::io::Error>(buffer), Some(reader)))
                    }

                    Err(error) => Some((Err(error), None)),
                }
            }
        });
        let body = reqwest::Body::wrap_stream(stream);
        let part = multipart::Part::stream_with_length(body, length);

        // In front of a line break the client only puts a backslash, and the host would read the
        // rest of the name as headers of this part.
        part.file_name(self.filename.replace(['\r', '\n'], "-"))
            .mime_str(&self.mime)
            .context("invalid upload MIME type")
    }
}

enum PayloadReader {
    Bytes(Cursor<Vec<u8>>),
    File(File),
    Reader(SharedReader),
}

impl Read for PayloadReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Bytes(reader) => reader.read(buffer),
            Self::File(reader) => reader.read(buffer),
            Self::Reader(reader) => reader.read(buffer),
        }
    }
}

struct ProgressReader<R, F> {
    inner: R,
    total: u64,
    transferred: u64,
    last_percent: u8,
    progress: F,
}

impl<R, F> ProgressReader<R, F> {
    const fn new(inner: R, total: u64, progress: F) -> Self {
        Self {
            inner,
            total,
            transferred: 0,
            last_percent: 0,
            progress,
        }
    }

    const fn is_at_end(&self) -> bool {
        self.transferred >= self.total
    }
}

impl<R, F> Read for ProgressReader<R, F>
where
    R: Read,
    F: Fn(u64, u64),
{
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer)?;

        self.transferred = self
            .transferred
            .saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        let transferred = self.transferred.min(self.total);
        let percent = transferred
            .saturating_mul(100)
            .checked_div(self.total)
            .and_then(|percent| u8::try_from(percent).ok())
            .unwrap_or(100);

        if percent > self.last_percent || read == 0 {
            self.last_percent = percent;
            (self.progress)(transferred, self.total);
        }

        Ok(read)
    }
}

/// Create an empty file under the first name that is free.
fn create_new(folder: &Dir, filename: &Path) -> Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();

    options.write(true).create_new(true);

    #[cfg(unix)]
    options.mode(0o600);

    for index in 0..10_000 {
        let candidate = available_filename(filename, index);

        match folder.open_with(&candidate, &options) {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).context("failed to create local capture"),
        }
    }

    bail!("too many local captures share the same filename")
}

/// Waits until the drive has taken what was written, and tells what went wrong.
type HandOver = fn(&File) -> std::io::Result<()>;

#[cfg(not(unix))]
const HAND_OVER: HandOver = File::sync_all;

/// `File::sync_all` asks a Mac for more than this, which its network drives refuse.
#[cfg(unix)]
const HAND_OVER: HandOver = |file| {
    use rustix::io::Errno;

    // Linux has one number for the last two, a Mac has two.
    const UNKNOWN: [Errno; 4] = [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP];

    match rustix::fs::fsync(file) {
        // A drive that does not know the request has nothing to tell.
        Err(error) if UNKNOWN.contains(&error) => Ok(()),
        result => Ok(result?),
    }
};

/// Let `rename` give a complete file the first name that is free.
///
/// Some drives cannot rename a file without replacing another one.
/// An empty file takes the name first, so that this is the only one to be replaced.
fn publish(
    folder: &Dir,
    filename: &Path,
    rename: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<PathBuf> {
    let (name, placeholder) = create_new(folder, filename)?;

    drop(placeholder);

    if let Err(error) = rename(&name) {
        let _ = folder.remove_file(&name);

        return Err(error).context("failed to name the local capture");
    }

    Ok(name)
}

fn available_filename(filename: &Path, index: u32) -> PathBuf {
    if index == 0 {
        return filename.to_owned();
    }

    let stem = filename
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("capture");
    let extension = filename.extension().and_then(|value| value.to_str());
    let candidate = extension.map_or_else(
        || format!("{stem}-{index}"),
        |extension| format!("{stem}-{index}.{extension}"),
    );

    PathBuf::from(candidate)
}

/// Blocking client intended to run on the application's upload worker.
#[derive(Debug)]
pub struct UploadClient {
    client: Client,
    /// Nothing only while the client goes away.
    runtime: Option<tokio::runtime::Runtime>,
    silence: Duration,
    target: UploadTarget,
}

impl UploadClient {
    /// Build an uploader for a validated built-in or custom target.
    ///
    /// # Errors
    ///
    /// Returns an error if the target, URL, credential, or HTTP client is invalid.
    pub fn for_target(target: &UploadTarget, route: &UploadRoute) -> Result<Self> {
        Self::for_target_with_timeouts(target, route, DEFAULT_UPLOAD_TIMEOUTS)
    }

    /// Upload a payload with the requested deletion lifetime, or zero for server retention.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid lifetimes, HTTP failures, or malformed responses.
    pub fn upload(&self, payload: UploadPayload, lifetime_seconds: u32) -> Result<UploadReceipt> {
        let cancellation = UploadCancellation::new();

        self.upload_with_progress_and_cancellation(
            payload,
            lifetime_seconds,
            &cancellation,
            |_transferred, _total| {},
        )
    }

    /// Upload a payload with progress reporting and cooperative cancellation.
    ///
    /// # Errors
    ///
    /// Returns an error for cancellation, timeouts, invalid input, HTTP failures, or malformed responses.
    /// [`is_upload_unanswered`] tells whether the host may have the file all the same.
    pub fn upload_with_progress_and_cancellation<F>(
        &self,
        payload: UploadPayload,
        lifetime_seconds: u32,
        cancellation: &UploadCancellation,
        progress: F,
    ) -> Result<UploadReceipt>
    where
        F: Fn(u64, u64) + Send + 'static,
    {
        validate_lifetime(lifetime_seconds)?;

        if cancellation.is_cancelled() {
            return Err(UploadCancelled.into());
        }

        let runtime = self.runtime.as_ref().context("the upload has ended")?;

        self.target.kind.validate_payload(&payload)?;
        let url = self.target.kind.endpoint(&self.target, lifetime_seconds)?;
        let transfer = Arc::new(Transfer::default());
        let (form, metadata) = self.form(payload, Arc::clone(&transfer), progress)?;
        let upload = async {
            let response = self
                .client
                .post(url)
                .multipart(form)
                .send()
                .await
                .map_err(interrupted)?;
            let status = response.status();

            transfer.step();
            let mut chunks = response.bytes_stream();
            let mut body = Vec::with_capacity(4_096);

            while let Some(chunk) = chunks.next().await {
                let chunk = chunk.map_err(interrupted)?;

                transfer.step();
                anyhow::ensure!(
                    body.len().saturating_add(chunk.len()) <= MAX_RESPONSE_BYTES,
                    "uploader response exceeded {MAX_RESPONSE_BYTES} bytes"
                );
                body.extend_from_slice(&chunk);
                tokio::task::yield_now().await;
            }

            Ok::<_, anyhow::Error>((status, body))
        };
        let given_up = transfer.given_up(cancellation, self.silence);
        let answer = runtime.block_on(async {
            futures_util::pin_mut!(upload);
            futures_util::pin_mut!(given_up);

            match future::select(upload, given_up).await {
                future::Either::Left((result, _)) => result,
                future::Either::Right((reason, _)) => Err(reason),
            }
        });
        let (status, body) = answer.map_err(|error| transfer.explained(error))?;

        if !status.is_success() {
            return Err(match status.as_u16() {
                // These come from a gateway, and the host behind it may have the whole file.
                // Trying again could publish it twice, so only the answer itself is told.
                502 | 504 | 524 if transfer.is_sent() => {
                    transfer.explained(self.target.answered(status, &body).into())
                }

                _ => self.target.refused(status, &body),
            });
        }

        self.receipt(&body, metadata)
            .map_err(|error| transfer.explained(self.without_echo(error, &body)))
    }

    /// What the host gets to know about a file, and what the history keeps.
    fn form<F>(
        &self,
        mut payload: UploadPayload,
        transfer: Arc<Transfer>,
        progress: F,
    ) -> Result<(multipart::Form, providers::ResponseMetadata)>
    where
        F: Fn(u64, u64) + Send + 'static,
    {
        let kind = self.target.kind;
        let metadata = providers::ResponseMetadata {
            filename: payload.filename.clone(),
            size_bytes: payload.len(),
        };

        payload.filename = kind.name_for_host(payload.filename);
        let part = payload.into_part_with_progress(transfer, progress)?;

        Ok((kind.form(part, &self.target), metadata))
    }

    /// Hide what the host has sent back in an answer that could not be read.
    fn without_echo(&self, error: anyhow::Error, body: &[u8]) -> anyhow::Error {
        // These are our own words.
        if error.is::<Rejected>() || error.is::<Unanswered>() {
            return error;
        }

        let told = if let Some(deletions) = deletions_in(&String::from_utf8_lossy(body)) {
            let told = self.target.without_secrets(&format!("{error:#}"));

            without_all(&told, &deletions)
        } else {
            // Only the causes of an error quote the answer.
            error.to_string()
        };

        Details(told).into()
    }

    /// Read the links that the host has answered with.
    fn receipt(&self, body: &[u8], metadata: providers::ResponseMetadata) -> Result<UploadReceipt> {
        let mut receipt = self.target.kind.parse(body, &self.target, metadata)?;

        receipt.link = response_link(&receipt.link, "public link")?;

        if !receipt.delete_url.is_empty() {
            receipt.delete_url = response_link(&receipt.delete_url, "deletion URL")?;
            // Everybody who gets this link could delete the file.
            anyhow::ensure!(
                !is_same_link(&receipt.link, &receipt.delete_url),
                Unanswered::OnlyDeletionLink
            );
            // This text of the host is shown in the history.
            receipt.expires_at = without_all(&receipt.expires_at, &keys_in(&receipt.delete_url));
        }

        if receipt.expires_at.is_empty() {
            receipt.expires_at = retention::description(&self.target);
        }

        Ok(receipt)
    }

    fn for_target_with_timeouts(
        target: &UploadTarget,
        route: &UploadRoute,
        timeouts: UploadTimeouts,
    ) -> Result<Self> {
        target.validate()?;
        let default_headers = target.kind.headers(target)?;

        ensure_tls_provider();
        let builder = Client::builder()
            .connect_timeout(timeouts.connect)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .default_headers(default_headers)
            .user_agent(concat!("sharer/", env!("CARGO_PKG_VERSION")));
        // Without this, reqwest lets Linux end a connection that takes nothing for 30 seconds.
        // That would be half of the silence that a host is allowed.
        #[cfg(target_os = "linux")]
        let builder = builder.tcp_user_timeout(timeouts.silence);
        let builder = match route {
            UploadRoute::Direct => {
                let endpoint = target.kind.endpoint(target, 0)?;

                match windows_https_proxy(endpoint.as_str()) {
                    Some(proxy) => builder.proxy(proxy),
                    None => builder,
                }
            }

            UploadRoute::Socks5(url) => builder
                .no_proxy()
                .proxy(reqwest::Proxy::all(url).context("invalid SOCKS5 proxy URL")?),
        };
        let client = builder.build().context("failed to build HTTP client")?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to initialize the upload runtime")?;

        Ok(Self {
            client,
            runtime: Some(runtime),
            silence: timeouts.silence,
            target: target.clone(),
        })
    }
}

impl Drop for UploadClient {
    /// The system may still be looking up the host, and cannot be interrupted.
    ///
    /// Nothing else runs beside the upload, so nobody has to wait for the end of that.
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(SHUTDOWN_TIMEOUT);
        }
    }
}

pub(super) fn plain_receipt(
    body: &[u8],
    filename: String,
    size_bytes: u64,
) -> Result<UploadReceipt> {
    let link = std::str::from_utf8(body)
        .context("uploader returned non-UTF-8 text")?
        .trim()
        .to_owned();

    Ok(UploadReceipt {
        original_name: filename,
        size_bytes,
        link,
        delete_url: String::new(),
        expires_at: String::new(),
    })
}

/// Validate a configured uploader endpoint.
///
/// # Errors
///
/// Returns an error when the value is not an absolute HTTP or HTTPS URL.
pub fn validate_uploader_url(endpoint: &str) -> Result<()> {
    let _ = parse_uploader_url(endpoint)?;

    Ok(())
}

/// Validate one optional custom HTTP request header without exposing its value.
///
/// # Errors
///
/// Returns an error for an empty/invalid name or a value containing forbidden bytes.
pub fn validate_upload_header(name: &str, value: &str) -> Result<()> {
    if name.trim().is_empty() {
        anyhow::ensure!(
            value.is_empty(),
            "custom header value requires a header name"
        );

        return Ok(());
    }

    let _ = custom_header_map(name, value)?;

    Ok(())
}

fn custom_header_map(name: &str, value: &str) -> Result<HeaderMap> {
    let name =
        HeaderName::from_bytes(name.trim().as_bytes()).context("invalid custom header name")?;

    anyhow::ensure!(
        !is_reserved_upload_header(&name),
        "custom header name is controlled by the HTTP uploader"
    );
    let mut value = HeaderValue::from_str(value).context("invalid custom header value")?;

    value.set_sensitive(true);
    let mut headers = HeaderMap::with_capacity(1);

    headers.insert(name, value);

    Ok(headers)
}

fn is_reserved_upload_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "host"
            | "content-length"
            | "content-type"
            | "transfer-encoding"
            | "connection"
            | "proxy-connection"
            | "keep-alive"
            | "upgrade"
            | "trailer"
            | "te"
            | "expect"
    )
}

/// Ensure the Linux Rustls backend has a process-wide cryptography provider.
///
/// Other supported platforms use their native TLS backend, so this is a no-op there.
#[cfg(target_os = "linux")]
pub fn ensure_tls_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

#[cfg(not(target_os = "linux"))]
pub const fn ensure_tls_provider() {}

fn parse_uploader_url(endpoint: &str) -> Result<Url> {
    let endpoint = endpoint.trim();

    anyhow::ensure!(!endpoint.is_empty(), "uploader URL is not configured");
    let url = Url::parse(endpoint).context("uploader URL is invalid")?;

    anyhow::ensure!(
        matches!(url.scheme(), "http" | "https") && url.host().is_some(),
        "uploader URL must be an absolute HTTP or HTTPS URL"
    );
    Ok(url)
}

/// Normalize the configured destination used to bind a custom request header.
///
/// # Errors
///
/// Returns an error for invalid HTTP(S) endpoints.
pub fn canonical_uploader_endpoint(endpoint: &str) -> Result<String> {
    let mut url = parse_uploader_url(endpoint)?;

    // Fragments are never sent in an HTTP request. Paths and query parameters remain
    // part of the authorization boundary, even when two endpoints share an origin.
    url.set_fragment(None);
    Ok(url.into())
}

fn response_link(value: &str, description: &str) -> Result<String> {
    web_link(value).with_context(|| format!("uploader returned an invalid {description}"))
}

/// Bring a link into the spelling that is safe to store, copy, and open.
///
/// A host decides what stands in its answer.
/// After a line break in a link, a terminal would run the rest of it.
/// A control character can hide where the link leads.
/// The spelling of the parser has neither: it is ASCII without white space.
///
/// # Errors
///
/// Returns an error unless `value` is an absolute HTTP or HTTPS address.
pub fn web_link(value: &str) -> Result<String> {
    let url = Url::parse(value).context("the address is invalid")?;

    anyhow::ensure!(
        matches!(url.scheme(), "http" | "https") && url.host().is_some(),
        "it is no HTTP or HTTPS address"
    );
    Ok(url.into())
}

/// Replace the lifetime in the address of a server.
///
/// Everything else keeps its order and its spelling, because a server can compare them.
/// Only the parser has encoded what may not stand in a query, such as a space.
fn endpoint_with_lifetime(endpoint: &Url, lifetime_seconds: u32) -> Url {
    let is_lifetime = |parameter: &str| {
        url::form_urlencoded::parse(parameter.as_bytes()).any(|(name, _value)| name == "time")
    };
    let requested = (lifetime_seconds != 0).then(|| format!("time={lifetime_seconds}"));
    // Remove all saved lifetime parameters even when no expiry is requested.
    // A bare `time=0` may have a different meaning to a custom server.
    let query = endpoint
        .query()
        .filter(|query| !query.is_empty())
        .into_iter()
        .flat_map(|query| query.split('&'))
        .filter(|parameter| !is_lifetime(parameter))
        .chain(requested.as_deref())
        .collect::<Vec<_>>()
        .join("&");
    let mut url = endpoint.clone();

    url.set_query((!query.is_empty()).then_some(&query));
    url
}

/// Successful upload response.
#[derive(Clone, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UploadReceipt {
    pub original_name: String,
    #[serde(rename = "size")]
    pub size_bytes: u64,
    pub link: String,
    #[serde(rename = "deleteLink")]
    pub delete_url: String,
    #[serde(default)]
    pub expires_at: String,
}

/// Leaves out the deletion link: anybody who reads it can delete the upload.
impl std::fmt::Debug for UploadReceipt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UploadReceipt")
            .field("original_name", &self.original_name)
            .field("size_bytes", &self.size_bytes)
            .field("link", &self.link)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
