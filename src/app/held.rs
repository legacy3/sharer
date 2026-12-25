//! Captures that no folder has taken, for example because the drive is full.
//!
//! They stay in memory until they are saved or uploaded, or until the user lets go of them.
//! A recording has a file as well, in which the next start finds it.
//! None of them makes room for another one, so the interface tells how many there are.

use std::{path::PathBuf, sync::Arc};

use anyhow::Result;
use sharer::{
    storage::capture_directory_or_default,
    upload::{UploadPayload, UploadTarget},
};

use super::{
    capture::capture_upload_options,
    desktop::Desktop,
    job::{FailureStage, Job, JobSource, UploadOptions},
    quitting::Quitting,
    settings,
    state::{Confirmation, ConfirmedAction, JobFile, Tone},
};

/// What is known about the upload of a capture. The worker does not give it back with the file.
#[derive(Debug, Default)]
pub(super) struct CaptureUpload {
    /// The host that it was to go to when it was made. Without one it stays on this computer.
    host: Option<UploadTarget>,
    /// The host had all of it once, but has not answered. So it may be public.
    is_unanswered: bool,
}

impl CaptureUpload {
    pub fn of(job: &Job) -> Self {
        Self {
            host: job.host(),
            is_unanswered: job.source.is_unanswered(),
        }
    }
}

/// A capture that exists nowhere else.
pub(super) struct HeldCapture {
    pub payload: UploadPayload,
    upload: CaptureUpload,
}

impl HeldCapture {
    /// Whether another start of `ShareR` saves it just as well.
    ///
    /// That one finds only the file, and nothing that is known about its upload.
    pub fn can_wait(&self) -> bool {
        let CaptureUpload {
            host,
            is_unanswered,
        } = &self.upload;

        host.is_none() && !is_unanswered && self.payload.outlives_program()
    }
}

/// Who wants another attempt with the held captures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HeldRetry {
    /// The user has asked for it, so a capture also goes to its host.
    Asked,
    /// `ShareR` tries it by itself, and only saves them.
    ///
    /// A host that has not answered can have the capture already, so an upload needs a click.
    Unasked,
}

impl Desktop {
    /// Keep a capture that exists nowhere else. `stage` is where the last attempt has failed.
    ///
    /// One that has failed again goes behind the others, so that it is not in their way.
    pub(super) fn hold(&mut self, capture: UploadPayload, stage: FailureStage) {
        let CaptureUpload {
            host,
            is_unanswered,
        } = std::mem::take(&mut self.capture_upload);
        let upload = CaptureUpload {
            // Whoever has canceled the upload does not want another one.
            host: host.filter(|_| !self.cancellation.is_cancelled()),
            // A later attempt that fails in another way does not take anything back.
            is_unanswered: is_unanswered || stage == FailureStage::UploadUnanswered,
        };

        self.state.latest.is_held = true;
        self.state.held.push(JobFile {
            is_only_copy: !capture.outlives_program(),
            ..JobFile::of(&capture)
        });
        self.held.push(HeldCapture {
            payload: capture,
            upload,
        });
    }

    /// The user wants to save or upload all of them once more.
    ///
    /// This goes by the settings as they are now.
    pub(crate) fn retry_held(&mut self) {
        self.try_held(HeldRetry::Asked);
    }

    /// The attempt with one of them has ended well. Returns whether the next one is on its way.
    ///
    /// Whoever cancels an upload or is asked something does not want the next one yet.
    pub(super) fn goes_on_with_held(&mut self) -> bool {
        let retry = self.pending.retries_held.take();
        let next = retry.or_else(|| self.pending.left_behind.then_some(HeldRetry::Unasked));

        if let Some(retry) = next
            && self.state.status.tone == Tone::Success
        {
            self.try_held(retry);
        }

        self.pending.retries_held.is_some()
    }

    /// Save the recordings for which the last session had no time left.
    ///
    /// What `ShareR` was started for comes first.
    pub(super) fn take_up(&mut self, recordings: Vec<UploadPayload>) {
        for payload in recordings {
            self.state.held.push(JobFile::of(&payload));
            // Nobody waits for a link to it any more.
            self.held.push(HeldCapture {
                payload,
                upload: CaptureUpload::default(),
            });
        }

        self.pending.left_behind = true;
        self.turn_to_left_behind();
    }

    /// Save them now if they still wait for that and nothing else is going on.
    ///
    /// Nobody who wants to quit has to wait for them, because the next start finds them again.
    pub(super) fn turn_to_left_behind(&mut self) {
        let latest = &self.state.latest;
        let is_put_off = self.pending.quit.is_some()
            // The encoder is ready, and its dialog offers to record now.
            || self.state.encoder.is_some()
            // Nothing but the last attempt knows a chosen file that has not arrived.
            || latest.unsent.is_some();

        if self.pending.left_behind && !is_put_off {
            self.save_held();
        }
    }

    /// Save all of them, because no window opens in which somebody could ask for more.
    ///
    /// Returns whether an attempt is running. After it the window is tried again.
    pub(super) fn save_held_unseen(&mut self) -> bool {
        let count = self.held.len();
        let before = self.pending.saved_unseen.take();

        // After an attempt that has saved nothing, the user has to do something first.
        if count == 0 || before.is_some_and(|before| before <= count) {
            return false;
        }

        // Nobody sees the question, and it is over once the captures are saved.
        let question = self.state.confirmation.take();

        self.save_held();

        if !self.state.work.is_busy() {
            return false;
        }

        if question.is_some_and(|question| {
            matches!(question.action, ConfirmedAction::DiscardCaptureAndQuit)
        }) {
            self.pending.quit = Some(Quitting::WhenDone);
        }

        self.pending.saved_unseen = Some(count);

        true
    }

    /// Ask before the captures are gone for good.
    pub(crate) fn ask_discard_held(&mut self) {
        let captures = self.state.held.iter();
        let names = captures
            .map(|capture| capture.name.clone())
            .collect::<Vec<_>>();

        self.ask_about_held(
            &names,
            ["Discard this capture?", "Discard these captures?"],
            "Discard",
            ConfirmedAction::DiscardCapture,
        );
    }

    /// The same question on the way out, about those that are gone with the program.
    pub(super) fn ask_discard_held_and_quit(&mut self) {
        let captures = self.state.held_in_memory();
        let names = captures
            .map(|capture| capture.name.clone())
            .collect::<Vec<_>>();

        self.ask_about_held(
            &names,
            ["Quit without this capture?", "Quit without these captures?"],
            "Discard and quit",
            ConfirmedAction::DiscardCaptureAndQuit,
        );
    }

    /// Give all of them up.
    pub(super) fn let_go(&mut self) {
        self.state.held.clear();

        for capture in self.held.drain(..) {
            capture.payload.discard();
        }
    }

    /// Give up what is gone with the program. The next start saves the recordings.
    pub(super) fn let_go_and_quit(&mut self) {
        self.state.held.retain(|capture| !capture.is_only_copy);
        self.held
            .retain(|capture| capture.payload.outlives_program());
        self.quit_when_done();
    }

    /// Save all of them, although nobody has asked for that right now.
    ///
    /// What has failed before is newer than they are, so it is told again after them.
    fn save_held(&mut self) {
        let latest = &self.state.latest;
        // A new capture without a folder is one of them, and its next attempt tells more.
        // But that one uploads nothing, so it cannot tell why there is no link.
        // A question has already told that metadata cannot be removed.
        let failure = latest.ended.clone().filter(|failure| {
            (!latest.is_held || failure.stage.is_about_the_host())
                && failure.stage != FailureStage::Metadata
        });

        self.try_held(HeldRetry::Unasked);
        self.interrupted = failure.filter(|_| self.pending.retries_held.is_some());
    }

    /// Send the oldest one. The others follow as long as nothing goes wrong.
    ///
    /// Whoever wants to quit does not wait for those that the next start saves just as well.
    fn try_held(&mut self, retry: HeldRetry) {
        if !self.can_start_job() {
            return;
        }

        let is_quitting = self.pending.quit.is_some();
        let is_put_off = |capture: &HeldCapture| is_quitting && capture.can_wait();

        // They still have their turn if `ShareR` stays open after all.
        self.pending.left_behind = self.held.iter().any(is_put_off);

        let mut captures = self.held.iter().enumerate();
        let Some((index, capture)) = captures.find(|(_, capture)| !is_put_off(capture)) else {
            return;
        };

        match self.destination_of(capture, retry) {
            Ok((upload, save_directory)) => {
                self.state.held.remove(index);

                let HeldCapture {
                    payload,
                    upload: known,
                } = self.held.remove(index);
                // This is an older capture, and not the one that a start has asked for.
                let owed = self.pending.owed;

                self.send_capture(Job {
                    source: JobSource::Prepared {
                        payload,
                        // The failure that left it behind has already told.
                        warning: None,
                        save_directory,
                        is_unanswered: known.is_unanswered,
                    },
                    upload,
                    shown: None,
                    remove_exif: self.config.privacy.remove_exif,
                    // The clipboard got it when it was taken.
                    copy_image: false,
                    cancellation: Arc::clone(&self.cancellation),
                });
                self.pending.owed = owed;
                // If it fails again, the user can still ask for its upload.
                self.capture_upload = known;
                self.pending.retries_held = self.state.work.is_busy().then_some(retry);
            }

            Err(error) => self.fail(FailureStage::Settings, &format!("{error:#}")),
        }
    }

    /// How to upload one of them, and the folder that it goes to.
    ///
    /// Settings that have changed since it was made can keep it here.
    /// They never send it to a host that nobody had in mind for it.
    fn destination_of(
        &self,
        capture: &HeldCapture,
        retry: HeldRetry,
    ) -> Result<(Option<UploadOptions>, Option<PathBuf>)> {
        let upload = match &capture.upload.host {
            Some(host) if retry == HeldRetry::Asked => capture_upload_options(&self.config)?
                .filter(|options| options.uploader.is_same_host(host)),

            Some(_) | None => None,
        };
        let save_directory = if upload.is_some() {
            settings::configured_capture_directory(&self.config)?
        } else {
            // It needs a folder, also if new captures are only uploaded by now.
            Some(capture_directory_or_default(
                &self.config.capture_directory,
            )?)
        };

        Ok((upload, save_directory))
    }

    /// One question is about all of these. `title` is for a single one, and for several.
    fn ask_about_held(
        &mut self,
        names: &[String],
        title: [&'static str; 2],
        action_label: &'static str,
        action: ConfirmedAction,
    ) {
        let [title_of_one, title_of_all] = title;
        let (title, description, target) = match names {
            [] => return,

            [name] => (
                title_of_one,
                "No folder has taken it, so you cannot get it back.",
                name.clone(),
            ),

            names => (
                title_of_all,
                "No folder has taken them, so you cannot get them back.",
                format!("{} captures", names.len()),
            ),
        };

        self.ask(Confirmation {
            title,
            description: description.into(),
            target,
            action_label,
            action,
        });
    }
}

#[cfg(test)]
mod tests;
