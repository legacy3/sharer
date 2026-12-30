//! News for the time when nobody looks at the main window, on a small slip.
//!
//! Hidden behind the tray icon or another program is the normal way to use `ShareR`.
//! Without a slip a shortcut would give no sign of what became of it.
//! Only a question brings up the main window, because nothing goes on without an answer.

use sharer::storage::Storage as _;

use super::{
    artifact::CaptureTarget,
    desktop::{Desktop, Effect, WindowReason},
    state::{ConfirmedAction, NoticeArea, Page, Unfinished, WindowPresence},
};

/// Set as soon as the user has heard that `ShareR` goes on without its window.
pub(super) const KNOWS_TRAY: &str = "knows-tray";

/// What a slip is about. Everything else is in the state already.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Slip {
    /// The latest result, and the upload that is started from it.
    Result,
    /// A new capture or something else is on its way to the host.
    Sending,
    /// The latest attempt has failed, or something is wrong with its result.
    Failure,
    /// A shortcut came too early, for this reason.
    Refused(&'static str),
    /// A recording has just begun, and this is how it ends.
    Recording,
    /// Some of the saved shortcuts do nothing.
    DeadShortcuts,
    /// The window was closed for the first time, and `ShareR` goes on without it.
    StillRunning,
}

impl Desktop {
    /// The application has started without a window, so nobody hears of dead shortcuts there.
    pub(crate) fn started_hidden(&mut self) {
        if !self.state.settings.dead_shortcuts.is_empty() && !self.put_slip(Slip::DeadShortcuts) {
            self.request(Effect::OfferWindow);
        }
    }

    pub(super) fn knows_tray(&self) -> bool {
        // Whoever has trouble with the storage hears about that, and not about this every time.
        !matches!(self.storage.read(KNOWS_TRAY), Ok(None))
    }

    /// The window has just gone away. Say once that this is not the end.
    ///
    /// Before the setup is finished it is said every time, because nothing works until then.
    /// The icon and the shortcut are introduced afterwards.
    pub(super) fn introduce_tray(&mut self) {
        let is_told =
            std::mem::take(&mut self.pending.introduction) && self.put_slip(Slip::StillRunning);

        if is_told && self.config.behavior.onboarding_complete {
            // The worst that can happen is that it is said once more.
            let _ = self.storage.write(KNOWS_TRAY, b"yes");
        }
    }

    /// Closing the window was meant to end the application.
    pub(crate) fn quit_from_slip(&mut self) {
        self.close_slip();
        self.quit_requested();
    }

    /// The slip has been read, or its window is gone.
    ///
    /// It can have been the only way to end the recording, or a refusal in the place of that.
    pub(crate) fn dismiss_slip(&mut self) {
        let was_way_out = self.is_slip_way_out();

        self.close_slip();

        if was_way_out {
            self.keep_recording_in_reach();
        }
    }

    /// The window system cannot show a slip.
    ///
    /// News can wait until somebody opens the window. The rest has to be seen now.
    pub(crate) fn slip_failed(&mut self) {
        let slip = self.state.slip.as_deref().copied();

        self.close_slip();

        match slip {
            Some(Slip::Refused(_)) => self.request(Effect::ShowWindow),
            Some(Slip::Failure | Slip::DeadShortcuts) => self.request(Effect::OfferWindow),
            Some(Slip::Recording) => self.keep_a_way_out(),
            Some(Slip::Result | Slip::Sending | Slip::StillRunning) | None => {}
        }
    }

    /// Whether the slip is all that ends the recording, so that it stays.
    pub(crate) fn is_slip_needed(&self) -> bool {
        matches!(self.state.slip.as_deref(), Some(Slip::Recording))
            && !self.can_stop_unseen()
            && !self.state.window.is_open()
    }

    /// The reader wants to see everything that the main window knows.
    pub(crate) fn open_from_slip(&mut self) {
        let slip = self.state.slip.as_deref().copied();

        self.close_slip();

        match slip {
            Some(Slip::DeadShortcuts) => return self.open_settings(),

            // The page of the last visit can be another one.
            Some(Slip::Result | Slip::Sending | Slip::Failure | Slip::Recording)
                if !self.is_covered() =>
            {
                self.show_page(Page::Capture);
            }

            _ => {}
        }

        self.request(Effect::ShowWindow);
    }

    /// Try once more what the slip says has failed. A slip goes on with the progress.
    pub(crate) fn retry_from_slip(&mut self) {
        self.close_slip();

        match self.state.latest.unfinished() {
            Some(Unfinished::Capture) => self.retry_held(),
            Some(Unfinished::File) => self.retry_unsent(),
            Some(Unfinished::Upload) => self.upload(CaptureTarget::Latest),
            None => {}
        }

        if self.state.work.is_uploading() {
            self.put_slip(if self.state.latest.is_source {
                Slip::Result
            } else {
                Slip::Sending
            });
        } else {
            self.reveal_hidden_failure();
        }
    }

    /// Tell of a recording that nothing can end any more. The icon in the tray may be gone.
    pub(super) fn keep_recording_in_reach(&mut self) {
        if !self.is_slip_way_out() && !self.can_stop_unseen() && !self.state.window.is_open() {
            self.tell_of_recording();
        }
    }

    /// A job has ended well. In the main window everybody sees that.
    pub(super) fn hand_out_result(&mut self) {
        if !self.state.status.tone.needs_attention() {
            self.put_slip(Slip::Result);
        }
    }

    /// A file goes to the host. A slip from which that was started tells it already.
    ///
    /// So does one that has just refused a shortcut, because it shows the progress as well.
    pub(super) fn hand_out_sending(&mut self) {
        let has_begun_here =
            self.state.latest.is_source && matches!(self.state.slip.as_deref(), Some(Slip::Result));

        if self.state.work.is_uploading() && !has_begun_here && !self.says_to_wait() {
            self.put_slip(Slip::Sending);
        }
    }

    /// A recording runs. In the main window everybody sees that, and how it ends.
    pub(crate) fn tell_of_recording(&mut self) {
        if self.state.work.is_recording() && !self.put_slip(Slip::Recording) {
            self.keep_a_way_out();
        }
    }

    /// Nobody should have to open the window to learn that something has failed.
    pub(super) fn reveal_hidden_failure(&mut self) {
        let serial = self.state.status.serial();
        let is_told = self.pending.told_failure == Some(serial);

        if self.state.window == WindowPresence::Shown
            || self.state.work.is_busy()
            || !self.state.status.tone.needs_attention()
            || is_told
        {
            return;
        }

        self.pending.told_failure = Some(serial);

        let asks_about_it = self.state.confirmation.as_ref().is_some_and(|question| {
            matches!(question.action, ConfirmedAction::UploadAsItIs { .. })
        });

        if asks_about_it {
            // Nothing goes on without an answer, and the user has just started the upload.
            self.request(Effect::ShowWindow);
        } else if self.is_covered() || !self.put_slip(Slip::Failure) {
            self.request(Effect::OfferWindow);
        }
    }

    /// A shortcut or the tray wants something that has to wait. Say so where the user looks.
    pub(super) fn refuse(&mut self) {
        let is_covered = self.is_covered();
        let Some(reason) = self.state.work.refusal().filter(|_| !is_covered) else {
            return self.request(Effect::ShowWindow);
        };

        if self.state.window == WindowPresence::Shown {
            self.ask_to_wait(NoticeArea::Application, "");
            self.request(Effect::ShowWindow);
        } else if !self.put_slip(Slip::Refused(reason)) {
            self.request(Effect::ShowWindow);
        }
    }

    /// Whether a slip refuses what somebody has just asked for.
    pub(super) fn says_to_wait(&self) -> bool {
        matches!(self.state.slip.as_deref(), Some(Slip::Refused(_)))
    }

    /// The work that a slip is about has ended.
    pub(super) fn withdraw_wait(&mut self) {
        if matches!(
            self.state.slip.as_deref(),
            Some(Slip::Sending | Slip::Refused(_) | Slip::Recording)
        ) {
            self.close_slip();
        }
    }

    /// Whether anything on the screen has a picture of the latest result.
    pub(super) const fn shows_latest(&self) -> bool {
        !matches!(self.state.window, WindowPresence::Closed) || self.state.slip.is_some()
    }

    /// The slip is about something that is over, or the user goes on elsewhere.
    pub(crate) fn close_slip(&mut self) {
        if self.state.slip.take().is_none() {
            return;
        }

        self.request(Effect::CloseSlip);

        if self.state.window == WindowPresence::Closed {
            self.suspend_preview();
        }
    }

    /// Whether the slip can end the recording, or refuses something in the place of that.
    fn is_slip_way_out(&self) -> bool {
        matches!(
            self.state.slip.as_deref(),
            Some(Slip::Refused(_) | Slip::Recording)
        )
    }

    /// Bring the window back if no slip can end the recording.
    ///
    /// It may cover the region then.
    fn keep_a_way_out(&mut self) {
        if self.state.work.is_recording() && !self.can_stop_unseen() {
            // Only a window that a capture has hidden can be restored.
            self.request(if self.state.window == WindowPresence::Closed {
                Effect::OfferWindow
            } else {
                Effect::RestoreWindow
            });
        }
    }

    /// The setup and a question are answered in the window.
    const fn is_covered(&self) -> bool {
        self.state.wizard.visible || self.state.confirmation.is_some()
    }

    /// Returns whether the slip will be seen.
    fn put_slip(&mut self, slip: Slip) -> bool {
        let is_away = self.state.window != WindowPresence::Shown;
        let is_coming = self.pending.window == Some(WindowReason::Asked)
            || self.is_window_due()
            || self
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::ShowWindow | Effect::OfferWindow));

        if !is_away || is_coming || !self.config.behavior.show_notifications {
            return false;
        }

        self.state.slip = Some(self.teller.tell(slip));
        self.request(Effect::ShowSlip);
        self.refresh_preview();

        true
    }
}
