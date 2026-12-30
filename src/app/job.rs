//! Background worker: recordings, files of captures, uploads, and history records.

use std::{
    cell::Cell,
    convert::Infallible,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    time::Instant,
};

use anyhow::{Context as _, Result};
use sharer::{
    capture::{Canceled, ChosenRegion, RegionPixels},
    clipboard::{self, ImageSource},
    config::{CaptureNamingConfig, CaptureResolution, RecordingFormat},
    history::HistoryEntry,
    proxy::preferred_upload_route,
    storage::{LocalFile, PlatformStorage, look_for_local_file},
    upload::{
        Explanation, MetadataStays, UploadCancellation, UploadClient, UploadPayload, UploadReceipt,
        UploadTarget, is_key_refused, is_upload_cancelled, is_upload_timeout, is_upload_unanswered,
    },
};

use crate::{
    keep::{Save, keep},
    naming::name_for_host,
};

use super::{
    desktop::DesktopEvent,
    excerpt::Excerpt,
    fault::{FAULT, contained},
    picture_file::Stamp,
    result::FILE_CHANGED,
    settings::obstacle,
    state::{Copied, Failure, JobFile, RefusedFolder, Tone, append_sentence, link_has_ended},
};

/// Nobody reads it: the question takes its place.
const UNSEEN: &str = "The copied text was not uploaded";
/// Why the file of a capture can have metadata.
const CHANGED: &str = "The file seems to have changed since ShareR saved it";

#[derive(Debug)]
pub(crate) enum JobSource {
    File(PathBuf),
    /// A file that `ShareR` has saved, but that no record keeps.
    ExistingLocal(HistoryEntry),
    /// The file of a record. The link goes into it, unless it has a link that has ended.
    ///
    /// Such a record stays as it is, because of its deletion link.
    /// A new link is a new record, and so is an upload that the host has not answered.
    History(HistoryEntry),
    Clipboard,
    /// What the user wants to upload just as it is.
    ///
    /// This is a photo or a video with its metadata, or a text that was copied.
    AsItIs {
        payload: UploadPayload,
        /// What is known about the capture in whose place the file was found.
        ///
        /// Its record gets the link, and the host gets no window title.
        capture: Option<Box<HistoryEntry>>,
    },
    Prepared {
        payload: UploadPayload,
        /// What the capture could not have, although there is a file.
        warning: Option<String>,
        save_directory: Option<PathBuf>,
        /// The host had all of it once, but has not answered. So it may be public.
        is_unanswered: bool,
    },
    /// The pixels are all there is. Whatever the screen shows by now does not matter.
    RegionCapture {
        pixels: RegionPixels,
        filename_stem: String,
        save_directory: Option<PathBuf>,
    },
    Recording {
        region: ChosenRegion,
        stop: Receiver<()>,
        filename_stem: String,
        frames_per_second: u32,
        max_seconds: u32,
        max_gib: u32,
        format: RecordingFormat,
        capture_resolution: CaptureResolution,
        shows_pointer: bool,
        save_directory: Option<PathBuf>,
        /// The window is away for as long as frames are taken.
        restore_window: bool,
    },
}

impl JobSource {
    /// Whether the worker writes a new capture to a folder before anything else.
    pub(super) const fn keeps_local_copy(&self) -> bool {
        match self {
            Self::Prepared { save_directory, .. }
            | Self::RegionCapture { save_directory, .. }
            | Self::Recording { save_directory, .. } => save_directory.is_some(),
            Self::File(_)
            | Self::ExistingLocal(_)
            | Self::History(_)
            | Self::Clipboard
            | Self::AsItIs { .. } => false,
        }
    }

    /// Whether `ShareR` makes the file itself, so that no record can mean it yet.
    pub(super) const fn is_new_capture(&self) -> bool {
        match self {
            Self::Prepared { .. } | Self::RegionCapture { .. } | Self::Recording { .. } => true,
            Self::File(_)
            | Self::ExistingLocal(_)
            | Self::History(_)
            | Self::Clipboard
            | Self::AsItIs { .. } => false,
        }
    }

    /// Whether an earlier upload of a new capture got no answer.
    pub(super) const fn is_unanswered(&self) -> bool {
        matches!(
            self,
            Self::Prepared {
                is_unanswered: true,
                ..
            }
        )
    }

    /// What is known about the file before the worker has opened it.
    pub(super) fn file(&self) -> Option<JobFile> {
        match self {
            Self::File(path) => path.file_name().map(|name| JobFile {
                name: name.to_string_lossy().into_owned(),
                origin: Some(path.clone()),
                ..JobFile::default()
            }),

            Self::ExistingLocal(entry) | Self::History(entry) => Some(JobFile {
                name: entry.filename.clone(),
                size_bytes: entry.size_bytes,
                ..JobFile::default()
            }),

            Self::AsItIs { payload, .. } => Some(JobFile::of(payload)),

            Self::Prepared {
                payload,
                save_directory,
                ..
            } => Some(JobFile {
                is_only_copy: save_directory.is_none(),
                ..JobFile::of(payload)
            }),

            Self::Clipboard | Self::RegionCapture { .. } | Self::Recording { .. } => None,
        }
    }
}

impl JobFile {
    pub(super) fn of(payload: &UploadPayload) -> Self {
        Self {
            name: payload.filename.clone(),
            size_bytes: payload.len(),
            excerpt: Excerpt::of(payload),
            ..Self::default()
        }
    }
}

#[derive(Debug)]
pub(crate) struct Job {
    pub source: JobSource,
    pub upload: Option<UploadOptions>,
    /// What the file was like whose picture the user has seen. Any other file stays here.
    pub shown: Option<Stamp>,
    pub remove_exif: bool,
    /// Whether a new screenshot goes to the clipboard as well.
    pub copy_image: bool,
    pub cancellation: Arc<UploadCancellation>,
}

impl Job {
    /// Where the file goes, unless it stays on this computer.
    pub(super) fn host(&self) -> Option<UploadTarget> {
        self.upload.as_ref().map(|upload| upload.uploader.clone())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UploadOptions {
    pub uploader: UploadTarget,
    pub lifetime_seconds: u32,
    pub require_tor: bool,
    pub copy_link: bool,
    /// Decides which names of captures a host gets to read.
    pub naming: CaptureNamingConfig,
}

#[derive(Debug)]
pub(crate) enum JobResult {
    /// A recording takes no more frames, also if it has stopped by itself.
    ///
    /// Nothing of `ShareR` can end up in it any more.
    CaptureComplete {
        restore_window: bool,
    },
    /// The upload is about to start.
    FileReady {
        file: JobFile,
        /// A new capture that this job has just saved. Its record may be missing.
        saved: Option<Box<HistoryEntry>>,
    },
    Success(Box<ProcessedUpload>),
    Error {
        failure: Failure,
        payload: Option<Box<UploadPayload>>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FailureStage {
    /// The system does not let `ShareR` see the screen.
    Access,
    Capture,
    /// A recording was stopped before it had a single frame.
    CaptureCanceled,
    Save,
    Settings,
    /// There was nothing to upload, or it could not be read.
    Source,
    /// The file is another one than the user has seen, so nothing was sent.
    Changed,
    /// `ShareR` cannot remove the metadata, so somebody has to decide.
    Metadata,
    /// A copied text can be anything, also a password. Somebody has to see it first.
    Unseen,
    Upload,
    /// The host does not accept the key or login, or asks for one.
    UploadKey,
    UploadCancelled,
    UploadTimedOut,
    /// The host has everything, but its answer never came or named no link.
    UploadUnanswered,
}

impl FailureStage {
    /// Headline of the status after such a failure.
    pub(crate) const fn status(self) -> &'static str {
        match self {
            Self::Access => "No access to the screen",
            Self::Capture => "Capture failed",
            Self::CaptureCanceled => "Recording canceled",
            Self::Save => "Save failed",
            Self::Settings => "Settings incomplete",
            Self::Changed | Self::Metadata | Self::Unseen => "Not uploaded",
            Self::Source | Self::Upload | Self::UploadKey => "Upload failed",
            Self::UploadCancelled => "Upload canceled",
            Self::UploadTimedOut => "Upload timed out",
            Self::UploadUnanswered => "Upload not confirmed",
        }
    }

    pub(crate) const fn tone(self) -> Tone {
        match self {
            Self::Changed | Self::CaptureCanceled | Self::UploadCancelled | Self::Unseen => {
                Tone::Neutral
            }

            // The file may be public, and nobody knows. Or it waits for a decision.
            Self::UploadUnanswered | Self::Metadata => Tone::Caution,

            Self::Access
            | Self::Capture
            | Self::Save
            | Self::Settings
            | Self::Source
            | Self::Upload
            | Self::UploadKey
            | Self::UploadTimedOut => Tone::Failure,
        }
    }

    /// Whether the same can work a moment later, although nobody has changed a setting.
    pub(crate) const fn can_pass(self) -> bool {
        !matches!(self, Self::Settings | Self::UploadKey)
    }

    /// Whether it is about the way to the host, and not about the file.
    pub(crate) const fn is_about_the_host(self) -> bool {
        matches!(
            self,
            Self::Upload | Self::UploadKey | Self::UploadTimedOut | Self::UploadUnanswered
        )
    }
}

/// Why the worker has no result.
#[derive(Debug)]
pub(crate) struct JobFailure {
    pub failure: Failure,
    /// What waits for a decision after [`FailureStage::Metadata`] or [`FailureStage::Unseen`].
    ///
    /// Otherwise it is a new capture that no folder has taken. It exists nowhere else.
    pub payload: Option<Box<UploadPayload>>,
}

impl JobFailure {
    pub(super) fn new(error: &anyhow::Error, stage: FailureStage) -> Self {
        let explained = Explanation::of(error.as_ref());

        Self::from(Failure {
            details: explained.details,
            ..Failure::new(stage, explained.words)
        })
    }

    fn with_payload(self, payload: UploadPayload) -> Self {
        Self {
            payload: Some(Box::new(payload)),
            ..self
        }
    }

    /// Tell what else went wrong before, because nothing else will.
    fn with_warnings(mut self, warnings: &[String]) -> Self {
        for warning in warnings {
            append_sentence(&mut self.failure.reason, warning);
        }

        self
    }
}

impl From<Failure> for JobFailure {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            payload: None,
        }
    }
}

/// Transfer progress shared with the worker without locking either side.
#[derive(Debug)]
pub(crate) struct UploadProgress {
    active: AtomicBool,
    transferred: AtomicU64,
    total: AtomicU64,
}

impl UploadProgress {
    const PENDING: u64 = u64::MAX;

    pub(super) const fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            transferred: AtomicU64::new(0),
            total: AtomicU64::new(Self::PENDING),
        }
    }

    pub(super) fn reset(&self) {
        self.active.store(false, Ordering::Release);
        self.transferred.store(0, Ordering::Relaxed);
        self.total.store(Self::PENDING, Ordering::Release);
    }

    pub(super) fn start(&self) {
        self.active.store(true, Ordering::Release);
    }

    pub(super) fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub(super) fn update(&self, transferred: u64, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.transferred.store(transferred, Ordering::Release);
    }

    pub(super) fn snapshot(&self) -> Option<(u64, u64)> {
        let transferred = self.transferred.load(Ordering::Acquire);
        let total = self.total.load(Ordering::Relaxed);

        (total != Self::PENDING).then_some((transferred, total))
    }

    fn finish(&self) {
        self.active.store(false, Ordering::Release);
    }
}

#[derive(Debug)]
pub(crate) struct ProcessedUpload {
    pub entry: HistoryEntry,
    /// The user has canceled an upload that the host had already received.
    pub was_unwanted: bool,
    /// It is only saved because its upload has failed.
    pub was_rescued: bool,
    pub history_warning: Option<String>,
    pub clipboard_warning: Option<String>,
    pub copied: Option<Copied>,
    pub local_copy: Option<PathBuf>,
    /// The local file, if somebody has taken it away while it was uploaded.
    pub lost_copy: Option<PathBuf>,
    /// What did not go as asked before the upload, one fact each.
    pub capture_warnings: Vec<String>,
    /// The chosen folder, if it has not taken the capture.
    pub refused_folder: Option<RefusedFolder>,
    pub upload_failure: Option<Failure>,
    /// The file, if it waits for a decision after [`FailureStage::Metadata`].
    pub undecided: Option<Box<UploadPayload>>,
    /// The capture, if it was to be saved and only its host has it.
    pub unsaved: Option<Box<UploadPayload>>,
    /// What was known about the file before. A record that is written later needs it.
    pub original: Option<HistoryEntry>,
}

pub(super) struct JobCallbacks<'a, P, C, F> {
    /// Folders for a capture that would be lost otherwise, the best one first.
    pub refuges: &'a [PathBuf],
    /// Writes a record as [`record`] does it. Returns why it could not be kept.
    pub persist_history: P,
    pub capture_complete: C,
    /// Hears which file is about to travel, and the record of a new capture.
    pub file_ready: F,
}

/// The other end closes as soon as the worker is done with its last job.
pub(super) type WorkerEnd = Receiver<Infallible>;

/// Start the thread for all jobs. It ends when nobody can send another one.
pub(super) fn spawn_worker(
    job_rx: Receiver<Job>,
    events: async_channel::Sender<DesktopEvent>,
    upload_progress: Arc<UploadProgress>,
    refuges: Vec<PathBuf>,
    require_tor: bool,
) -> Result<WorkerEnd> {
    let (at_work, end) = mpsc::channel();

    std::thread::Builder::new()
        .name("sharer-upload".to_owned())
        .spawn(move || {
            let _at_work = at_work;

            while let Ok(job) = receive_job(&job_rx, require_tor) {
                run_job(job, &upload_progress, &events, |job, progress, reports| {
                    process_job(job, progress, reports, &refuges)
                });
            }
        })
        .context("failed to start upload worker")?;

    Ok(end)
}

/// Tells the controller how far a job is.
struct Reports<'a> {
    events: &'a async_channel::Sender<DesktopEvent>,
    restore_window: bool,
    is_captured: Cell<bool>,
}

impl Reports<'_> {
    fn send(&self, result: JobResult) {
        let _ = self.events.try_send(DesktopEvent::Job(result));
    }

    fn capture_complete(&self) {
        if !self.is_captured.replace(true) {
            self.send(JobResult::CaptureComplete {
                restore_window: self.restore_window,
            });
        }
    }
}

/// Do one job, and report its end even if it panics.
fn run_job(
    job: Job,
    upload_progress: &Arc<UploadProgress>,
    events: &async_channel::Sender<DesktopEvent>,
    work: impl FnOnce(
        Job,
        &Arc<UploadProgress>,
        &Reports<'_>,
    ) -> std::result::Result<ProcessedUpload, JobFailure>,
) {
    let stage = job_source_stage(&job.source);
    let reports = Reports {
        events,
        restore_window: matches!(
            job.source,
            JobSource::Recording {
                restore_window: true,
                ..
            }
        ),
        is_captured: Cell::new(false),
    };

    upload_progress.reset();
    let result = contained(|| work(job, upload_progress, &reports))
        .unwrap_or_else(|| Err(Failure::new(stage, FAULT).into()));

    upload_progress.finish();
    // A window that left the screen for a recording waits for this, whatever went wrong.
    reports.capture_complete();
    reports.send(match result {
        Ok(receipt) => JobResult::Success(Box::new(without_lost_copy(receipt))),

        Err(error) => JobResult::Error {
            failure: error.failure,
            payload: error.payload,
        },
    });
}

pub(super) fn receive_job(
    job_rx: &Receiver<Job>,
    require_tor: bool,
) -> Result<Job, mpsc::RecvError> {
    let mut job = job_rx.recv()?;

    // The command-line requirement remains in force after Settings change or the UI is recreated.
    if let Some(upload) = job.upload.as_mut() {
        upload.require_tor |= require_tor;
    }

    Ok(job)
}

fn process_job(
    job: Job,
    upload_progress: &Arc<UploadProgress>,
    reports: &Reports<'_>,
    refuges: &[PathBuf],
) -> std::result::Result<ProcessedUpload, JobFailure> {
    let persist_history = history_writer(PlatformStorage::open);

    process_job_with_history(
        job,
        upload_progress,
        JobCallbacks {
            refuges,
            persist_history,
            capture_complete: || reports.capture_complete(),
            file_ready: |file, saved: Option<HistoryEntry>| {
                reports.send(JobResult::FileReady {
                    file,
                    saved: saved.map(Box::new),
                });
            },
        },
    )
}

/// Take back a file that has gone while it was uploaded.
///
/// It was on offer all that time.
pub(super) fn without_lost_copy(mut upload: ProcessedUpload) -> ProcessedUpload {
    upload.lost_copy = upload
        .local_copy
        .take_if(|path| look_for_local_file(path) == LocalFile::Missing);

    upload
}

pub(super) fn process_job_with_history<P, C, F>(
    job: Job,
    upload_progress: &Arc<UploadProgress>,
    callbacks: JobCallbacks<'_, P, C, F>,
) -> std::result::Result<ProcessedUpload, JobFailure>
where
    P: FnMut(&mut HistoryEntry, Option<&HistoryEntry>) -> Option<String>,
    C: FnOnce(),
    F: FnOnce(JobFile, Option<HistoryEntry>),
{
    let JobCallbacks {
        refuges,
        mut persist_history,
        capture_complete,
        file_ready,
    } = callbacks;
    let Job {
        source,
        upload,
        shown,
        remove_exif,
        copy_image,
        cancellation,
    } = job;
    let retained = match &source {
        JobSource::History(entry) | JobSource::ExistingLocal(entry) => Some(entry.clone()),
        _ => None,
    };
    let prepared = match prepare_upload_source(
        source,
        upload.as_ref(),
        shown,
        remove_exif,
        capture_complete,
    ) {
        Ok(prepared) => PreparedSource {
            copying: copy_image.then(|| prepared.copy_image()).flatten(),
            ..prepared
        },

        Err(failure) => {
            let is_refused = failure.failure.stage == FailureStage::Changed;
            let Some(original) = retained.filter(|entry| {
                !is_refused && is_without_link(entry) && Path::new(&entry.local_path).is_file()
            }) else {
                return Err(failure);
            };
            let mut entry = original.clone();
            // Nothing can get lost if there is a record already.
            let history_warning =
                persist_history(&mut entry, Some(&original)).filter(|_| original.id == 0);

            return Ok(retained_artifact_failure(
                original,
                entry,
                failure,
                history_warning,
            ));
        }
    };

    process_prepared_upload(
        prepared,
        upload,
        cancellation.as_ref(),
        upload_progress,
        (persist_history, file_ready),
        refuges,
    )
}

fn process_prepared_upload<P, F>(
    prepared: PreparedSource,
    upload: Option<UploadOptions>,
    cancellation: &UploadCancellation,
    upload_progress: &Arc<UploadProgress>,
    (mut persist_history, file_ready): (P, F),
    refuges: &[PathBuf],
) -> std::result::Result<ProcessedUpload, JobFailure>
where
    P: FnMut(&mut HistoryEntry, Option<&HistoryEntry>) -> Option<String>,
    F: FnOnce(JobFile, Option<HistoryEntry>),
{
    let is_new = prepared.is_capture;
    // Everybody can change the saved file. The host has to get what was captured.
    let (save, others): (Save, &[PathBuf]) = match &upload {
        None => (UploadPayload::move_generated, refuges),
        // A recording is safe where it is. After the upload its folder may still take the file
        // itself, and until then a copy elsewhere could fill the same drive once more.
        Some(_) if prepared.payload.outlives_program() => (UploadPayload::save_generated_copy, &[]),
        Some(_) => (UploadPayload::save_generated_copy, refuges),
    };
    let (mut payload, mut stored) = store(prepared, others, save);
    let Some(upload) = upload else {
        return stored.without_upload(payload, &mut persist_history);
    };
    // Nothing on this computer has it, so it has to outlive an upload that fails.
    let only_copy = (is_new && stored.local_copy.is_none())
        .then(|| payload.share())
        .flatten();

    // The record comes before the upload, so that not even a crash loses a new capture.
    let saved = is_new
        .then(|| stored.local_entry())
        .flatten()
        .map(|mut entry| {
            // The result comes with the next attempt, which tells why it could not be kept.
            let _ = persist_history(&mut entry, None);

            stored.record = Some(entry.clone());
            entry
        });

    file_ready(stored.file.clone(), saved);

    // Every file with a record is a capture of `ShareR`. Everything else has a name of its own.
    if is_new || stored.local_copy.is_some() {
        payload.filename = name_for_host(&payload.filename, &upload.naming);
    }

    match upload_payload(payload, &upload, cancellation, upload_progress) {
        Ok(receipt) => {
            let is_unwanted = cancellation.is_cancelled();

            let unsaved = only_copy.and_then(|mut capture| {
                if stored.folder.is_some() {
                    stored.keep_late(&mut capture, refuges);

                    // It was to be saved, and a link can end any day.
                    if stored.local_copy.is_none() {
                        return Some(Box::new(capture));
                    }
                }

                capture.discard();

                None
            });

            Ok(ProcessedUpload {
                was_unwanted: is_unwanted,
                unsaved,
                ..stored.published(
                    receipt,
                    upload.copy_link && !is_unwanted,
                    &mut persist_history,
                )
            })
        }

        Err(error) => {
            let failure = JobFailure::new(&error, upload_failure_stage(&error));

            if let Some(capture) = only_copy
                && let Err(capture) = stored.rescue(capture, refuges)
            {
                return Err(failure
                    .with_warnings(&stored.warnings())
                    .with_payload(capture));
            }

            stored.unpublished(failure, &mut persist_history)
        }
    }
}

/// Writes a record, or changes the given one. Returns why that was not possible.
type PersistHistory<'a> =
    &'a mut dyn FnMut(&mut HistoryEntry, Option<&HistoryEntry>) -> Option<String>;

/// Where the file of a job is, and what went wrong so far.
struct Stored {
    file: JobFile,
    local_copy: Option<PathBuf>,
    /// The record that the job began with, or has made for a new capture.
    ///
    /// It has no number if the history could not keep it.
    record: Option<HistoryEntry>,
    /// What went wrong while it was recorded.
    warning: Option<String>,
    /// The chosen folder, if a new capture is to be saved.
    folder: Option<PathBuf>,
    /// The same folder, if it has not taken it.
    refused_folder: Option<RefusedFolder>,
    /// Whether an earlier upload got no answer. A record without a link has to tell that.
    is_unanswered: bool,
    /// Why the clipboard has not taken the image.
    copy_failure: Option<String>,
    /// Whether it is only here because the upload has failed.
    is_rescued: bool,
    copying: Option<ImageCopy>,
}

/// Answers when the clipboard has the image.
type ImageCopy = Receiver<Result<()>>;

/// Keep a new capture in a folder. Every other file is in one already.
fn store(prepared: PreparedSource, refuges: &[PathBuf], save: Save) -> (UploadPayload, Stored) {
    let PreparedSource {
        mut payload,
        save_directory,
        warning,
        history_entry,
        is_capture,
        is_unanswered,
        copying,
    } = prepared;
    let mut refused_folder = None;
    let mut local_copy = history_entry
        .as_ref()
        .map(|original| PathBuf::from(&original.local_path));

    if let Some(chosen) = &save_directory {
        let kept = keep(&mut payload, std::iter::once(chosen).chain(refuges), save);

        refused_folder = kept.refusal.map(|error| RefusedFolder {
            path: chosen.to_string_lossy().into_owned(),
            reason: obstacle(&error, chosen).map_or_else(|| format!("{error:#}"), str::to_owned),
        });
        local_copy = kept.path;
    }

    let stored = Stored {
        file: JobFile {
            is_only_copy: is_capture && local_copy.is_none(),
            ..JobFile::of(&payload)
        },
        local_copy,
        record: history_entry,
        warning,
        folder: save_directory,
        refused_folder,
        is_unanswered,
        copy_failure: None,
        is_rescued: false,
        copying,
    };

    (payload, stored)
}

impl Stored {
    /// Keep a capture that no folder has yet, after its upload has failed.
    ///
    /// Gives it back if no folder takes it.
    fn rescue(
        &mut self,
        mut capture: UploadPayload,
        refuges: &[PathBuf],
    ) -> std::result::Result<(), UploadPayload> {
        self.keep_late(&mut capture, refuges);

        if self.local_copy.is_none() {
            return Err(capture);
        }

        // With a folder it was to be saved in any case.
        self.is_rescued = self.folder.is_none();

        Ok(())
    }

    /// Try once more to keep a capture, now that its upload is over.
    ///
    /// A drive without room for a second file can still take the one of a recording itself.
    fn keep_late(&mut self, capture: &mut UploadPayload, refuges: &[PathBuf]) {
        let kept = keep(
            capture,
            self.folder.iter().chain(refuges),
            UploadPayload::move_generated,
        );

        if kept.path.is_some() {
            self.file = JobFile::of(capture);

            if kept.refusal.is_none() {
                self.refused_folder = None;
            }
        }

        self.local_copy = kept.path;
    }

    /// A record of the file without a link, unless no file was kept.
    fn local_entry(&self) -> Option<HistoryEntry> {
        let path = self.local_copy.as_deref()?;
        let mut entry = HistoryEntry::local(self.file.name.clone(), self.file.size_bytes, path);

        if self.is_unanswered {
            entry.mark_unanswered();
        }

        Some(entry)
    }

    fn without_upload(
        self,
        capture: UploadPayload,
        persist_history: PersistHistory<'_>,
    ) -> std::result::Result<ProcessedUpload, JobFailure> {
        let Some(mut entry) = self.local_entry() else {
            let reason = self
                .refused_folder
                .as_ref()
                .map_or_else(|| "no folder is chosen".to_owned(), ToString::to_string);
            let failure = Failure::new(FailureStage::Save, reason);

            return Err(JobFailure::from(failure)
                .with_warnings(self.warning.as_slice())
                .with_payload(capture));
        };
        let history_warning = persist_history(&mut entry, None);

        Ok(self.result(entry, history_warning))
    }

    fn published(
        mut self,
        receipt: UploadReceipt,
        wants_link: bool,
        persist_history: PersistHistory<'_>,
    ) -> ProcessedUpload {
        // Hosts give files names of their own, and some count their size differently. Questions
        // and the search need what the file is here.
        let mut entry = HistoryEntry {
            filename: self.file.name.clone(),
            size_bytes: self.file.size_bytes,
            ..HistoryEntry::from_receipt(receipt, self.local_copy.as_deref())
        };

        // Nothing else keeps the link to delete the upload, and a clipboard can take its time.
        let history_warning = persist_history(&mut entry, self.record.as_ref());
        // The link takes the place of the image, so it has to come second.
        let image = self.finish_copying();
        let (is_copied, clipboard_warning) = copy_uploaded_link(&entry.link, wants_link);

        ProcessedUpload {
            clipboard_warning,
            copied: if is_copied {
                self.copy_failure = None;

                Some(Copied::Link)
            } else {
                image
            },
            ..self.result(entry, history_warning)
        }
    }

    fn unpublished(
        self,
        failure: JobFailure,
        persist_history: PersistHistory<'_>,
    ) -> std::result::Result<ProcessedUpload, JobFailure> {
        let is_unanswered = failure.failure.stage == FailureStage::UploadUnanswered;
        // The host may have the file once more. A record with an ended link keeps its links and
        // cannot tell that, so it stays as it is, and a new one tells it.
        let known = self
            .record
            .as_ref()
            .filter(|record| !is_unanswered || record.link.is_empty());
        let Some(mut entry) = known.cloned().or_else(|| self.local_entry()) else {
            return Err(failure.with_warnings(&self.warnings()));
        };

        if is_unanswered {
            entry.mark_unanswered();
        }

        // An ordinary failure changes nothing about a record that is there. Nothing can get lost.
        let history_warning = persist_history(&mut entry, self.record.as_ref())
            .filter(|_| entry.id == 0 || is_unanswered);

        Ok(ProcessedUpload {
            upload_failure: Some(failure.failure),
            ..self.result(entry, history_warning)
        })
    }

    /// What did not go as asked before the upload, for somebody who gets no result.
    fn warnings(&self) -> Vec<String> {
        [
            self.warning.clone(),
            self.refused_folder.as_ref().map(ToString::to_string),
            self.copy_failure.clone(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Wait until the clipboard has the image. A failure becomes a warning.
    fn finish_copying(&mut self) -> Option<Copied> {
        let outcome = self
            .copying
            .take()?
            .recv()
            .unwrap_or_else(|_| Err(anyhow::anyhow!(FAULT)));

        match outcome {
            Ok(()) => Some(Copied::Image),

            Err(error) => {
                self.copy_failure = Some(format!("Image could not be copied: {error:#}"));

                None
            }
        }
    }

    fn result(mut self, entry: HistoryEntry, history_warning: Option<String>) -> ProcessedUpload {
        let copied = self.finish_copying();

        ProcessedUpload {
            capture_warnings: [self.warning, self.copy_failure]
                .into_iter()
                .flatten()
                .collect(),
            refused_folder: self.refused_folder,
            local_copy: kept_copy(&entry),
            entry,
            was_unwanted: false,
            was_rescued: self.is_rescued,
            history_warning,
            clipboard_warning: None,
            copied,
            lost_copy: None,
            upload_failure: None,
            undecided: None,
            unsaved: None,
            original: self.record,
        }
    }
}

/// The file of a result. Another capture can have the name by now, and then the record has none.
fn kept_copy(entry: &HistoryEntry) -> Option<PathBuf> {
    (!entry.local_path.is_empty()).then(|| PathBuf::from(&entry.local_path))
}

/// Whether a file may get a link, because it has none that works.
fn is_without_link(entry: &HistoryEntry) -> bool {
    entry.link.is_empty() || link_has_ended(entry.link_ends_at())
}

fn retained_artifact_failure(
    original: HistoryEntry,
    entry: HistoryEntry,
    failure: JobFailure,
    history_warning: Option<String>,
) -> ProcessedUpload {
    let local_copy = kept_copy(&entry);

    ProcessedUpload {
        // Without the path, nobody knows whose file the worker has opened.
        undecided: failure.payload.filter(|_| local_copy.is_some()),
        local_copy,
        lost_copy: None,
        entry,
        was_unwanted: false,
        was_rescued: false,
        history_warning,
        clipboard_warning: None,
        copied: None,
        capture_warnings: Vec::new(),
        refused_folder: None,
        upload_failure: Some(failure.failure),
        unsaved: None,
        original: Some(original),
    }
}

fn upload_payload(
    payload: UploadPayload,
    upload: &UploadOptions,
    cancellation: &UploadCancellation,
    progress: &Arc<UploadProgress>,
) -> Result<UploadReceipt> {
    progress.start();
    let route = preferred_upload_route(upload.require_tor)?;
    let client = UploadClient::for_target(&upload.uploader, &route)?;
    let progress = Arc::clone(progress);

    client.upload_with_progress_and_cancellation(
        payload,
        upload.lifetime_seconds,
        cancellation,
        move |transferred, total| {
            progress.update(transferred, total);
        },
    )
}

fn copy_uploaded_link(link: &str, requested: bool) -> (bool, Option<String>) {
    if !requested {
        return (false, None);
    }

    match clipboard::copy_link(link) {
        Ok(()) => (true, None),
        Err(error) => (false, Some(format!("Link could not be copied: {error:#}"))),
    }
}

const fn job_source_stage(source: &JobSource) -> FailureStage {
    if source.is_new_capture() {
        FailureStage::Capture
    } else {
        FailureStage::Source
    }
}

/// Nothing has gone wrong if somebody has decided against the capture.
fn preparation_failure_stage(error: &anyhow::Error, otherwise: FailureStage) -> FailureStage {
    if error.is::<Canceled>() {
        FailureStage::CaptureCanceled
    } else {
        otherwise
    }
}

struct PreparedSource {
    payload: UploadPayload,
    save_directory: Option<PathBuf>,
    /// What a new capture could not have, although there is a file.
    warning: Option<String>,
    /// What is known about a capture that was saved before. Without a number it has no record.
    history_entry: Option<HistoryEntry>,
    /// Whether `ShareR` has just made it, so that nothing else has it.
    is_capture: bool,
    /// Whether an earlier upload of it got no answer.
    is_unanswered: bool,
    /// The image is on its way to the clipboard, beside everything else.
    copying: Option<ImageCopy>,
}

impl PreparedSource {
    /// Something that the user has already.
    fn new(payload: UploadPayload) -> Self {
        Self {
            payload,
            save_directory: None,
            warning: None,
            history_entry: None,
            is_capture: false,
            is_unanswered: false,
            copying: None,
        }
    }

    fn capture(payload: UploadPayload, save_directory: Option<PathBuf>) -> Self {
        Self {
            save_directory,
            is_capture: true,
            ..Self::new(payload)
        }
    }

    /// Put a new screenshot on the clipboard. Nothing happens for anything else.
    fn copy_image(&self) -> Option<ImageCopy> {
        let image = self.payload.image().filter(|_| self.is_capture)?;

        Some(clipboard::copy_image(
            ImageSource::Content(image.to_vec()),
            || true,
        ))
    }
}

/// Let the user decide about this file, unless the host never takes it.
///
/// A yes could only fail then.
fn undecided(
    failure: JobFailure,
    payload: UploadPayload,
    upload: Option<&UploadOptions>,
) -> JobFailure {
    let is_taken = upload.map_or(Ok(()), |upload| {
        upload.uploader.kind.validate_payload(&payload)
    });

    match is_taken {
        Ok(()) => failure.with_payload(payload),
        Err(error) => JobFailure::new(&error, FailureStage::Upload),
    }
}

/// Let the user see a copied text first, because it can be a password.
pub(super) fn unseen(text: UploadPayload, upload: Option<&UploadOptions>) -> JobFailure {
    let failure = Failure::new(FailureStage::Unseen, UNSEEN).into();

    undecided(failure, text, upload)
}

fn prepare_upload_source(
    source: JobSource,
    upload: Option<&UploadOptions>,
    shown: Option<Stamp>,
    remove_exif: bool,
    capture_complete: impl FnOnce(),
) -> std::result::Result<PreparedSource, JobFailure> {
    let stage = job_source_stage(&source);
    let should_remove_exif = remove_exif
        && matches!(
            &source,
            JobSource::File(_)
                | JobSource::ExistingLocal(_)
                | JobSource::History(_)
                | JobSource::Clipboard
        );
    let is_captured = matches!(&source, JobSource::ExistingLocal(_) | JobSource::History(_));
    let is_copied = matches!(&source, JobSource::Clipboard);
    let prepared = prepare_job_source(source);

    capture_complete();
    let mut prepared = prepared
        .map_err(|error| JobFailure::new(&error, preparation_failure_stage(&error, stage)))?;

    // The name can lead to something else in the next moment, but this is what would be sent.
    if shown.is_some_and(|shown| shown != Stamp::of_opened(&prepared.payload)) {
        return Err(Failure::new(FailureStage::Changed, FILE_CHANGED).into());
    }

    if is_copied && prepared.payload.text().is_some() {
        return Err(unseen(prepared.payload, upload));
    }

    if should_remove_exif {
        match prepared.payload.remove_exif() {
            Ok(()) => {}

            Err(error) if error.is::<MetadataStays>() => {
                let mut failure = JobFailure::new(&error, FailureStage::Metadata);

                // Captures need no decision, so the format alone would explain nothing.
                if is_captured {
                    failure.failure.reason = format!("{CHANGED}. {}", failure.failure.reason);
                }

                return Err(undecided(failure, prepared.payload, upload));
            }

            Err(error) => return Err(JobFailure::new(&error, stage)),
        }
    }

    Ok(prepared)
}

/// Read, encode, or record what the job is about.
fn prepare_job_source(source: JobSource) -> Result<PreparedSource> {
    match source {
        JobSource::File(path) => Ok(PreparedSource::new(UploadPayload::from_path(&path)?)),

        JobSource::ExistingLocal(entry) | JobSource::History(entry) => {
            anyhow::ensure!(is_without_link(&entry), "it already has a public link");
            let payload = UploadPayload::from_capture(Path::new(&entry.local_path))?;

            Ok(PreparedSource {
                history_entry: Some(entry),
                ..PreparedSource::new(payload)
            })
        }

        JobSource::Clipboard => Ok(PreparedSource::new(clipboard::read_payload()?)),

        JobSource::AsItIs { payload, capture } => Ok(PreparedSource {
            history_entry: capture.map(|entry| *entry),
            ..PreparedSource::new(payload)
        }),

        JobSource::Prepared {
            payload,
            warning,
            save_directory,
            is_unanswered,
        } => Ok(PreparedSource {
            warning,
            is_unanswered,
            ..PreparedSource::capture(payload, save_directory)
        }),

        JobSource::RegionCapture {
            pixels,
            filename_stem,
            save_directory,
        } => {
            let (payload, warning) = pixels.encode(&filename_stem)?;

            Ok(PreparedSource {
                warning,
                ..PreparedSource::capture(payload, save_directory)
            })
        }

        JobSource::Recording {
            region,
            stop,
            filename_stem,
            frames_per_second,
            max_seconds,
            max_gib,
            format,
            capture_resolution,
            shows_pointer,
            save_directory,
            restore_window: _,
        } => {
            sharer::validate_recording_gib(max_gib)?;

            let recorded = crate::recording::capture_region(
                &region,
                &stop,
                &filename_stem,
                crate::recording::RecordingSettings {
                    frames_per_second,
                    max_seconds,
                    format,
                    max_bytes: u64::from(max_gib) * 1024 * 1024 * 1024,
                    capture_resolution,
                    shows_pointer,
                },
                Instant::now,
            )?;

            Ok(PreparedSource {
                warning: recorded.warning,
                ..PreparedSource::capture(recorded.payload, save_directory)
            })
        }
    }
}

/// How a job writes its records, see [`JobCallbacks::persist_history`].
pub(super) fn history_writer<S>(
    mut open: S,
) -> impl FnMut(&mut HistoryEntry, Option<&HistoryEntry>) -> Option<String> + use<S>
where
    S: FnMut() -> Result<PlatformStorage>,
{
    move |entry, original| {
        open()
            .and_then(|storage| record(&storage, entry, original))
            .err()
            .map(|error| format!("History entry could not be saved: {error:#}"))
    }
}

/// Add the first record of a file, or tell more about it.
///
/// The first one follows a new file at once, however late that was saved.
/// Every later one has an original, even if that could not be stored.
/// Another capture can have the name of the file by then.
/// If there is nothing new to tell, the entry only learns what its record has lost.
fn record(
    storage: &PlatformStorage,
    entry: &mut HistoryEntry,
    original: Option<&HistoryEntry>,
) -> Result<()> {
    let Some(original) = original else {
        entry.id = storage.insert_new_capture(entry)?;

        return Ok(());
    };

    if original.id == 0 || entry != original {
        return storage.complete_history_upload(original, entry);
    }

    storage.follow_record(entry)
}

fn upload_failure_stage(error: &anyhow::Error) -> FailureStage {
    // The reason matters less than what may be public now.
    if is_upload_unanswered(error.as_ref()) {
        FailureStage::UploadUnanswered
    } else if is_upload_cancelled(error.as_ref()) {
        FailureStage::UploadCancelled
    } else if is_upload_timeout(error.as_ref()) {
        FailureStage::UploadTimedOut
    } else if is_key_refused(error.as_ref()) {
        FailureStage::UploadKey
    } else {
        FailureStage::Upload
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use image::RgbaImage;
    use sharer::{
        capture::{CapturedScreen, NormalizedRegion},
        upload::UploaderKind,
    };

    use super::*;
    use crate::app::tests::support::{custom_upload, png, processed};

    fn recording(restore_window: bool) -> Job {
        let (_, stop) = mpsc::channel();

        Job {
            source: JobSource::Recording {
                region: region(),
                stop,
                filename_stem: "recording".to_owned(),
                frames_per_second: 30,
                max_seconds: 1,
                max_gib: 1,
                format: RecordingFormat::Webp,
                capture_resolution: CaptureResolution::Native,
                shows_pointer: true,
                save_directory: None,
                restore_window,
            },
            upload: None,
            shown: None,
            remove_exif: false,
            copy_image: false,
            cancellation: Arc::new(UploadCancellation::new()),
        }
    }

    fn region() -> ChosenRegion {
        CapturedScreen::from_preview(RgbaImage::new(8, 8), (0, 0))
            .chosen_region(NormalizedRegion::new([0., 0., 1., 1.]))
            .unwrap()
    }

    #[test]
    fn a_job_that_panics_still_ends_and_gives_the_window_back() {
        let progress = Arc::new(UploadProgress::new());

        for (captured_before, was_away) in [(false, true), (true, true), (false, false)] {
            let (events, reports) = async_channel::unbounded();

            run_job(
                recording(was_away),
                &progress,
                &events,
                |_, progress, job| {
                    if captured_before {
                        job.capture_complete();
                    }

                    progress.start();
                    panic!("a fault in the middle of a job");
                },
            );

            assert!(matches!(
                reports.try_recv().unwrap(),
                DesktopEvent::Job(JobResult::CaptureComplete { restore_window })
                    if restore_window == was_away
            ));
            assert!(matches!(
                reports.try_recv().unwrap(),
                DesktopEvent::Job(JobResult::Error { failure, .. })
                    if failure.stage == FailureStage::Capture
            ));
            assert!(reports.is_empty());
            assert!(!progress.is_active());
        }
    }

    #[test]
    fn a_recording_that_was_canceled_has_not_failed() {
        for (error, stage) in [
            (Canceled.into(), FailureStage::CaptureCanceled),
            (
                anyhow::anyhow!("the display is gone"),
                FailureStage::Capture,
            ),
        ] {
            assert_eq!(
                preparation_failure_stage(&error, FailureStage::Capture),
                stage
            );
        }
    }

    /// What lies behind the picture makes it too large for img.fish, and is not sent.
    #[test]
    fn a_file_that_fits_once_it_is_cleaned_is_not_refused_before() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("picture.png");
        let mut upload = custom_upload(String::new());

        upload.uploader.kind = UploaderKind::ImgFish;
        std::fs::write(&path, png(1, 1, [0; 4])).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(96 * 1024 * 1024)
            .unwrap();

        let kind = upload.uploader.kind;
        let is_taken = |payload: &UploadPayload| kind.validate_payload(payload).is_ok();

        assert!(!is_taken(&UploadPayload::from_path(&path).unwrap()));
        let prepared =
            prepare_upload_source(JobSource::File(path), Some(&upload), None, true, || {}).unwrap();

        assert!(is_taken(&prepared.payload));
    }

    /// The record is all that keeps the link to delete the upload.
    #[test]
    fn a_link_is_recorded_before_the_clipboard_has_answered() {
        const LINK: &str = "https://public.example/file";

        // No clipboard takes something that is not a link. That stands for one that is in use.
        for (link, wants_link, history_warning) in [
            (LINK, false, None),
            (LINK, false, Some("History entry could not be saved")),
            ("file", true, None),
        ] {
            let original = HistoryEntry {
                id: 7,
                ..HistoryEntry::local("region.png".to_owned(), 7, Path::new("region.png"))
            };
            let (recorded, is_recorded) = mpsc::channel();
            let (done, copying) = mpsc::channel();
            let clipboard = std::thread::spawn(move || {
                let answer = is_recorded.recv_timeout(Duration::from_secs(2));

                let _ = done.send(answer.context("nothing was recorded"));
            });
            let mut originals = Vec::new();
            let published = Stored {
                file: JobFile::default(),
                local_copy: Some(PathBuf::from(&original.local_path)),
                record: Some(original.clone()),
                warning: None,
                folder: None,
                refused_folder: None,
                is_unanswered: false,
                copy_failure: None,
                is_rescued: false,
                copying: Some(copying),
            }
            .published(
                UploadReceipt {
                    original_name: "region.png".to_owned(),
                    size_bytes: 7,
                    link: link.to_owned(),
                    delete_url: "https://public.example/delete".to_owned(),
                    expires_at: String::new(),
                },
                wants_link,
                &mut |entry, original| {
                    assert_eq!(entry.delete_url, "https://public.example/delete");
                    originals.push(original.cloned());
                    let _ = recorded.send(());

                    history_warning.map(str::to_owned)
                },
            );

            clipboard.join().unwrap();
            assert_eq!(originals, [Some(original)]);
            assert_eq!(published.copied, Some(Copied::Image));
            assert_eq!(published.capture_warnings, [""; 0]);
            assert_eq!(published.history_warning.as_deref(), history_warning);
            assert_eq!(published.clipboard_warning.is_some(), wants_link);
            assert_eq!(published.entry.link, link);
        }
    }

    #[test]
    fn a_job_looks_for_its_file_once_more_before_it_reports() {
        let directory = tempfile::tempdir().unwrap();
        let kept = directory.path().join("kept.png");
        let lost = directory.path().join("lost.png");

        std::fs::write(&kept, "picture").unwrap();

        for (path, is_lost) in [(kept, false), (lost, true)] {
            let (events, reports) = async_channel::unbounded();

            run_job(
                recording(false),
                &Arc::new(UploadProgress::new()),
                &events,
                |_, _, job| {
                    job.capture_complete();

                    Ok(processed(HistoryEntry::local(String::new(), 7, &path)))
                },
            );
            reports.try_recv().unwrap();
            let DesktopEvent::Job(JobResult::Success(upload)) = reports.try_recv().unwrap() else {
                panic!("the job has not failed");
            };

            assert_eq!(upload.local_copy.is_none(), is_lost);
            assert_eq!(upload.lost_copy, is_lost.then_some(path));
        }
    }
}
