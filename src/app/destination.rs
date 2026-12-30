//! Destination of new captures, and uploads of dropped files.

use std::path::PathBuf;

use sharer::config::AppConfig;

use super::{
    desktop::Desktop,
    state::{NoticeArea, Page, SettingsSection},
};

impl Desktop {
    /// Open the settings at one section. An unsaved draft stays as it is.
    ///
    /// A shortcut field cannot listen any more once another section took its place.
    pub(crate) fn show_settings(&mut self, section: SettingsSection) {
        if section != self.state.settings.section {
            self.finish_shortcut_recording();
        }

        self.state.settings.section = section;
        self.show_page(Page::Settings);
    }

    /// Upload every new capture, or keep new captures on this computer.
    ///
    /// The choice is saved at once and concerns the next capture only.
    /// A running job keeps the options with which it started.
    /// Every other setting of an unsaved draft stays as it is.
    pub(crate) fn upload_new_captures(&mut self, upload: bool) {
        let is_covered = self.state.wizard.visible || self.state.confirmation.is_some();

        if is_covered || self.config.behavior.auto_upload_captures == upload {
            return;
        }

        if upload && !self.state.settings.uploader_ready {
            self.show_settings(SettingsSection::Upload);

            return;
        }

        let choose = |config: &mut AppConfig| {
            config.behavior.auto_upload_captures = upload;

            // Without uploads the local copy is the only one left.
            if !upload {
                config.behavior.save_captures = true;
            }
        };
        let running = self.state.work.is_busy().then(|| self.state.status.clone());

        if let Err(error) = self.apply_beside_draft(choose) {
            self.show_page(Page::Settings);
            self.show_settings_error(&error);

            return;
        }

        if let Some(status) = running {
            // The job is still what matters most.
            self.state.status = status;
        }
    }

    /// Upload the file that was dropped on the window.
    ///
    /// Nobody would notice in time that only one of several files is on its way.
    pub(crate) fn upload_dropped(&mut self, paths: &[PathBuf]) {
        match paths {
            [] => {}

            [path] => self.upload_file(path.clone()),

            _ => self.notify(
                NoticeArea::Application,
                "Several files cannot be uploaded at once. Drop a single file instead.",
                true,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{state::Work, tests::support::Fixture};
    use sharer::upload::UploaderKind;

    #[test]
    fn switching_the_destination_is_saved_and_never_leaves_captures_without_a_place() {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
            config.behavior.auto_upload_captures = true;
            config.behavior.save_captures = false;
        });

        fixture.desktop.upload_new_captures(false);

        let saved = fixture.saved_config();

        assert!(!saved.behavior.auto_upload_captures);
        assert!(saved.behavior.save_captures);

        fixture.desktop.upload_new_captures(true);

        assert!(fixture.saved_config().behavior.auto_upload_captures);
    }

    #[test]
    fn an_unsaved_draft_is_neither_saved_nor_lost_by_switching_the_destination() {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
        });

        fixture
            .desktop
            .edit_settings(|draft| draft.lifetime_seconds = 3600);
        fixture.desktop.upload_new_captures(true);
        let saved = fixture.saved_config();
        let settings = &fixture.desktop.state.settings;

        assert!(saved.behavior.auto_upload_captures);
        assert_eq!(
            saved.lifetime_seconds,
            AppConfig::default().lifetime_seconds
        );
        assert!(settings.dirty);
        assert_eq!(settings.draft.lifetime_seconds, 3600);
        assert!(settings.draft.behavior.auto_upload_captures);
        assert_eq!(settings.refusal(), "");

        // Saving the draft later does not take the choice back.
        fixture.desktop.save_settings();
        let saved = fixture.saved_config();

        assert!(saved.behavior.auto_upload_captures);
        assert_eq!(saved.lifetime_seconds, 3600);
    }

    #[test]
    fn the_next_destination_can_be_chosen_while_a_job_runs() {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
        });

        fixture.desktop.capture_screen();

        let status = fixture.desktop.state.status.clone();

        fixture.desktop.upload_new_captures(true);

        assert!(fixture.saved_config().behavior.auto_upload_captures);
        assert_eq!(fixture.desktop.state.status, status);
        assert_eq!(fixture.desktop.state.work, Work::CapturingScreen);
    }

    #[test]
    fn a_choice_that_cannot_be_saved_leaves_the_status_to_the_running_job() {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
        });

        fixture.desktop.capture_screen();

        let status = fixture.desktop.state.status.clone();

        fixture.break_settings_table();
        fixture.desktop.upload_new_captures(true);

        let state = &fixture.desktop.state;

        assert_eq!(state.status, status);
        assert_eq!(state.page, Page::Settings);
        assert_eq!(
            state.settings.refusal(),
            "Could not save settings: failed to save configuration"
        );
        assert!(!fixture.desktop.config().behavior.auto_upload_captures);
    }

    #[test]
    fn uploads_need_a_complete_uploader_first() {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Custom;
        });

        fixture.desktop.upload_new_captures(true);

        assert!(!fixture.saved_config().behavior.auto_upload_captures);
        assert_eq!(fixture.desktop.state.page, Page::Settings);
        assert_eq!(
            fixture.desktop.state.settings.section,
            SettingsSection::Upload
        );
    }

    #[test]
    fn several_dropped_files_are_refused_with_a_reason() {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
        });
        let files = ["a.txt", "b.txt"].map(PathBuf::from);

        fixture.desktop.upload_dropped(&files);

        assert_eq!(fixture.desktop.state.work, Work::Idle);
        assert!(
            fixture
                .desktop
                .state
                .notice
                .as_ref()
                .is_some_and(|notice| notice.failed)
        );
        assert!(fixture.jobs.try_recv().is_err());
    }
}
