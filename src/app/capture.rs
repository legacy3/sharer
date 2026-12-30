//! Starting captures and uploads from the saved configuration.

use std::{path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result};
use sharer::{
    capture::{self, Canceled, CaptureColorMode, ScreenInUse},
    config::{AppConfig, CaptureNamingConfig, CaptureResolution, ResizeQuality},
    presentation::{COMPUTER, by_system},
    upload::{Retention, UploadPayload, UploadTarget},
    validate_lifetime,
};

use super::{
    desktop::{Desktop, Effect},
    held::CaptureUpload,
    job::{FailureStage, Job, JobSource, UploadOptions},
    picture_file::Stamp,
    settings,
    state::{NoticeArea, Status, Tone, UploadWork, Work},
};
use crate::ui::lifetime::time_in_words;

pub(crate) const CAPTURE_OUTPUT_REQUIRED: &str = by_system(
    "Save captures on this Mac, upload them, or both.",
    "Save captures on this PC, upload them, or both.",
);
/// macOS can take an update for another program. The switch is still on then, but does nothing.
/// Without an entry in the list, macOS asks again only for a capture.
///
/// The slip has room for three lines of this.
pub(crate) const ACCESS_REQUIRED: &str = "Allow ShareR under Privacy & Security, Screen \
     Recording. Then quit ShareR and start it again. If it is already allowed there, quit it, \
     remove it from the list, start it, and capture again.";
pub(super) const WORKER_STOPPED: &str = "The background worker has stopped. Restart ShareR.";
/// The button has named another host than the one that would get the file now.
pub(super) const HOST_CHANGED: &str = "The upload host has changed. Start the upload again.";
const DIALOG_IS_OPEN: &str = "The file dialog is already open. It may be behind another window.";
/// Somebody has agreed to an upload that would be another one now.
const OPTIONS_CHANGED: &str = "The upload settings have changed. Start the upload again.";

/// A whole-screen capture, taken once the window has left the screen.
///
/// Its options stay as they are here, whatever changes while the picture is taken.
#[derive(Clone, Debug)]
pub(crate) struct ScreenCapture {
    pub color_mode: CaptureColorMode,
    pub capture_resolution: CaptureResolution,
    pub resize_quality: ResizeQuality,
    pub naming: CaptureNamingConfig,
    pub save_directory: Option<PathBuf>,
    /// The window was on screen and has to come back afterwards.
    pub restore_window: bool,
    upload: Option<UploadOptions>,
    remove_exif: bool,
    copy_image: bool,
}

impl ScreenCapture {
    /// Take the picture, with a remark on what it could not have.
    ///
    /// Blocks, so this belongs on a background thread.
    pub(crate) fn take(&self, screen: ScreenInUse) -> Result<(UploadPayload, Option<String>)> {
        let (mut payload, remark) = screen.capture(
            self.color_mode,
            self.capture_resolution,
            self.resize_quality,
        )?;

        // The windows are the same as in the picture, because `ShareR` is still away.
        let stem = crate::naming::display_stem(&self.naming, screen)?;

        payload.filename = capture::named_capture_filename(&stem, &payload.filename);

        Ok((payload, remark))
    }
}

pub(super) const fn color_mode(config: &AppConfig) -> CaptureColorMode {
    if config.behavior.force_sdr_captures {
        CaptureColorMode::Sdr
    } else {
        CaptureColorMode::Automatic
    }
}

impl Desktop {
    /// Whether a capture or upload may start now.
    ///
    /// An unsaved draft is no obstacle: every job uses the saved settings.
    pub(super) const fn can_start_job(&self) -> bool {
        !self.is_occupied()
    }

    /// Whether the system allows captures. Otherwise the page tells how to change that.
    pub(super) fn may_see_screen(&mut self) -> bool {
        let is_allowed = (self.screen_access)();

        if !is_allowed {
            self.fail(FailureStage::Access, ACCESS_REQUIRED);
        }

        is_allowed
    }

    /// Capture the whole display on which somebody works.
    pub(crate) fn capture_screen(&mut self) {
        if !self.can_start_job() || !self.may_see_screen() {
            return;
        }

        let prepared = (|| {
            let config = &self.config;

            Ok::<_, anyhow::Error>(ScreenCapture {
                // Checked before the picture is taken, which would be lost without a destination.
                upload: capture_upload_options(config)?,
                color_mode: color_mode(config),
                capture_resolution: config.behavior.capture_resolution,
                resize_quality: config.behavior.resize_quality,
                naming: settings::naming(config)?,
                save_directory: settings::configured_capture_directory(config)?,
                restore_window: self.window_comes_back(),
                remove_exif: config.privacy.remove_exif,
                copy_image: config.behavior.copy_image_after_capture,
            })
        })();

        match prepared {
            Ok(capture) => {
                self.begin_attempt();
                self.state.work = Work::CapturingScreen;
                self.tell(Status::new(
                    Tone::Working,
                    "Capturing screen…",
                    "The ShareR window is hidden first.",
                ));
                self.request(Effect::CaptureScreen(Box::new(capture)));
            }

            Err(error) => self.fail(FailureStage::Settings, &format!("{error:#}")),
        }
    }

    /// The whole-screen picture was taken, or could not be taken.
    pub(crate) fn screen_captured(
        &mut self,
        capture: ScreenCapture,
        result: Result<(UploadPayload, Option<String>)>,
    ) {
        self.state.work = Work::Idle;

        match result {
            Ok((payload, warning)) => self.send_capture(Job {
                source: JobSource::Prepared {
                    payload,
                    warning,
                    save_directory: capture.save_directory,
                    is_unanswered: false,
                },
                upload: capture.upload,
                shown: None,
                remove_exif: capture.remove_exif,
                copy_image: capture.copy_image,
                cancellation: Arc::clone(&self.cancellation),
            }),

            // Wayland desktops may ask before a program gets a picture.
            Err(error) if error.is::<Canceled>() => self.capture_canceled("Screenshot canceled"),

            Err(error) => self.fail(FailureStage::Capture, &format!("{error:#}")),
        }

        self.work_settled();
    }

    pub(crate) fn upload_clipboard(&mut self) {
        self.queue_upload(JobSource::Clipboard);
    }

    /// Let the user choose a file to upload, in one dialog at a time.
    pub(crate) fn choose_file(&mut self) {
        if !self.can_start_job() {
            return;
        }

        // The dialog does not block, so the tray can ask for it again.
        if std::mem::replace(&mut self.pending.file_dialog, true) {
            return self.notify(NoticeArea::Application, DIALOG_IS_OPEN, true);
        }

        let host = Box::new(self.config.upload_target());

        self.request(Effect::PickUploadFile(host));
    }

    /// The dialog has given a file, was canceled, or could not even open.
    ///
    /// The file is not uploaded if another host than `host` was chosen meanwhile.
    pub(crate) fn file_chosen(&mut self, chosen: Result<Option<PathBuf>>, host: &UploadTarget) {
        self.pending.file_dialog = false;
        self.state
            .notice
            .take_if(|notice| notice.text == DIALOG_IS_OPEN);

        match chosen {
            Ok(Some(path)) if self.config.upload_target().is_same_host(host) => {
                self.upload_file(path);
            }

            Ok(Some(_)) => self.notify(NoticeArea::Application, HOST_CHANGED, true),

            Ok(None) => {}

            Err(_) => self.notify(
                NoticeArea::Application,
                "No file dialog is available. Install xdg-desktop-portal, or drop the file here.",
                true,
            ),
        }
    }

    pub(crate) fn upload_file(&mut self, path: PathBuf) {
        // The dialog does not block, so a capture, a question, or the setup may have come first.
        if self.is_occupied() {
            self.notify(
                NoticeArea::Application,
                "The chosen file was not uploaded. Finish the current task, then choose it again.",
                true,
            );

            return;
        }

        self.queue_upload(JobSource::File(path));
        self.reveal_hidden_failure();
    }

    /// Send the chosen or dropped file once more, with the settings as they are now.
    pub(crate) fn retry_unsent(&mut self) {
        if let Some(path) = self.state.latest.unsent.clone() {
            self.queue_upload(JobSource::File(path));
        }
    }

    /// Cancel the running upload, or stop waiting for a host that has everything already.
    pub(crate) fn cancel_upload(&mut self) {
        let Work::Uploading(upload) = &mut self.state.work else {
            return;
        };

        if !upload.cancelling {
            upload.cancelling = true;
            self.cancellation.cancel();
        } else if upload.transferred.is_some() && !upload.abandoned {
            upload.abandoned = true;
            self.cancellation.abandon();
        } else {
            return;
        }

        let detail = cancelling_detail(*upload);

        self.tell(Status::new(Tone::Working, "Canceling upload…", detail));
    }

    /// Upload something the user picked with the saved uploader.
    pub(super) fn queue_upload(&mut self, source: JobSource) {
        if !self.can_start_job() {
            return;
        }

        if let Some(options) = self.current_upload_options() {
            self.send_upload(source, options, None);
        }
    }

    /// Upload what the user has agreed to, but only in the same way.
    ///
    /// The settings can change while a question is open.
    /// Another address can belong to the same host, so the name that was shown decides nothing.
    pub(super) fn upload_agreed(&mut self, source: JobSource, agreed: &UploadOptions) {
        if upload_options(&self.config).is_ok_and(|options| options == *agreed) {
            self.queue_upload(source);
        } else {
            self.notify(NoticeArea::Application, OPTIONS_CHANGED, true);
        }
    }

    /// How an upload goes out right now. Whoever gets nothing has been told what is missing.
    pub(super) fn current_upload_options(&mut self) -> Option<UploadOptions> {
        upload_options(&self.config)
            .map_err(|error| self.fail(FailureStage::Settings, &format!("{error:#}")))
            .ok()
    }

    /// Send an upload whose options were already validated.
    ///
    /// `shown` tells the file from another one with its name, if the user has seen its picture.
    pub(super) fn send_upload(
        &mut self,
        source: JobSource,
        options: UploadOptions,
        shown: Option<Stamp>,
    ) {
        let detail = retention_detail(&options.uploader, options.lifetime_seconds);
        let file = source.file();
        let (work, status) = if matches!(source, JobSource::Clipboard) {
            (
                Work::ReadingClipboard,
                Status::new(Tone::Working, "Reading the clipboard…", detail),
            )
        } else {
            (
                Work::Uploading(UploadWork::default()),
                Status::new(Tone::Working, "Uploading…", detail),
            )
        };

        self.cancellation.reset();
        self.progress.reset();
        let job = Job {
            source,
            upload: Some(options),
            shown,
            remove_exif: self.config.privacy.remove_exif,
            copy_image: self.config.behavior.copy_image_after_capture,
            cancellation: Arc::clone(&self.cancellation),
        };

        if self.jobs.send(job).is_err() {
            self.notify(NoticeArea::Latest, WORKER_STOPPED, true);
            self.tell(Status::new(
                Tone::Failure,
                FailureStage::Upload.status(),
                WORKER_STOPPED,
            ));

            return;
        }

        self.begin_attempt();
        self.state.job_file = file;
        self.state.work = work;
        self.tell(status);
    }

    /// Save or upload a capture with the options that it started with.
    ///
    /// The user has already decided, so nothing that came up meanwhile may hold it back.
    pub(super) fn send_capture(&mut self, job: Job) {
        self.pending.owed = None;
        self.begin_attempt();
        self.capture_upload = CaptureUpload::of(&job);
        self.state.job_file = job.source.file();
        let saves = job.source.keeps_local_copy();

        let (work, status) = match &job.upload {
            Some(options) if !saves => (
                Work::Uploading(UploadWork::default()),
                Status::new(
                    Tone::Working,
                    "Uploading…",
                    retention_detail(&options.uploader, options.lifetime_seconds),
                ),
            ),

            Some(_) => (
                Work::Saving,
                Status::new(
                    Tone::Working,
                    "Saving capture…",
                    "ShareR saves a local copy before uploading.",
                ),
            ),

            None => (
                Work::Saving,
                Status::new(
                    Tone::Working,
                    "Saving capture…",
                    if job.source.is_unanswered() {
                        "ShareR only saves this capture. The host may have it already.".to_owned()
                    } else {
                        format!("This capture stays on this {COMPUTER}.")
                    },
                ),
            ),
        };

        self.state.work = work;
        self.tell(status);
        self.cancellation.reset();
        self.progress.reset();

        if self.jobs.send(job).is_err() {
            self.fail(FailureStage::Capture, WORKER_STOPPED);
        }
    }

    /// Something else is on screen or running that the user can see.
    const fn is_occupied(&self) -> bool {
        self.state.work.is_busy() || self.state.wizard.visible || self.state.confirmation.is_some()
    }
}

/// What a canceled upload still waits for.
pub(crate) const fn cancelling_detail(upload: UploadWork) -> &'static str {
    if upload.transferred.is_some() && !upload.abandoned {
        "The host has the whole file. Waiting for the link that can delete it."
    } else {
        "Waiting for the connection to close."
    }
}

/// How to upload a capture, or `None` if captures stay on this computer.
pub(super) fn capture_upload_options(config: &AppConfig) -> Result<Option<UploadOptions>> {
    if config.behavior.auto_upload_captures {
        return upload_options(config).map(Some);
    }

    anyhow::ensure!(config.behavior.save_captures, CAPTURE_OUTPUT_REQUIRED);

    Ok(None)
}

pub(crate) fn upload_options(config: &AppConfig) -> Result<UploadOptions> {
    validate_lifetime(config.lifetime_seconds)?;

    let uploader = settings::upload_target(config);
    let uploader = if config.uploader_kind.is_available() {
        uploader.context("Finish setting up the upload host in Settings")?
    } else {
        // There is nothing to finish for a host that has closed, and the error names the way on.
        uploader?
    };

    Ok(UploadOptions {
        uploader,
        lifetime_seconds: config.lifetime_seconds,
        require_tor: config.privacy.require_tor,
        copy_link: config.behavior.copy_link_after_upload,
        naming: config.capture_naming.clone(),
    })
}

/// How long the link will probably work.
pub(crate) fn retention_detail(target: &UploadTarget, lifetime_seconds: u32) -> String {
    match Retention::of(target.kind, lifetime_seconds, target.litterbox_retention) {
        // The own server gets a wish. Whether it follows is not known here.
        Retention::After(seconds) if target.kind.supports_lifetime() => format!(
            "ShareR asks the server to delete the file after {}.",
            time_in_words(seconds)
        ),

        Retention::After(seconds) => format!("The link works for {}.", time_in_words(seconds)),

        Retention::Unviewed(seconds) => format!(
            "The link expires after {} without a view.",
            time_in_words(seconds)
        ),

        Retention::Unknown if target.kind.supports_lifetime() => {
            "The server decides how long the file is kept.".to_owned()
        }

        Retention::Unknown => {
            format!("{} decides how long the file is kept.", target.kind.name())
        }
    }
}
