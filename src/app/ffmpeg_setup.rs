//! User-requested setup of the optional recording encoder.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context as _, Result};
use num_traits::ToPrimitive as _;
use sharer::{
    config::RecordingFormat,
    presentation::{COMPUTER, format_size},
};

use super::{
    desktop::{Desktop, DesktopEvent, Effect},
    fault::contained,
    state::{EncoderPhase, EncoderSetup, Status, Tone, Work},
};
use crate::recording::ffmpeg;

const MIB: u64 = 1024 * 1024;

/// Report of the download thread.
#[derive(Debug)]
pub(crate) enum EncoderEvent {
    Progress {
        downloaded: u64,
        total: Option<u64>,
    },
    Finished {
        cancelled: bool,
        result: Result<PathBuf>,
    },
}

impl Desktop {
    /// Explain why MP4 needs `FFmpeg` and offer to download it.
    pub(super) fn offer_encoder(&mut self) {
        self.offer_encoder_from(ffmpeg::install::source().as_ref().ok());
    }

    pub(super) fn offer_encoder_from(&mut self, source: Option<&ffmpeg::install::DownloadSource>) {
        let download_available = source.is_some();
        let message = if let Some(source) = source {
            format!(
                "ShareR downloads this free video tool from {} to its own folder. WebP recordings work without it.",
                source.provider
            )
        } else {
            format!(
                "ShareR cannot download this free video tool for this {COMPUTER}. Install FFmpeg yourself, or record as WebP."
            )
        };

        self.state.work = Work::EncoderSetup;
        self.state.encoder = Some(EncoderSetup {
            message,
            phase: EncoderPhase::Offered,
            download_available,
        });
        self.tell(Status::new(
            Tone::Neutral,
            "FFmpeg required",
            if download_available {
                "Download FFmpeg, or record as WebP instead."
            } else {
                "Install FFmpeg yourself, or choose WebP in Settings."
            },
        ));
        self.request(Effect::ShowWindow);
    }

    /// Leave the dialog, or stop the running download first.
    pub(crate) fn cancel_encoder_setup(&mut self) {
        let Some(setup) = &mut self.state.encoder else {
            return;
        };

        match setup.phase {
            EncoderPhase::Cancelling { .. } => {}

            EncoderPhase::Downloading { progress } => {
                setup.phase = EncoderPhase::Cancelling { progress };
                "The partial download is removed.".clone_into(&mut setup.message);
                self.encoder_cancelled.store(true, Ordering::Release);
            }

            EncoderPhase::Offered | EncoderPhase::Failed => self.close_encoder_setup(Status::new(
                Tone::Neutral,
                "FFmpeg setup canceled",
                "Choose WebP in Settings to record without FFmpeg.",
            )),

            EncoderPhase::Ready => {
                self.close_finished_encoder_setup();
            }
        }

        self.turn_to_left_behind();
    }

    /// Start the recording that had to wait for the encoder.
    pub(crate) fn record_with_encoder(&mut self) {
        if self.close_finished_encoder_setup() {
            self.toggle_recording();
        }
    }

    /// Record without `FFmpeg` from now on, beginning with the recording that asked.
    pub(crate) fn record_as_webp(&mut self) {
        let Some(setup) = &self.state.encoder else {
            return;
        };

        if !matches!(setup.phase, EncoderPhase::Offered | EncoderPhase::Failed) {
            return;
        }

        match self.apply_beside_draft(|config| config.recording_format = RecordingFormat::Webp) {
            Ok(()) => {
                self.close_encoder_setup(Status::settings_saved());
                self.toggle_recording();
            }

            Err(error) => {
                if let Some(setup) = &mut self.state.encoder {
                    setup.phase = EncoderPhase::Failed;
                    setup.message = format!("The format could not be changed: {error:#}");
                }
            }
        }
    }

    /// Nothing waits for an answer once the encoder is installed. Returns whether it is.
    pub(super) fn close_finished_encoder_setup(&mut self) -> bool {
        let is_finished = self
            .state
            .encoder
            .as_ref()
            .is_some_and(|setup| setup.phase == EncoderPhase::Ready);

        if is_finished {
            self.state.encoder = None;
        }

        is_finished
    }

    pub(crate) fn download_encoder(&mut self) {
        if !self.begin_encoder_download() {
            return;
        }

        let proxy_required = self.require_proxy || self.config.privacy.require_tor;
        let cancelled = Arc::clone(&self.encoder_cancelled);
        let events = self.events.clone();
        let spawned = std::thread::Builder::new()
            .name("sharer-ffmpeg-download".into())
            .spawn(move || {
                let mut previous_step = None;
                let finished =
                    finish_download(&cancelled, || {
                        ffmpeg::install::install(proxy_required, &cancelled, |downloaded, total| {
                            // One message per percent, or per megabyte when the size is unknown.
                            let step = total
                                .filter(|total| *total > 0)
                                .map_or(downloaded / MIB, |total| downloaded * 100 / total);

                            if previous_step != Some(step) {
                                previous_step = Some(step);
                                let _ = events.try_send(DesktopEvent::Encoder(
                                    EncoderEvent::Progress { downloaded, total },
                                ));
                            }
                        })
                    });
                let _ = events.try_send(DesktopEvent::Encoder(finished));
            });

        if let Err(error) = spawned {
            self.receive_encoder_event(EncoderEvent::Finished {
                cancelled: false,
                result: Err(error.into()),
            });
        }
    }

    pub(super) fn begin_encoder_download(&mut self) -> bool {
        let Some(setup) = &mut self.state.encoder else {
            return false;
        };

        if !setup.download_available
            || !matches!(setup.phase, EncoderPhase::Offered | EncoderPhase::Failed)
        {
            return false;
        }

        setup.phase = EncoderPhase::Downloading { progress: None };
        "Finding the download…".clone_into(&mut setup.message);
        self.encoder_cancelled.store(false, Ordering::Release);

        true
    }

    pub(super) fn receive_encoder_event(&mut self, event: EncoderEvent) {
        match event {
            EncoderEvent::Progress { downloaded, total } => {
                if let Some(setup) = &mut self.state.encoder
                    && matches!(setup.phase, EncoderPhase::Downloading { .. })
                {
                    let progress = download_progress(downloaded, total);

                    setup.message = match total {
                        Some(total) if downloaded >= total => "Checking and unpacking…".to_owned(),

                        Some(total) => {
                            format!("{} of {}", format_size(downloaded), format_size(total))
                        }

                        None => format_size(downloaded),
                    };
                    setup.phase = EncoderPhase::Downloading { progress };
                }
            }

            // Publishing the verified executable is the commit point. A late Cancel
            // must not claim that an already installed encoder was rolled back.
            EncoderEvent::Finished {
                result: Ok(_),
                cancelled,
            } => {
                let finished = self.state.encoder.take();

                self.close_encoder_setup(Status::new(
                    Tone::Success,
                    "FFmpeg ready",
                    "Press Record region to start an MP4 recording.",
                ));

                // The user may be elsewhere by now, so nothing starts to record by itself.
                self.state.encoder = finished.filter(|_| !cancelled).map(|setup| EncoderSetup {
                    message: "New recordings are saved as MP4.".to_owned(),
                    phase: EncoderPhase::Ready,
                    ..setup
                });
            }

            EncoderEvent::Finished {
                cancelled: true,
                result: Err(_),
            } => self.close_encoder_setup(Status::new(
                Tone::Neutral,
                "FFmpeg setup canceled",
                "You can start the setup again, or record as WebP.",
            )),

            EncoderEvent::Finished {
                cancelled: false,
                result: Err(error),
            } => {
                if let Some(setup) = &mut self.state.encoder {
                    setup.phase = EncoderPhase::Failed;
                    setup.message = failure(&error);
                }

                self.tell(Status::new(
                    Tone::Failure,
                    "FFmpeg setup failed",
                    "Try the download again, or cancel the setup.",
                ));
            }
        }

        self.turn_to_left_behind();
    }

    /// Take the offer back if no window can show it. Nothing runs for it yet.
    ///
    /// It would count as work that never ends. The next recording makes it once more.
    pub(super) fn withdraw_encoder_offer(&mut self) {
        let is_offered = self.state.encoder.as_ref().is_some_and(|setup| {
            matches!(setup.phase, EncoderPhase::Offered | EncoderPhase::Failed)
        });

        if is_offered {
            self.state.encoder = None;
            self.state.work = Work::Idle;
        }
    }

    fn close_encoder_setup(&mut self, status: Status) {
        self.state.encoder = None;
        self.state.work = Work::Idle;
        self.tell(status);
    }
}

/// Install the encoder and report the end, even after a fault.
///
/// The dialog stays open until it hears of one.
fn finish_download(
    cancelled: &AtomicBool,
    install: impl FnOnce() -> Result<PathBuf>,
) -> EncoderEvent {
    let result = contained(install)
        .context("ShareR ran into an unexpected problem")
        .flatten();

    EncoderEvent::Finished {
        cancelled: cancelled.load(Ordering::Acquire),
        result,
    }
}

/// What did not work and what helps, for somebody who never heard of `FFmpeg`.
///
/// The libraries name the address of the download, which helps nobody and fills the dialog.
fn failure(error: &anyhow::Error) -> String {
    let request = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<reqwest::Error>());

    if let Some(request) = request {
        return if request.is_status() {
            "FFmpeg could not be downloaded. It is not available right now, so try again later."
        } else {
            "FFmpeg could not be downloaded. Check your internet connection and try again."
        }
        .to_owned();
    }

    let reason = format!("{error:#}");

    if reason.contains("://") {
        return "FFmpeg could not be installed. Try again.".to_owned();
    }

    format!("FFmpeg could not be installed: {reason}")
}

fn download_progress(downloaded: u64, total: Option<u64>) -> Option<f32> {
    let total = total.filter(|total| *total > 0)?;

    Some((downloaded.to_f32()? / total.to_f32()?).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests;
