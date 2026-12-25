//! What keeps the draft from being saved, and what follows from it.

use gpui_kit::SharedString;
use sharer::{
    config::{AppConfig, CaptureNameMode, CaptureResolution, RecordingFormat},
    storage::capture_directory_needs_default,
    upload::UploaderKind,
};

use crate::{
    app::{settings::keeps_header, state::SettingsState},
    ui::{
        changes::Setting,
        hosts::Connection,
        words::{self, COMPUTER},
    },
};

/// What has to be corrected before the draft can be saved, and where.
pub(super) fn problem(draft: &AppConfig, saved: &AppConfig) -> Option<(Setting, SharedString)> {
    let naming = &draft.capture_naming;

    if !draft.behavior.save_captures && !draft.behavior.auto_upload_captures {
        let words = format!("Choose where captures go: this {COMPUTER}, a public link, or both");

        return Some((Setting::SaveCaptures, words.into()));
    }

    if let Some(words) = mistake_in_folder(draft, saved) {
        return Some((Setting::Folder, words));
    }

    if naming.mode == CaptureNameMode::Custom && naming.custom_name.trim().is_empty() {
        return Some((Setting::CustomName, "Enter a name for new captures".into()));
    }

    let connection = Connection::of(draft);
    let half = connection.half_header();
    let is_saved = keeps_header(draft, saved);
    // Without automatic uploads an incomplete host can be saved and completed later.
    let problem = if draft.behavior.auto_upload_captures {
        connection.problem()
    } else {
        half.clone()
    };

    problem
        .filter(|problem| !is_saved || half.as_ref() != Some(problem))
        .map(|problem| {
            let setting = problem.field.map_or(Setting::Host, Setting::Connection);

            (setting, problem.words)
        })
}

/// What is wrong with a setting, in a narrow window. The setting itself has the whole sentence.
pub(super) fn brief(setting: Setting, draft: &AppConfig) -> SharedString {
    match setting {
        Setting::SaveCaptures => "Choose where captures go".into(),

        Setting::Folder => "Folder cannot be used".into(),

        Setting::CustomName => "File name missing".into(),

        Setting::Connection(field) if Connection::of(draft).has(field) => {
            format!("{} not valid", field.label()).into()
        }

        Setting::Connection(field) => format!("{} missing", field.label()).into(),

        _ => "Check the host".into(),
    }
}

/// A drafted folder that cannot be one, whatever is on the disk.
///
/// The controller takes the usual folder when none was ever chosen, so that is no mistake.
pub(super) fn mistake_in_folder(draft: &AppConfig, saved: &AppConfig) -> Option<SharedString> {
    let is_wrong = draft.behavior.save_captures
        && Setting::Folder.is_changed(draft, saved)
        && capture_directory_needs_default(&draft.capture_directory);

    is_wrong.then(|| "Enter a full path, or choose a folder".into())
}

/// Why the drafted folder could not be used when somebody tried to save it.
///
/// Saving can be tried again, because the obstacle may be gone by now.
pub(super) fn refused_folder(settings: &SettingsState) -> Option<SharedString> {
    let refused = settings.refused_folder.as_ref()?;
    let is_current =
        settings.draft.behavior.save_captures && refused.path == settings.draft.capture_directory;

    is_current.then(|| words::headline(&refused.reason))
}

/// Whether recordings cannot be uploaded to the drafted host.
pub(super) const fn host_refuses_recordings(draft: &AppConfig) -> bool {
    matches!(draft.uploader_kind, UploaderKind::Imgur)
}

pub(super) const fn needs_ffmpeg(draft: &AppConfig) -> bool {
    matches!(draft.recording_format, RecordingFormat::Mp4)
}

pub(super) const fn is_resized(draft: &AppConfig) -> bool {
    matches!(
        draft.behavior.capture_resolution,
        CaptureResolution::Logical
    )
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use super::*;
    use crate::{
        app::{desktop::Desktop, shell::testing::LoneDesktop},
        ui::hosts::HostField,
    };

    #[test]
    fn a_problem_names_the_setting_that_solves_it() {
        let mut lone = LoneDesktop::new();
        let desktop = lone.desktop();
        let place = |desktop: &Desktop| {
            problem(&desktop.state.settings.draft, desktop.config()).map(|(setting, _)| setting)
        };

        assert_eq!(place(desktop), None);

        desktop.edit_settings(|draft| draft.uploader_kind = UploaderKind::Imgur);
        assert_eq!(place(desktop), None, "nothing is uploaded by itself");

        desktop.edit_settings(|draft| draft.behavior.auto_upload_captures = true);
        assert_eq!(
            place(desktop),
            Some(Setting::Connection(HostField::ImgurKey))
        );

        desktop.edit_settings(|draft| {
            draft.behavior.auto_upload_captures = false;
            draft.uploader_kind = UploaderKind::Custom;
            draft.upload_header_name = "abc123".to_owned();
        });
        assert_eq!(
            place(desktop),
            Some(Setting::Connection(HostField::HeaderValue)),
            "a key that was typed as the name does not look saved"
        );

        desktop.edit_settings(|draft| draft.capture_naming.mode = CaptureNameMode::Custom);
        assert_eq!(place(desktop), Some(Setting::CustomName));

        desktop.edit_settings(|draft| draft.capture_directory = "captures".to_owned());
        assert_eq!(place(desktop), Some(Setting::Folder));

        desktop.edit_settings(|draft| {
            draft.behavior.auto_upload_captures = false;
            draft.behavior.save_captures = false;
        });
        assert_eq!(place(desktop), Some(Setting::SaveCaptures));
    }

    #[test]
    fn a_problem_fits_into_the_bar_of_the_smallest_window() {
        let empty = AppConfig::default();
        let wrong = AppConfig {
            uploader_url: "uploads.example".to_owned(),
            upload_header_name: "X Key".to_owned(),
            upload_header_value: "\n".to_owned(),
            ..AppConfig::default()
        };
        let settings = [
            Setting::SaveCaptures,
            Setting::Folder,
            Setting::CustomName,
            Setting::Host,
        ]
        .into_iter()
        .chain(HostField::ALL.map(Setting::Connection));

        for setting in settings {
            for draft in [&empty, &wrong] {
                let words = brief(setting, draft);

                assert!(words::lines(&words, 20) <= 2, "{words}");
            }
        }

        let address = Setting::Connection(HostField::Address);

        assert_eq!(brief(address, &empty), "Server address missing");
        assert_eq!(brief(address, &wrong), "Server address not valid");
    }
}
