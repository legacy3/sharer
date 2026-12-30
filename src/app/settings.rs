//! The settings draft: editing, validation, and conversion to a saved configuration.

use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use directories::BaseDirs;
use sharer::{
    config::{AppConfig, CaptureNameMode, CaptureNamingConfig, ProviderCredentials},
    presentation::COMPUTER,
    storage::{
        capture_directory_needs_default, capture_directory_or_default, default_capture_directory,
        ensure_capture_directory,
    },
    upload::{UploadTarget, UploaderKind, canonical_uploader_endpoint},
    validate_lifetime, validate_recording_fps, validate_recording_gib, validate_recording_seconds,
};

use super::{
    capture::{CAPTURE_OUTPUT_REQUIRED, retention_detail},
    desktop::{Desktop, Effect},
    launch::Opening,
    state::{
        NoticeArea, Page, RefusedFolder, SettingsSection, SettingsState, Status, StatusKind, Tone,
        Wizard, WizardStep,
    },
};

/// An unsaved draft holds nothing back, so this only says what applies meanwhile.
pub(crate) const DRAFT_DETAIL: &str = "Captures and uploads use the saved settings until you save.";
pub(super) const SAVED_DETAIL: &str = "The saved settings apply.";

/// A clean draft of `config`.
pub(super) fn settings_state(config: &AppConfig, revision: u64) -> SettingsState {
    SettingsState {
        draft: config.clone(),
        dirty: false,
        uploader_ready: upload_target(config).is_ok(),
        section: SettingsSection::default(),
        recording: None,
        recorded: None,
        recording_hint: String::new(),
        conflict: None,
        hotkeys: Status::default(),
        dead_shortcuts: BTreeMap::new(),
        refused_shortcuts: BTreeMap::new(),
        error: None,
        refused_folder: None,
        revision,
    }
}

/// Setup prefilled from `config`. A first launch always starts with local captures only.
pub(super) fn wizard_state(config: &AppConfig, reset: bool, revision: u64) -> Wizard {
    let first_launch = !reset && !config.behavior.onboarding_complete;
    let uploads = !first_launch && config.behavior.auto_upload_captures;
    let mut draft = config.clone();

    draft.behavior.auto_upload_captures = uploads;
    draft.behavior.save_captures |= first_launch;

    Wizard {
        visible: first_launch,
        reset,
        step: WizardStep::default(),
        error: String::new(),
        folder_error: String::new(),
        hint: "",
        picks_folder: false,
        provider: uploads.then_some(config.uploader_kind),
        draft,
        revision,
    }
}

impl Desktop {
    /// Change the draft and refresh everything that depends on it.
    pub(crate) fn edit_settings(&mut self, edit: impl FnOnce(&mut AppConfig)) {
        edit(&mut self.state.settings.draft);
        self.settings_edited();
    }

    /// The custom endpoint was typed.
    pub(crate) fn edit_custom_endpoint(&mut self, endpoint: String) {
        self.edit_settings(|draft| set_endpoint(draft, endpoint));
    }

    /// A header was typed.
    pub(crate) fn edit_custom_header(&mut self, edit: impl FnOnce(&mut AppConfig)) {
        self.edit_settings(|draft| set_header(draft, edit));
    }

    /// Change the setup draft.
    pub(crate) fn edit_wizard(&mut self, edit: impl FnOnce(&mut Wizard)) {
        let wizard = &mut self.state.wizard;

        edit(wizard);
        wizard.error.clear();
        wizard.folder_error.clear();
        wizard.hint = "";

        // Uploads stay off when a provider is chosen again, until the user turns them on.
        if wizard.provider.is_none() {
            wizard.draft.behavior.auto_upload_captures = false;
        }
    }

    pub(crate) fn edit_wizard_endpoint(&mut self, endpoint: String) {
        self.edit_wizard(|wizard| set_endpoint(&mut wizard.draft, endpoint));
    }

    pub(crate) fn edit_wizard_header(&mut self, edit: impl FnOnce(&mut AppConfig)) {
        self.edit_wizard(|wizard| set_header(&mut wizard.draft, edit));
    }

    pub(super) fn settings_edited(&mut self) {
        let settings = &mut self.state.settings;

        settings.dirty = normalized(&settings.draft) != normalized(&self.config);
        settings.error = None;
        // The owner of the combination may just have given it up.
        settings.conflict = None;

        // Results and errors stay readable; only settings messages follow the draft.
        match self.state.status.kind {
            StatusKind::SettingsApply | StatusKind::ChangesDiscarded if settings.dirty => self
                .tell(
                    Status::new(Tone::Neutral, "Unsaved settings", DRAFT_DETAIL)
                        .of_kind(StatusKind::UnsavedSettings),
                ),

            StatusKind::UnsavedSettings if !settings.dirty => {
                self.tell(Status::ready(SAVED_DETAIL).of_kind(StatusKind::SettingsApply));
            }

            _ => {}
        }
    }

    /// Replace the draft with the saved configuration.
    pub(super) fn reset_settings_draft(&mut self) {
        let settings = &mut self.state.settings;
        let revision = settings.revision.wrapping_add(1);
        let section = settings.section;
        let hotkeys = std::mem::take(&mut settings.hotkeys);
        let dead_shortcuts = std::mem::take(&mut settings.dead_shortcuts);

        *settings = settings_state(&self.config, revision);
        settings.section = section;
        settings.hotkeys = hotkeys;
        settings.dead_shortcuts = dead_shortcuts;
        self.state.wizard = wizard_state(
            &self.config,
            false,
            self.state.wizard.revision.wrapping_add(1),
        );
    }

    /// What the application is ready for before anything was captured.
    ///
    /// Shows the settings of the uploader if captures need them first.
    pub(super) fn initial_status(&mut self) -> Status {
        let behavior = &self.config.behavior;

        if !behavior.onboarding_complete {
            Status::new(
                Tone::Neutral,
                "Welcome to ShareR",
                "Choose where captures go. You can change this later.",
            )
        } else if !behavior.auto_upload_captures {
            Status::ready(format!("Captures stay on this {COMPUTER}."))
        } else if self.config.upload_target().validate().is_err() {
            self.state.page = Page::Settings;
            self.state.settings.section = SettingsSection::Upload;

            Status::setup_required()
        } else {
            let mut detail =
                retention_detail(&self.config.upload_target(), self.config.lifetime_seconds);

            super::state::append_sentence(
                &mut detail,
                if behavior.copy_link_after_upload {
                    "Links are copied automatically."
                } else {
                    "You can copy the link when an upload finishes."
                },
            );

            Status::ready(detail)
        }
    }

    pub(crate) fn choose_capture_folder(&mut self) {
        self.state.wizard.picks_folder = false;
        self.request(Effect::PickCaptureFolder(PathBuf::from(
            &self.state.settings.draft.capture_directory,
        )));
    }

    /// The desktop could not even ask for a folder.
    pub(crate) fn no_folder_dialog(&mut self) {
        let is_setup =
            self.state.wizard.visible && std::mem::take(&mut self.state.wizard.picks_folder);

        self.notify(
            NoticeArea::Application,
            if is_setup {
                "No folder dialog is available. You can type another folder in the settings later."
            } else {
                "No folder dialog is available. Install xdg-desktop-portal, or type the folder."
            },
            true,
        );
    }

    /// Draft the chosen folder. The last one stays if the settings would turn it into another one.
    pub(crate) fn capture_folder_chosen(&mut self, path: &Path) {
        let is_setup =
            self.state.wizard.visible && std::mem::take(&mut self.state.wizard.picks_folder);
        let refused = match path.to_str() {
            None => "its path is not valid Unicode",

            Some(path) if path != path.trim() => "its path ends with a space",

            Some(path) => {
                let path = path.to_owned();

                if is_setup {
                    self.edit_wizard(|wizard| wizard.draft.capture_directory = path);
                } else {
                    self.edit_settings(|draft| draft.capture_directory = path);
                }

                return;
            }
        };

        self.notify(
            NoticeArea::Application,
            format!("This folder cannot be used: {refused}"),
            true,
        );
    }

    /// Open folder that the draft names, creating it when necessary.
    pub(crate) fn open_capture_folder(&mut self) {
        let folder = self.state.settings.draft.capture_directory.clone();

        self.open_folder(&folder, false);
    }

    /// Open folder of the settings, whose rights or free space can be the obstacle.
    pub(crate) fn open_settings_folder(&mut self) {
        let folder = self.storage.directory().to_string_lossy().into_owned();

        self.open_folder(&folder, false);
    }

    /// Open folder that captures are saved in, whatever the draft says.
    ///
    /// Only a failure of this action is worth a window, not an older one.
    pub(super) fn open_saved_capture_folder(&mut self) {
        let folder = self.config.capture_directory.clone();

        self.open_folder(&folder, true);
    }

    fn open_folder(&mut self, folder: &str, from_tray: bool) {
        let folder = folder.to_owned();

        self.ask_drive(NoticeArea::Application, move || {
            let directory = capture_directory_or_default(&folder).and_then(|directory| {
                ensure_capture_directory(&directory)?;

                Ok(directory)
            });

            move |desktop: &mut Self| match directory {
                Ok(directory) => desktop.open_outside(directory, Opening::Folder { from_tray }),
                Err(error) => desktop.folder_not_opened(format!("{error:#}"), from_tray),
            }
        });
    }
}

/// Header credentials never follow the address to another server.
fn set_endpoint(draft: &mut AppConfig, address: String) {
    draft.uploader_url = address;
    let endpoint = canonical_uploader_endpoint(&draft.uploader_url).ok();

    if endpoint.is_none() || endpoint != draft.upload_header_endpoint {
        draft.upload_header_name.clear();
        draft.upload_header_value.clear();
        draft.upload_header_endpoint = Some(String::new());
    }
}

/// Typing a header authorizes it for the address next to it.
fn set_header(draft: &mut AppConfig, edit: impl FnOnce(&mut AppConfig)) {
    edit(draft);
    draft.upload_header_endpoint =
        Some(canonical_uploader_endpoint(&draft.uploader_url).unwrap_or_default());
}

/// The draft as it would be stored, without checking whether it is valid.
fn normalized(config: &AppConfig) -> AppConfig {
    let mut next = config.clone();

    for value in [
        &mut next.uploader_url,
        &mut next.uploader_credentials.imgur,
        &mut next.uploader_credentials.vgy,
        &mut next.uploader_credentials.sul,
        &mut next.uploader_credentials.pixeldrain,
        &mut next.upload_header_name,
        &mut next.capture_directory,
        &mut next.capture_naming.custom_name,
        &mut next.shortcuts.region,
        &mut next.shortcuts.recording,
        &mut next.shortcuts.screen,
        &mut next.shortcuts.clipboard,
    ] {
        let trimmed = value.trim();

        if trimmed.len() != value.len() {
            *value = trimmed.to_owned();
        }
    }

    next.forget_unused_endpoint();
    // These are remembered on their own and are not part of the draft.
    next.settings_mode = sharer::config::SettingsMode::default();
    next.history_view = sharer::config::HistoryView::default();
    next.privacy.private_capture_names = false;

    next
}

/// Validate the draft and return what will be saved.
pub(super) fn validated(draft: &AppConfig, saved: &AppConfig) -> Result<AppConfig> {
    let mut next = normalized(draft);

    next.settings_mode = draft.settings_mode;
    next.history_view = draft.history_view;
    validate_lifetime(next.lifetime_seconds)?;
    crate::hotkeys::validate_shortcuts(&next.shortcuts)?;
    next.capture_naming = naming(&next)?;
    next.capture_directory = capture_directory_or_default(&next.capture_directory)?
        .to_string_lossy()
        .into_owned();
    anyhow::ensure!(
        next.behavior.save_captures || next.behavior.auto_upload_captures,
        CAPTURE_OUTPUT_REQUIRED
    );

    // An incomplete host can be completed later, but half a header would look like a saved key.
    if !keeps_header(draft, saved) {
        ensure_whole_header(&next)?;
    }

    if next.behavior.auto_upload_captures {
        upload_target(&next)?;
    }

    validate_recording_fps(next.recording_fps)?;
    validate_recording_seconds(next.recording_max_seconds)?;
    validate_recording_gib(next.recording_max_gib)?;

    Ok(next)
}

/// Why captures cannot be kept in the drafted folder. It is created to find out.
///
/// A folder that is saved already is not tried again.
/// Its drive may be away for a while, and that is no reason to refuse other settings.
pub(super) fn refused_folder(draft: &AppConfig, saved: &AppConfig) -> Option<RefusedFolder> {
    let folder = draft.capture_directory.trim();
    let is_known = saved.behavior.save_captures && folder == saved.capture_directory.trim();

    if !draft.behavior.save_captures || is_known {
        return None;
    }

    let reason = if capture_directory_needs_default(folder) {
        // Nothing was chosen before either, so the usual folder is taken.
        if folder == saved.capture_directory.trim() {
            return None;
        }

        "enter a full path, or choose a folder"
    } else {
        obstacle_to_captures(Path::new(folder))?
    };

    Some(RefusedFolder {
        path: draft.capture_directory.clone(),
        reason: reason.to_owned(),
    })
}

/// Write a file that nobody sees, because rights alone do not tell whether it works.
fn obstacle_to_captures(folder: &Path) -> Option<&'static str> {
    let error = ensure_capture_directory(folder)
        .and_then(|()| tempfile::tempfile_in(folder).context("failed to write a file"))
        .err()?;

    Some(obstacle(&error, folder).unwrap_or("this folder cannot be used"))
}

/// Why nothing could be written to `folder`, if that has a common reason.
///
/// Whoever may not create a folder on a missing drive has no use for the refusal itself.
pub(super) fn obstacle(error: &anyhow::Error, folder: &Path) -> Option<&'static str> {
    let kind = io_kind(error)?;
    let is_refused = matches!(
        kind,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem | ErrorKind::NotFound
    );

    if is_refused && let Some(missing) = first_missing(folder) {
        return Some(if is_place_of_drive(missing) {
            "the drive is not there"
        } else if kind == ErrorKind::NotFound {
            "this folder cannot be created"
        } else {
            "the folder is not there, and ShareR is not allowed to create it"
        });
    }

    Some(match kind {
        ErrorKind::PermissionDenied => "ShareR is not allowed to write to this folder",
        ErrorKind::ReadOnlyFilesystem => "the drive is read-only",
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the drive is full",
        ErrorKind::NotADirectory | ErrorKind::AlreadyExists => "this path leads to a file",
        ErrorKind::NotFound => "this folder cannot be created",
        _ => return None,
    })
}

/// The uppermost part of a path that does not exist.
fn first_missing(folder: &Path) -> Option<&Path> {
    folder
        .ancestors()
        .take_while(|part| {
            !part.as_os_str().is_empty() && part.try_exists().is_ok_and(|exists| !exists)
        })
        .last()
}

/// Whether a drive or a share appears at this path when it is connected.
fn is_place_of_drive(path: &Path) -> bool {
    // On Windows a drive is where its own path begins.
    let Some(parent) = path.parent() else {
        return true;
    };
    let is_users = |place: &Path| {
        // Desktops on Linux put a folder with the name of the user in between.
        place.parent() == Some(Path::new("/run/media"))
            || place.parent() == Some(Path::new("/media"))
                && BaseDirs::new()
                    .is_some_and(|user| user.home_dir().file_name() == place.file_name())
    };

    path == Path::new("/run/media")
        || is_users(parent)
        || ["/media", "/run/media", "/mnt", "/Volumes"]
            .iter()
            .any(|place| parent == Path::new(place))
}

/// What the system answered, if the error comes from there.
pub(super) fn io_kind(error: &anyhow::Error) -> Option<ErrorKind> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<std::io::Error>())
        .map(std::io::Error::kind)
}

/// Whether the draft leaves the header as it is saved.
///
/// Then even one half of it is no reason to refuse other settings, because uploads work with it.
pub(crate) fn keeps_header(draft: &AppConfig, saved: &AppConfig) -> bool {
    draft.uploader_kind == saved.uploader_kind
        && draft.upload_header_name.trim() == saved.upload_header_name.trim()
        && draft.upload_header_value == saved.upload_header_value
}

/// Refuse one half of a header.
///
/// The core sends a header without a value, because a server may ask for nothing else.
/// Here it is a key that was typed as the name, or one that was forgotten.
fn ensure_whole_header(config: &AppConfig) -> Result<()> {
    let has_name = !config.upload_header_name.trim().is_empty();
    let has_value = !config.upload_header_value.trim().is_empty();

    anyhow::ensure!(
        config.uploader_kind != UploaderKind::Custom || has_name == has_value,
        "Enter both the name and the value of the header."
    );

    Ok(())
}

/// The uploader that `config` describes, if it is complete.
pub(super) fn upload_target(config: &AppConfig) -> Result<UploadTarget> {
    let target = UploadTarget {
        kind: config.uploader_kind,
        litterbox_retention: config.litterbox_retention,
        custom_url: config.uploader_url.trim().to_owned(),
        credential: config
            .uploader_credentials
            .for_provider(config.uploader_kind)
            .trim()
            .to_owned(),
        header_name: config.upload_header_name.trim().to_owned(),
        header_value: config.upload_header_value.clone(),
        header_endpoint: config.upload_header_endpoint.clone().unwrap_or_default(),
    };

    target.validate()?;

    Ok(target)
}

pub(super) fn naming(config: &AppConfig) -> Result<CaptureNamingConfig> {
    let custom_name = config.capture_naming.custom_name.trim().to_owned();

    anyhow::ensure!(
        config.capture_naming.mode != CaptureNameMode::Custom || !custom_name.is_empty(),
        "Enter a name for new captures."
    );

    Ok(CaptureNamingConfig {
        mode: config.capture_naming.mode,
        custom_name,
        send_window_title: config.capture_naming.send_window_title,
    })
}

/// Where local copies go, or `None` when they are turned off.
pub(super) fn configured_capture_directory(config: &AppConfig) -> Result<Option<PathBuf>> {
    config
        .behavior
        .save_captures
        .then(|| capture_directory_or_default(&config.capture_directory))
        .transpose()
}

pub(super) fn ensure_default_capture_directory(config: &mut AppConfig) -> Result<()> {
    if capture_directory_needs_default(&config.capture_directory) {
        config.capture_directory = default_capture_directory()?.to_string_lossy().into_owned();
    }

    Ok(())
}

/// Default preferences that keep every connection and the capture folder.
///
/// The view of the history belongs to its page, which nobody means here.
pub(super) fn reset_preferences(config: &AppConfig) -> AppConfig {
    AppConfig {
        uploader_kind: config.uploader_kind,
        uploader_url: config.uploader_url.clone(),
        uploader_credentials: config.uploader_credentials.clone(),
        upload_header_name: config.upload_header_name.clone(),
        upload_header_value: config.upload_header_value.clone(),
        upload_header_endpoint: config.upload_header_endpoint.clone(),
        capture_directory: config.capture_directory.clone(),
        history_view: config.history_view,
        ..AppConfig::default()
    }
}

/// The configuration that finishing the setup would save.
pub(super) fn wizard_config(wizard: &Wizard, saved: &AppConfig) -> Result<AppConfig> {
    let draft = &wizard.draft;
    let mut next = if wizard.reset {
        reset_preferences(saved)
    } else {
        saved.clone()
    };

    if let Some(provider) = wizard.provider {
        next.uploader_kind = provider;
        apply_provider(&mut next, provider, draft)?;
    }

    let uploads = wizard.provider.is_some() && draft.behavior.auto_upload_captures;

    next.behavior.auto_upload_captures = uploads;
    next.behavior.save_captures = draft.behavior.save_captures || !uploads;
    next.behavior.completion_sound = draft.behavior.completion_sound;
    next.behavior.start_at_login = draft.behavior.start_at_login;
    next.behavior.onboarding_complete = true;
    draft
        .capture_directory
        .clone_into(&mut next.capture_directory);
    ensure_default_capture_directory(&mut next)?;

    if wizard.provider.is_some() {
        // As in the settings, half a header is no obstacle if it is saved for this address.
        let is_saved = next.upload_header_endpoint == saved.upload_header_endpoint
            && keeps_header(&next, saved);

        if !is_saved {
            ensure_whole_header(&next)?;
        }

        next.upload_target().validate()?;
    }

    Ok(next)
}

/// Take over only what belongs to the chosen provider.
fn apply_provider(next: &mut AppConfig, provider: UploaderKind, draft: &AppConfig) -> Result<()> {
    let ProviderCredentials {
        imgur,
        pixeldrain,
        sul,
        ..
    } = &draft.uploader_credentials;

    match provider {
        UploaderKind::Custom => {
            draft.uploader_url.trim().clone_into(&mut next.uploader_url);
            draft
                .upload_header_name
                .trim()
                .clone_into(&mut next.upload_header_name);
            draft
                .upload_header_value
                .clone_into(&mut next.upload_header_value);
            next.upload_header_endpoint =
                Some(draft.upload_header_endpoint.clone().unwrap_or_default());
            validate_lifetime(draft.lifetime_seconds)?;
            next.lifetime_seconds = draft.lifetime_seconds;
        }

        UploaderKind::Litterbox => next.litterbox_retention = draft.litterbox_retention,

        UploaderKind::Imgur => imgur
            .trim()
            .clone_into(&mut next.uploader_credentials.imgur),

        UploaderKind::Pixeldrain => pixeldrain
            .trim()
            .clone_into(&mut next.uploader_credentials.pixeldrain),

        UploaderKind::Sul => sul.trim().clone_into(&mut next.uploader_credentials.sul),

        UploaderKind::ImgFish
        | UploaderKind::Uguu
        | UploaderKind::Catbox
        | UploaderKind::Vgy
        | UploaderKind::TransferSh => {}
    }

    Ok(())
}
