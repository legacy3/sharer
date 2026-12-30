//! Setup completion, replay, and reset without touching saved preferences before the end.

use std::path::PathBuf;

use anyhow::Result;
use sharer::{
    config::AppConfig,
    presentation::COMPUTER,
    storage::{capture_directory_or_default, ensure_capture_directory},
    upload::UploaderKind,
};

use super::{
    desktop::{Desktop, Effect},
    settings,
    state::{NoticeArea, RefusedFolder, SettingsSection, Status, Tone, WizardStep},
};
use crate::tray::TrayAction;

const FIRST_SETUP_IS_OPEN: &str = "Finish the setup first, then you can capture.";
const SETUP_IS_OPEN: &str = "Finish or cancel the setup before you capture.";

impl Desktop {
    /// Go on to the review once the chosen destination is complete.
    pub(crate) fn continue_setup(&mut self) {
        self.state.wizard.hint = "";

        match settings::wizard_config(&self.state.wizard, &self.config) {
            Ok(_) => {
                self.state.wizard.error.clear();
                self.state.wizard.folder_error.clear();
                self.state.wizard.step = WizardStep::Review;
            }

            Err(error) => self.state.wizard.error = error.to_string(),
        }
    }

    pub(crate) fn return_to_destination(&mut self) {
        // Coming back to the last step does not finish the setup by itself.
        self.withdraw_wishes();
        self.state.wizard.error.clear();
        self.state.wizard.hint = "";
        self.state.wizard.step = WizardStep::Destination;
    }

    /// Save what the setup describes.
    pub(crate) fn finish_setup(&mut self) {
        self.finish_setup_and(|_| ());
    }

    /// The configuration that finishing the setup would save, or nothing if an answer is missing.
    pub(crate) fn setup_result(&self) -> Option<AppConfig> {
        settings::wizard_config(&self.state.wizard, &self.config).ok()
    }

    /// Choose where the captures of the setup are saved.
    pub(crate) fn choose_setup_folder(&mut self) {
        let current = PathBuf::from(&self.state.wizard.draft.capture_directory);

        self.state.wizard.picks_folder = true;
        self.request(Effect::PickCaptureFolder(current));
    }

    /// Something was started while the setup is open. Returns whether it has begun.
    ///
    /// The last step of the first setup names the shortcut.
    /// Whoever tries it has seen all answers, and so they are saved before the capture starts.
    /// A slow drive only delays both.
    /// Nothing else that is open gets answered by a shortcut.
    pub(super) fn setup_gives_way_to(&mut self, action: TrayAction) -> bool {
        let is_first = !self.config.behavior.onboarding_complete;
        let captures = matches!(
            action,
            TrayAction::Region | TrayAction::Screenshot | TrayAction::Recording
        );

        if is_first
            && captures
            && self.state.window.is_on_screen()
            && self.state.wizard.step == WizardStep::Review
        {
            self.finish_setup_and(move |desktop| {
                // Whoever has put the window away meanwhile does not expect a capture any more.
                if desktop.state.window.is_on_screen() {
                    desktop.run(action);
                }
            });
        } else {
            self.state.wizard.hint = if is_first {
                FIRST_SETUP_IS_OPEN
            } else {
                SETUP_IS_OPEN
            };
        }

        !self.state.wizard.visible
    }

    /// Keep captures on this computer, or leave a setup that was opened again.
    pub(crate) fn skip_setup(&mut self) {
        if self.state.work.is_busy() {
            return;
        }

        if self.config.behavior.onboarding_complete {
            self.state.wizard.visible = false;
            self.state.wizard.error.clear();

            return;
        }

        let mut next = self.config.clone();

        next.behavior.onboarding_complete = true;
        next.behavior.auto_upload_captures = false;
        next.behavior.save_captures = true;

        if let Err(error) = settings::ensure_default_capture_directory(&mut next) {
            self.state.wizard.error = error.to_string();

            return;
        }

        match self.apply_settings(next) {
            Ok(()) => {
                self.tell(Status::ready(format!(
                    "Captures stay on this {COMPUTER}. You can add a host in Settings."
                )));
                self.ask_for_screen_access();
            }

            Err(error) => self.setup_failed(&error),
        }
    }

    /// End the first setup where a folder can be typed. Returns whether that was possible.
    ///
    /// Some desktops have no folder dialog, and then nothing else leads past a useless folder.
    /// The setup is over without uploads, so its answers about them are not taken over.
    pub(crate) fn type_setup_folder(&mut self) -> bool {
        let refused = RefusedFolder {
            path: self
                .setup_result()
                .map_or_default(|next| next.capture_directory),
            reason: self.state.wizard.folder_error.clone(),
        };

        self.skip_setup();

        if self.state.wizard.visible {
            return false;
        }

        self.show_settings(SettingsSection::Capture);
        // The field says what is wrong, as it does after a save that was refused.
        self.edit_settings(|draft| draft.capture_directory.clone_from(&refused.path));
        self.state.settings.refused_folder = Some(refused);

        true
    }

    /// Open the setup again, filled with the saved configuration.
    pub(crate) fn restart_setup(&mut self) {
        self.open_setup(false);
    }

    /// Open the setup with default preferences. Connections and the capture folder stay.
    ///
    /// So does the answer to where captures go.
    /// The defaults upload every capture, and nobody has agreed to that yet.
    pub(crate) fn reset_settings(&mut self) {
        self.open_setup(true);
    }

    /// Save what the setup describes, and go on with `then` if that was possible.
    fn finish_setup_and(&mut self, then: impl FnOnce(&mut Self) + Send + 'static) {
        if self.state.work.is_busy() {
            return;
        }

        let next = match settings::wizard_config(&self.state.wizard, &self.config) {
            Ok(next) => next,

            Err(error) => {
                self.state.wizard.step = WizardStep::Destination;
                self.state.wizard.error = error.to_string();

                return;
            }
        };

        if !next.behavior.save_captures {
            return self.finish_checked_setup(next, Ok(()), then);
        }

        let folder = next.capture_directory.clone();
        let (step, revision) = (self.state.wizard.step, self.state.wizard.revision);

        self.ask_drive(NoticeArea::Application, move || {
            let prepared = prepare_folder(&folder);

            move |desktop: &mut Self| {
                let wizard = &desktop.state.wizard;
                let is_the_same =
                    wizard.visible && wizard.step == step && wizard.revision == revision;

                // Whoever has changed an answer meanwhile has not agreed to the new one yet.
                if is_the_same
                    && desktop.setup_result().as_ref() == Some(&next)
                    && !desktop.ask_to_wait(NoticeArea::Application, "then finish the setup")
                {
                    desktop.finish_checked_setup(next, prepared, then);
                }
            }
        });
    }

    /// The drive has told whether the folder takes captures.
    fn finish_checked_setup(
        &mut self,
        next: AppConfig,
        prepared: Result<()>,
        then: impl FnOnce(&mut Self),
    ) {
        if let Err(error) = prepared {
            let reason = error.root_cause().to_string();
            // The number of the error helps nobody here.
            let reason = reason.split(" (os error").next().unwrap_or(&reason);

            self.state.wizard.step = WizardStep::Destination;
            reason.clone_into(&mut self.state.wizard.folder_error);

            return;
        }

        // The setup only opens over a clean draft, but a folder dialog may have answered since.
        let settings = &self.state.settings;
        let chosen_folder = settings
            .dirty
            .then(|| settings.draft.capture_directory.clone());

        let was_complete = self.config.behavior.onboarding_complete;
        let was_reset = self.state.wizard.reset;
        let mut known = self.config.clone();

        // The setup asks about uploads, so its answer counts even if it is the same as before.
        known.behavior.auto_upload_captures = !next.behavior.auto_upload_captures;

        // The chosen host counts in the same way, also if it is only for the button "Upload".
        if self.state.wizard.provider.is_some() {
            known.uploader_kind = other_than(next.uploader_kind);
        }

        match self.apply_answers(next, &known) {
            Ok(()) => {
                if was_complete {
                    self.tell(self.finished_again(was_reset));
                } else {
                    self.ask_for_screen_access();
                    self.state.status.amend(|status| {
                        *status =
                            Status::ready("Setup saved. You can change this later in Settings.");
                    });
                }

                if let Some(folder) = chosen_folder {
                    self.edit_settings(|draft| draft.capture_directory = folder);
                }

                then(self);
            }

            Err(error) => self.setup_failed(&error),
        }
    }

    /// Let macOS ask now, and not in the middle of the first capture.
    ///
    /// Without an answer that capture tells what to do.
    fn ask_for_screen_access(&self) {
        let _ = (self.screen_access)();
    }

    /// The setup leads back to another page, which has nothing new to show by itself.
    fn finished_again(&self, was_reset: bool) -> Status {
        if was_reset {
            return Status::new(
                Tone::Success,
                "Settings reset",
                "Your hosts, keys, capture folder, and history were kept.",
            );
        }

        let detail = match self.config.uploader_kind {
            _ if !self.config.behavior.auto_upload_captures => {
                format!("New captures stay on this {COMPUTER}.")
            }

            UploaderKind::Custom => "New captures are uploaded to your server.".to_owned(),

            host => format!("New captures are uploaded to {}.", host.name()),
        };

        Status::new(Tone::Success, "Setup saved", detail)
    }

    fn setup_failed(&mut self, error: &anyhow::Error) {
        self.show_settings_error(error);
        self.state.wizard.error = self.state.settings.refusal();
        self.state.settings.error = None;
    }

    fn open_setup(&mut self, reset: bool) {
        if self.state.work.is_busy() || self.state.confirmation.is_some() {
            return;
        }

        if self.state.settings.dirty {
            self.show_settings_error(&anyhow::Error::msg(
                "Save or discard your settings changes before you open the setup.",
            ));

            return;
        }

        self.finish_shortcut_recording();
        let revision = self.state.wizard.revision.wrapping_add(1);

        self.state.wizard = if reset {
            let mut defaults = settings::reset_preferences(&self.config);
            let behavior = &self.config.behavior;

            defaults.behavior.auto_upload_captures =
                behavior.onboarding_complete && behavior.auto_upload_captures;
            settings::wizard_state(&defaults, true, revision)
        } else {
            settings::wizard_state(&self.config, false, revision)
        };
        self.state.wizard.visible = true;
    }
}

/// Any other host. Compared with it, `chosen` is always a change.
fn other_than(chosen: UploaderKind) -> UploaderKind {
    if chosen == UploaderKind::Litterbox {
        UploaderKind::Catbox
    } else {
        UploaderKind::Litterbox
    }
}

/// Create the folder that the setup promises, while somebody can still choose another one.
///
/// What is in the way is told in the words of the settings, where the user may try again.
fn prepare_folder(folder: &str) -> Result<()> {
    let folder = capture_directory_or_default(folder)?;

    ensure_capture_directory(&folder)
        .map_err(|error| settings::obstacle(&error, &folder).map_or(error, anyhow::Error::msg))
}
