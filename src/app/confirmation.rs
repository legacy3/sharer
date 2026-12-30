//! One-shot questions shown above the page they belong to.

use sharer::{history::HistoryEntry, presentation::safe_text, upload::UploadPayload};

use super::{
    desktop::{Desktop, Effect},
    job::{FailureStage, JobSource},
    state::{Confirmation, ConfirmedAction, Failure, WindowPresence, append_sentence},
};

/// The way on if the question about metadata could not be asked.
const ASK_AGAIN: &str = "Nothing was sent. Upload the file again to decide about its metadata.";

impl Desktop {
    /// Ask before `confirmation.action` runs.
    ///
    /// A second question never replaces the one the user is reading.
    pub(super) fn ask(&mut self, mut confirmation: Confirmation) {
        if self.state.confirmation.is_some() {
            return;
        }

        // Once the encoder is installed, its dialog only tells so. Whoever wants to quit would
        // get no answer behind it.
        self.close_finished_encoder_setup();

        if self.state.encoder.is_some() {
            return;
        }

        confirmation.target = safe_text(&confirmation.target).into_owned();
        self.state.confirmation = Some(confirmation);
    }

    /// Ask whether a photo or a video may go out with everything it tells.
    ///
    /// `capture` is what `ShareR` knows about its place, if a capture was there.
    pub(super) fn ask_about_metadata(
        &mut self,
        reason: &str,
        file: Box<UploadPayload>,
        capture: Option<Box<HistoryEntry>>,
    ) {
        // Whoever has given the upload up does not want to hear of it again, and whoever reads
        // something else must not find this under the pointer.
        if self.cancellation.is_cancelled() || self.shows_dialog() {
            return;
        }

        let Some(options) = self.current_upload_options() else {
            return;
        };

        self.ask(Confirmation {
            title: "Upload with metadata?",
            description: format!(
                "{reason}. This file may reveal where, when, and with which device it was made."
            )
            .into(),
            target: file.filename.clone(),
            action_label: "Upload anyway",
            action: ConfirmedAction::UploadAsItIs {
                file,
                capture,
                options: Box::new(options),
            },
        });

        if let Some(failure) = &mut self.state.latest.ended {
            failure.is_known = true;
        }
    }

    /// Say how to go on where [`Self::ask_about_metadata`] is not going to ask.
    pub(super) fn explain_metadata(&self, failure: &mut Failure) {
        if failure.stage == FailureStage::Metadata && self.shows_dialog() {
            append_sentence(&mut failure.reason, ASK_AGAIN);
        }
    }

    /// Show the copied text before anybody else can read it.
    pub(super) fn ask_about_text(&mut self, text: Box<UploadPayload>) {
        let Some(options) = self.current_upload_options() else {
            return;
        };

        self.ask(Confirmation {
            title: "Upload this text?",
            description: "Anyone with the link can read it.".into(),
            target: text.filename.clone(),
            action_label: "Upload",
            action: ConfirmedAction::UploadText {
                text,
                options: Box::new(options),
            },
        });

        // The shortcut works without a window, but the question does not.
        if self.state.window != WindowPresence::Shown {
            self.request(Effect::ShowWindow);
        }
    }

    /// Answer the open question. Either answer consumes its action.
    pub(crate) fn answer_confirmation(&mut self, accepted: bool) {
        let Some(confirmation) = self.state.confirmation.take() else {
            return;
        };

        if !accepted {
            // They have waited for the answer.
            return self.turn_to_left_behind();
        }

        match confirmation.action {
            ConfirmedAction::DiscardDraftAndQuit => self.quit_after_discarding(),

            ConfirmedAction::QuitDuringUpload => self.quit_anyway(),

            ConfirmedAction::StopRecordingAndQuit => self.stop_recording_and_quit(),

            ConfirmedAction::DiscardCapture => self.let_go(),

            ConfirmedAction::DiscardCaptureAndQuit => self.let_go_and_quit(),

            ConfirmedAction::UploadAsItIs {
                file,
                capture,
                options,
            } => {
                let is_capture = capture.is_some();
                let source = JobSource::AsItIs {
                    payload: *file,
                    capture,
                };

                self.upload_agreed(source, &options);
                self.state.latest.is_source = is_capture && self.state.work.is_uploading();
            }

            ConfirmedAction::UploadText { text, options } => {
                let source = JobSource::AsItIs {
                    payload: *text,
                    capture: None,
                };

                self.upload_agreed(source, &options);
            }

            ConfirmedAction::OpenLatestDeletionPage { name, receipt } => {
                self.open_latest_deletion_page(&name, &receipt);
            }

            ConfirmedAction::OpenHistoryDeletionPage(selection) => {
                self.open_history_deletion_page(&selection);
            }

            ConfirmedAction::RemoveHistoryEntry(selection) => {
                self.remove_history_entry(&selection);
            }

            ConfirmedAction::DeleteLocalFile(selection) => self.delete_local_file(&selection),
        }
    }

    /// Whether a dialog is open, even one that is over by now.
    ///
    /// A click can still be on its way to one of its buttons.
    /// With "Upload anyway" in the place of "Quit when done", it would make the photo public.
    const fn shows_dialog(&self) -> bool {
        self.state.confirmation.is_some() || self.state.encoder.is_some()
    }
}

#[cfg(test)]
mod tests;
