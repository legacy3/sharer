//! Closing the window and leaving the application, also while something is running.
//!
//! Nothing that runs is cut off without a word, and nothing refuses to end without a way out.

use std::{sync::mpsc, time::Duration};

use sharer::presentation::by_system;

use super::{
    desktop::{Desktop, Effect},
    state::{Confirmation, ConfirmedAction, NoticeArea, Page, Status, Tone, WindowPresence, Work},
};

/// The setup of the encoder has buttons of its own that end it.
pub(super) const BLOCKED_BY_ENCODER: &str =
    "ShareR cannot quit yet. Cancel the FFmpeg setup first.";

/// Windows gives a program five seconds at the end of a session.
pub(super) const LAST_MOMENTS: Duration = Duration::from_secs(4);

/// The capture has no file yet. If its upload does not end well, it gets one.
const ONLY_COPY_IS_SENT: &str = by_system(
    "If you quit now, ShareR keeps the capture on this Mac. The host may keep it too, but you get \
     no link to open or delete it.",
    "If you quit now, ShareR keeps the capture on this PC. The host may keep it too, but you get \
     no link to open or delete it.",
);

/// The user has asked to quit while something was running.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Quitting {
    /// A result that needs a look keeps the application open.
    WhenDone,
    Anyway,
}

impl Desktop {
    /// The user asked to close the window.
    ///
    /// Behind an icon in the tray running work simply goes on, as it does after a shortcut.
    pub(crate) fn close_requested(&mut self) {
        self.finish_shortcut_recording();

        if self.state.work == Work::EncoderSetup {
            self.explain_encoder();
        } else if self.config.behavior.minimize_to_tray && self.state.tray_available {
            // Whoever closes the window on a question does not want what it is about.
            self.answer_confirmation(false);

            let preserve_draft = self.state.settings.dirty || self.state.wizard.visible;

            self.pending.introduction = !self.knows_tray();
            self.request(if preserve_draft {
                Effect::HideWindow
            } else {
                Effect::CloseWindow
            });
        } else {
            self.quit_requested();
        }
    }

    /// The user asked to quit from the tray, a menu, or with the last window.
    pub(crate) fn quit_requested(&mut self) {
        self.state.confirmation = None;
        self.pending.owed = None;

        // The overlay gives way at once, and a picture needs no more than a moment.
        if self.is_picturing() {
            self.pending.quit = Some(Quitting::WhenDone);

            return self.leave_selection();
        }

        match &self.state.work {
            Work::Idle => self.quit_unless_drafting(Effect::ShowWindow),

            Work::Uploading(upload) if upload.cancelling => self.quit_anyway(),

            Work::Uploading(_) => {
                let file = self.state.job_file.clone().unwrap_or_default();

                self.request(Effect::ShowWindow);
                self.ask(Confirmation {
                    title: "Quit before the upload is finished?",
                    description: if file.is_only_copy {
                        ONLY_COPY_IS_SENT
                    } else {
                        "If you quit now, the host may keep the file, but you get no link to \
                         open or delete it."
                    }
                    .into(),
                    target: if file.name.is_empty() {
                        "Upload".to_owned()
                    } else {
                        file.name
                    },
                    action_label: "Quit anyway",
                    action: ConfirmedAction::QuitDuringUpload,
                });
            }

            Work::Recording(recording) => {
                let description = if recording.uploads {
                    "ShareR saves and uploads what it has recorded, and then quits."
                } else {
                    "ShareR saves what it has recorded, and then quits."
                };

                self.request(Effect::ShowWindow);
                self.ask(Confirmation {
                    title: "Stop the recording and quit?",
                    description: description.into(),
                    target: "Recording".to_owned(),
                    action_label: "Stop and quit",
                    action: ConfirmedAction::StopRecordingAndQuit,
                });
            }

            Work::EncoderSetup => {
                self.request(Effect::ShowWindow);
                self.explain_encoder();
            }

            Work::ReadingClipboard
            | Work::Saving
            | Work::Encoding
            | Work::Selecting(_)
            | Work::CapturingScreen => {
                self.quit_when_done();
            }
        }
    }

    /// Whether the application ends together with the running work.
    pub(crate) fn quits_when_done(&self) -> bool {
        self.pending.quit == Some(Quitting::WhenDone) && self.state.work.is_busy()
    }

    /// Take the request to quit back.
    pub(crate) fn stay_open(&mut self) {
        self.pending.quit = None;
    }

    /// Finish what is running, and quit after it.
    pub(crate) fn quit_when_done(&mut self) {
        self.withdraw_work_question();

        if self.state.work.is_busy() {
            self.pending.quit = Some(Quitting::WhenDone);
        } else {
            self.quit_unless_drafting(Effect::ShowWindow);
        }
    }

    pub(super) fn stop_recording_and_quit(&mut self) {
        // It may have reached its limit behind the question.
        if self.state.work.is_recording() {
            self.toggle_recording();
        }

        self.quit_when_done();
    }

    /// Save what is being recorded before the system ends `ShareR`.
    ///
    /// At the end of a session nobody can be asked any more, and nobody would get a link.
    /// Links that only the Capture page has get into the history, if it takes them by now.
    /// The worker writes the file and its record, and this waits for it.
    /// After that it tries once more to save the captures that are only in memory.
    /// A recording that needs longer is saved at the next start.
    pub(super) fn finish_before_the_end(&mut self) {
        let _ = self.record_latest();

        self.cancellation.abandon();

        if let Some(stop) = self.recording_stop.take() {
            let _ = stop.send(());
        }

        self.save_held_at_the_end();

        // Without anybody who could send another job, the worker ends after the last one.
        self.jobs = mpsc::channel().0;
        let _ = self.worker_end.recv_timeout(LAST_MOMENTS);
    }

    /// Give up the running upload, whatever the host has by now, and quit.
    pub(super) fn quit_anyway(&mut self) {
        let Work::Uploading(upload) = &mut self.state.work else {
            return self.quit_when_done();
        };

        upload.cancelling = true;
        upload.abandoned = true;
        self.cancellation.abandon();
        self.pending.quit = Some(Quitting::Anyway);
        self.tell(Status::new(
            Tone::Working,
            "Canceling upload…",
            "ShareR quits as soon as the connection is closed.",
        ));
    }

    /// Quit, or ask first about unsaved settings or captures without a file.
    ///
    /// `show` brings up the window for the question.
    pub(super) fn quit_unless_drafting(&mut self, show: Effect) {
        if self.state.held_in_memory().next().is_some() {
            self.request(show);

            return self.ask_discard_held_and_quit();
        }

        if !self.state.settings.dirty {
            return self.request(Effect::Quit);
        }

        self.state.page = Page::Settings;
        self.request(show);
        self.ask(Confirmation {
            title: "Save your changes before you quit?",
            description: "If you do not save, your changes are lost.".into(),
            target: "Unsaved settings".to_owned(),
            action_label: "Discard and quit",
            action: ConfirmedAction::DiscardDraftAndQuit,
        });
    }

    /// The third answer to the question about unsaved settings.
    ///
    /// Settings that cannot be saved keep the application open and say why.
    pub(crate) fn save_and_quit(&mut self) {
        let asks = self.state.confirmation.as_ref().is_some_and(|question| {
            matches!(question.action, ConfirmedAction::DiscardDraftAndQuit)
        });

        if !asks {
            return;
        }

        self.state.confirmation = None;
        self.save_settings_and(Self::quit_when_done);
    }

    pub(super) fn quit_after_discarding(&mut self) {
        self.reset_settings_draft();
        self.quit_when_done();
    }

    /// Quit if the user is only waiting for that, or show what has failed.
    pub(super) fn work_settled(&mut self) {
        if self.state.work.is_busy() {
            return;
        }

        let was_asked = self.withdraw_work_question();

        self.withdraw_wait();

        // A click can still be on its way to the question that is over. It must not agree to lose
        // something, so only the next request to quit asks about that.
        let must_wait = was_asked
            && (self.state.settings.dirty || self.state.held_in_memory().next().is_some());

        match self.pending.quit.take() {
            Some(Quitting::Anyway) => self.quit_unless_drafting(Effect::ShowWindow),

            // Nobody would ever hear of a failure, and a capture could be lost with it.
            Some(Quitting::WhenDone) if !must_wait && !self.state.status.tone.needs_attention() => {
                // The user may work with another program by now, which keeps the keyboard.
                self.quit_unless_drafting(Effect::OfferWindow);
            }

            // Whoever wanted to quit sees in the window why `ShareR` is still there.
            Some(Quitting::WhenDone) if self.state.window != WindowPresence::Shown => {
                self.request(Effect::OfferWindow);
            }

            Some(Quitting::WhenDone) => {}

            // Now nothing would be lost any more if it does not open.
            None if self.held.is_empty() && self.pending.saved_unseen.is_some() => {
                self.pending.saved_unseen = None;
                self.request(Effect::OfferWindow);
            }

            None => {
                // A result with a file stays on the page until the next capture.
                if self.state.latest.ended.is_some() {
                    self.turn_to_left_behind();
                }

                self.reveal_hidden_failure();
            }
        }
    }

    /// The work that a question is about has ended by itself. Returns whether it was open.
    fn withdraw_work_question(&mut self) -> bool {
        let question = self.state.confirmation.take_if(|question| {
            matches!(
                question.action,
                ConfirmedAction::QuitDuringUpload | ConfirmedAction::StopRecordingAndQuit
            )
        });

        question.is_some()
    }

    fn explain_encoder(&mut self) {
        self.state
            .status
            .amend(|status| BLOCKED_BY_ENCODER.clone_into(&mut status.detail));
        self.notify(NoticeArea::Application, BLOCKED_BY_ENCODER, true);
    }
}
