//! Persistent desktop preferences.

use std::{error::Error, fmt};

use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    DEFAULT_RECORDING_GIB, DEFAULT_RECORDING_SECONDS, MAX_RECORDING_GIB,
    storage::Storage,
    upload::{LitterboxRetention, UploadTarget, UploaderKind, canonical_uploader_endpoint},
    validate_lifetime, validate_recording_fps, validate_recording_gib, validate_recording_seconds,
};

const DEFAULT_LIFETIME_SECONDS: u32 = 24 * 60 * 60;
const DEFAULT_RECORDING_FPS: u32 = 30;
const CONFIG_KEY: &str = "application";
/// Settings that could not be read, for somebody who wants to rescue them by hand.
const DAMAGED_CONFIG_KEY: &str = "application-damaged";
/// The own server of the user. A header is meant for one address, so these change together.
const SERVER: [&str; 4] = [
    "uploader_url",
    "upload_header_name",
    "upload_header_value",
    "upload_header_endpoint",
];

/// User preferences stored in the platform configuration directory.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct AppConfig {
    /// Settings disclosure level; changing it never changes capture or upload behavior.
    #[serde(deserialize_with = "known_or_default")]
    pub settings_mode: SettingsMode,
    /// Colors of the desktop interface.
    #[serde(deserialize_with = "known_or_default")]
    pub appearance: Appearance,
    /// How the history shows its records. It is remembered on its own, like the settings mode.
    #[serde(deserialize_with = "known_or_default")]
    pub history_view: HistoryView,
    #[serde(default)]
    pub uploader_kind: UploaderKind,
    pub uploader_url: String,
    pub uploader_credentials: ProviderCredentials,
    pub upload_header_name: String,
    pub upload_header_value: String,
    /// Authorized destination; absent only in configurations predating endpoint binding.
    #[serde(default)]
    pub upload_header_endpoint: Option<String>,
    /// Requested custom-uploader lifetime; zero leaves retention to the server.
    pub lifetime_seconds: u32,
    /// Litterbox retention is separate from the custom-server lifetime.
    pub litterbox_retention: LitterboxRetention,
    pub recording_fps: u32,
    pub recording_max_seconds: u32,
    pub recording_max_gib: u32,
    #[serde(deserialize_with = "known_or_default")]
    pub recording_format: RecordingFormat,
    pub capture_directory: String,
    pub capture_naming: CaptureNamingConfig,
    pub shortcuts: ShortcutConfig,
    #[serde(flatten)]
    pub behavior: BehaviorConfig,
    #[serde(flatten)]
    pub privacy: PrivacyConfig,
}

/// Amount of configuration detail shown in the desktop settings view.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsMode {
    #[default]
    Simple,
    Advanced,
}

/// Colors of the desktop interface.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// Follow the operating system, also while the application is running.
    #[default]
    System,
    Light,
    Dark,
}

/// How the history shows its records.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryView {
    /// One row for each record, with its name and its facts.
    #[default]
    List,
    /// The pictures next to each other, with little text.
    Pictures,
}

/// Output format for region recordings.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingFormat {
    #[default]
    Webp,
    Mp4,
}

/// Boolean desktop behavior kept together without changing the on-disk keys.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent persisted checkboxes are clearer as named boolean preferences"
)]
pub struct BehaviorConfig {
    pub save_captures: bool,
    #[serde(default)]
    pub auto_upload_captures: bool,
    pub force_sdr_captures: bool,
    #[serde(deserialize_with = "known_or_default")]
    pub capture_resolution: CaptureResolution,
    #[serde(alias = "downscale_filter", deserialize_with = "known_or_default")]
    pub resize_quality: ResizeQuality,
    pub minimize_to_tray: bool,
    pub start_at_login: bool,
    pub completion_sound: bool,
    pub copy_link_after_upload: bool,
    pub copy_image_after_capture: bool,
    /// Whether a recording shows the mouse pointer.
    pub record_pointer: bool,
    /// Tell on the desktop what became of a capture while the window is away.
    pub show_notifications: bool,
    pub onboarding_complete: bool,
    #[serde(deserialize_with = "known_or_default")]
    pub tray_click_action: TrayClickAction,
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            save_captures: true,
            auto_upload_captures: true,
            force_sdr_captures: false,
            capture_resolution: CaptureResolution::Native,
            resize_quality: ResizeQuality::Fast,
            minimize_to_tray: true,
            start_at_login: false,
            completion_sound: true,
            copy_link_after_upload: true,
            copy_image_after_capture: true,
            record_pointer: true,
            show_notifications: true,
            onboarding_complete: false,
            tray_click_action: TrayClickAction::Region,
        }
    }
}

/// Action invoked by a single left click on the tray icon.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayClickAction {
    #[default]
    Region,
    Show,
    Screenshot,
    Recording,
    Clipboard,
    None,
}

/// User-facing resize quality used when a Retina region is reduced to logical size.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeQuality {
    /// Fast linear reduction.
    #[serde(alias = "triangle")]
    #[default]
    Fast,
    /// Cubic reduction balancing sharpness and ringing.
    #[serde(alias = "catmull_rom")]
    Balanced,
    /// Sharp sinc-based reduction suited to text and interface captures.
    #[serde(alias = "lanczos3")]
    Sharp,
}

/// Pixel density used for generated screenshots and recordings.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureResolution {
    /// Keep every physical display pixel, including Retina scaling.
    #[default]
    Native,
    /// Match macOS logical point dimensions for smaller output.
    Logical,
}

/// Privacy controls for image metadata and network routing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent persisted checkboxes are clearer as named boolean preferences"
)]
pub struct PrivacyConfig {
    /// Require a local SOCKS5 proxy; the serialized name is retained for compatibility.
    pub require_tor: bool,
    /// Retained only to migrate the original private-name checkbox.
    #[serde(alias = "strip_capture_metadata")]
    pub private_capture_names: bool,
    /// Remove identifying image metadata; the serialized name is retained for compatibility.
    pub remove_exif: bool,
    /// Ask GitHub for the latest version when the desktop application starts.
    pub check_for_updates: bool,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            require_tor: false,
            private_capture_names: false,
            remove_exif: false,
            check_for_updates: true,
        }
    }
}

/// Credentials isolated by provider so switching uploaders cannot reuse another service's secret.
#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ProviderCredentials {
    pub imgur: String,
    pub pixeldrain: String,
    pub vgy: String,
    pub sul: String,
}

impl ProviderCredentials {
    /// Return the credential belonging to an uploader.
    #[must_use]
    pub fn for_provider(&self, kind: UploaderKind) -> &str {
        match kind {
            UploaderKind::Imgur => &self.imgur,
            UploaderKind::Pixeldrain => &self.pixeldrain,
            UploaderKind::Vgy => &self.vgy,
            UploaderKind::Sul => &self.sul,
            UploaderKind::Custom
            | UploaderKind::ImgFish
            | UploaderKind::Uguu
            | UploaderKind::Catbox
            | UploaderKind::Litterbox
            | UploaderKind::TransferSh => "",
        }
    }

    /// Replace only the credential belonging to an uploader.
    pub fn set_for_provider(&mut self, kind: UploaderKind, credential: String) {
        match kind {
            UploaderKind::Imgur => self.imgur = credential,
            UploaderKind::Pixeldrain => self.pixeldrain = credential,
            UploaderKind::Vgy => self.vgy = credential,
            UploaderKind::Sul => self.sul = credential,
            UploaderKind::Custom
            | UploaderKind::ImgFish
            | UploaderKind::Uguu
            | UploaderKind::Catbox
            | UploaderKind::Litterbox
            | UploaderKind::TransferSh => {}
        }
    }
}

impl fmt::Debug for ProviderCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderCredentials")
            .field("imgur_configured", &!self.imgur.is_empty())
            .field("pixeldrain_configured", &!self.pixeldrain.is_empty())
            .field("vgy_configured", &!self.vgy.is_empty())
            .field("sul_configured", &!self.sul.is_empty())
            .finish()
    }
}

/// Naming preferences applied only to generated captures.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CaptureNamingConfig {
    pub mode: CaptureNameMode,
    pub custom_name: String,
    /// Whether hosts get names with the title of a window, or neutral ones.
    pub send_window_title: bool,
}

impl CaptureNamingConfig {
    /// Whether captures are named after a window that hosts must not know.
    #[must_use]
    pub fn hides_window_title(&self) -> bool {
        self.mode == CaptureNameMode::ActiveWindow && !self.send_window_title
    }
}

/// Strategy used to name generated captures.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureNameMode {
    #[default]
    ActiveWindow,
    Random,
    Friendly,
    Custom,
}

impl Default for CaptureNamingConfig {
    fn default() -> Self {
        Self {
            mode: CaptureNameMode::ActiveWindow,
            custom_name: String::new(),
            send_window_title: false,
        }
    }
}

/// User-editable global shortcut strings understood by `global-hotkey`.
/// An empty string disables the corresponding action's shortcut.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ShortcutConfig {
    pub region: String,
    pub recording: String,
    pub screen: String,
    pub clipboard: String,
}

impl ShortcutConfig {
    /// Keyboards of Apple have no key for a screenshot.
    ///
    /// macOS takes its own ones with Cmd+Shift and 3 to 6, so the numbers around them are free.
    fn for_keyboard(has_print_screen: bool) -> Self {
        let [region, recording, screen] = if has_print_screen {
            [
                "control+PrintScreen",
                "control+shift+PrintScreen",
                "PrintScreen",
            ]
        } else {
            ["super+shift+2", "super+shift+7", "super+shift+1"]
        };

        Self {
            region: region.to_owned(),
            recording: recording.to_owned(),
            screen: screen.to_owned(),
            clipboard: String::new(),
        }
    }
}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self::for_keyboard(!cfg!(target_os = "macos"))
    }
}

impl AppConfig {
    /// Load saved settings through injected storage, using defaults when absent.
    ///
    /// # Errors
    ///
    /// Returns an error when saved settings cannot be read or decoded.
    pub fn load(storage: &impl Storage) -> Result<Self> {
        let Some(contents) = storage
            .read(CONFIG_KEY)
            .context("failed to read configuration")?
        else {
            return Ok(Self::default());
        };

        Self::decoded(&contents)
    }

    /// Persist settings through the configured storage.
    ///
    /// # Errors
    ///
    /// Returns an error when the configuration cannot be encoded or committed.
    pub fn save(&self, storage: &impl Storage) -> Result<()> {
        self.validate()?;
        self.write_preferences(storage)
    }

    /// Change the settings as they are stored now, or the defaults, and return the result.
    ///
    /// No other process can save its own settings in between, so none of them get lost.
    ///
    /// # Errors
    ///
    /// Returns an error when `change` fails, or when its result is not valid or not committed.
    pub fn update(
        storage: &impl Storage,
        change: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Self> {
        let mut config = Self::default();

        storage.update(CONFIG_KEY, |stored| {
            if let Some(stored) = stored {
                config = Self::decoded(&stored)?;
            }

            change(&mut config)?;
            config.validate()?;
            config.encoded()
        })?;

        Ok(config)
    }

    /// Persist what is different from `known`, and keep everything else as it is stored now.
    ///
    /// Another process may have changed the settings since `known` was loaded.
    /// `ShareR --init` does that: its host and its key stay, and the next start finds them.
    /// Another host gives way to the one in `self` only if that is a new choice.
    /// It is one as well if every capture is uploaded there from now on.
    /// A newer key for the same host stays.
    ///
    /// # Errors
    ///
    /// Returns an error when the configuration is not valid, or when it cannot be committed.
    pub fn save_changes(&self, known: &Self, storage: &impl Storage) -> Result<()> {
        self.validate()?;
        self.write_changes(known, storage)
    }

    /// Persist presentation mode on the saved configuration without validating operational fields.
    ///
    /// This allows settings disclosure to change while an existing uploader still needs setup.
    /// Call this on saved preferences, never on a form containing unsaved operational changes.
    ///
    /// # Errors
    ///
    /// Returns an error without changing the mode when storage cannot be encoded or committed.
    pub fn save_settings_mode(&mut self, storage: &impl Storage, mode: SettingsMode) -> Result<()> {
        let mut next = self.clone();

        next.settings_mode = mode;
        next.write_changes(self, storage)?;
        self.settings_mode = mode;
        Ok(())
    }

    /// Persist how the history is shown, in the same way as [`Self::save_settings_mode`].
    ///
    /// # Errors
    ///
    /// Returns an error without changing the view when storage cannot be encoded or committed.
    pub fn save_history_view(&mut self, storage: &impl Storage, view: HistoryView) -> Result<()> {
        let mut next = self.clone();

        next.history_view = view;
        next.write_changes(self, storage)?;
        self.history_view = view;
        Ok(())
    }

    /// Build the owned upload target sent to background workers.
    #[must_use]
    pub fn upload_target(&self) -> UploadTarget {
        self.upload_target_for(self.uploader_kind)
    }

    /// Build an owned target for a specific provider without crossing credential boundaries.
    #[must_use]
    pub fn upload_target_for(&self, kind: UploaderKind) -> UploadTarget {
        UploadTarget {
            kind,
            litterbox_retention: self.litterbox_retention,
            custom_url: self.uploader_url.clone(),
            credential: self.uploader_credentials.for_provider(kind).to_owned(),
            header_name: self.upload_header_name.clone(),
            header_value: self.upload_header_value.clone(),
            header_endpoint: self.upload_header_endpoint.clone().unwrap_or_default(),
        }
    }

    /// Forget the address of a header that is not there.
    ///
    /// Older versions stored one, and a header that was typed and removed again leaves one.
    pub fn forget_unused_endpoint(&mut self) {
        let has_header =
            !self.upload_header_name.is_empty() || !self.upload_header_value.is_empty();
        let endpoint = self.upload_header_endpoint.take().filter(|_| has_header);

        self.upload_header_endpoint = Some(endpoint.unwrap_or_default());
    }

    /// Read stored settings, and bring those of an older version up to date.
    fn decoded(contents: &[u8]) -> Result<Self> {
        let stored = serde_json::from_slice::<Value>(contents).unwrap_or_default();
        let mut config =
            serde_json::from_slice::<Self>(contents).context("failed to decode configuration")?;

        // Configurations written before first-run setup existed belong to users
        // who already chose their settings; do not show the wizard to them.
        if stored.get("onboarding_complete").is_none() {
            config.behavior.onboarding_complete = true;
        } else if stored.get("settings_mode").is_none()
            && stored["capture_directory"] == ""
            && config.behavior.auto_upload_captures
        {
            // `ShareR --init` of version 0.1.3 finished the setup with uploads of every capture,
            // and asked nobody. The desktop app of that version always stored a folder, and
            // newer versions store the settings mode, so without both the setup is still open.
            config.behavior.onboarding_complete = false;
        }

        // Nobody can choose that captures are neither saved nor uploaded. It is left of version
        // 0.1.0 if that saved none, because it uploaded all of them, and had no setting for that.
        // Two processes can store it together as well. Only the setup may ask about uploads again.
        if !config.behavior.save_captures && !config.behavior.auto_upload_captures {
            config.behavior.save_captures = true;
            config.behavior.onboarding_complete = false;
        }

        if config.upload_header_endpoint.is_none() {
            config.upload_header_endpoint =
                Some(canonical_uploader_endpoint(&config.uploader_url).unwrap_or_default());
        }

        if validate_lifetime(config.lifetime_seconds).is_err() {
            config.lifetime_seconds = DEFAULT_LIFETIME_SECONDS;
        }

        if validate_recording_fps(config.recording_fps).is_err() {
            config.recording_fps = DEFAULT_RECORDING_FPS;
        }

        if validate_recording_seconds(config.recording_max_seconds).is_err() {
            config.recording_max_seconds = DEFAULT_RECORDING_SECONDS;
        }

        if config.recording_max_gib > MAX_RECORDING_GIB {
            config.recording_max_gib = MAX_RECORDING_GIB;
        } else if validate_recording_gib(config.recording_max_gib).is_err() {
            config.recording_max_gib = DEFAULT_RECORDING_GIB;
        }

        if config.privacy.private_capture_names {
            config.capture_naming.mode = CaptureNameMode::Random;
            config.privacy.private_capture_names = false;
        }

        if config.capture_naming.mode != CaptureNameMode::Custom
            && config.capture_naming.custom_name == "screenshot"
        {
            config.capture_naming.custom_name.clear();
        }

        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        validate_lifetime(self.lifetime_seconds)?;
        validate_recording_fps(self.recording_fps)?;
        validate_recording_seconds(self.recording_max_seconds)?;
        validate_recording_gib(self.recording_max_gib)?;
        anyhow::ensure!(
            self.behavior.save_captures || self.behavior.auto_upload_captures,
            "enable local capture copies or automatic capture uploads"
        );

        if self.behavior.auto_upload_captures {
            self.upload_target().validate()?;
        }

        Ok(())
    }

    fn write_preferences(&self, storage: &impl Storage) -> Result<()> {
        storage
            .write(CONFIG_KEY, &self.encoded()?)
            .context("failed to save configuration")
    }

    fn write_changes(&self, known: &Self, storage: &impl Storage) -> Result<()> {
        storage
            .update(CONFIG_KEY, |stored| match stored {
                Some(stored) => self.on_top_of(&Self::decoded(&stored)?, known)?.encoded(),
                // One value alone would look like the settings of an older version.
                None => self.encoded(),
            })
            .context("failed to save configuration")
    }

    /// The `stored` settings with everything that `self` changes about `known`.
    fn on_top_of(&self, stored: &Self, known: &Self) -> Result<Self> {
        let [mut next, mut known] = [self, known].map(Clone::clone);

        // It must not look like another server.
        next.forget_unused_endpoint();
        known.forget_unused_endpoint();
        // Whoever wants every capture uploaded has said so about the host that is shown here.
        let agrees = next.behavior.auto_upload_captures && !known.behavior.auto_upload_captures;
        let is_chosen = agrees || next.uploader_kind != known.uploader_kind;
        let kind = next.uploader_kind;
        let has_new_key = next.uploader_credentials.for_provider(kind)
            != known.uploader_credentials.for_provider(kind);

        let [next, known, merged] = [&next, &known, stored].map(serde_json::to_value);
        let (next, known, mut merged) = (next?, known?, merged?);
        let has_new_server = SERVER.iter().any(|name| next[name] != known[name]);
        // The other hosts do not count, and neither does how long files stay at this one.
        let has_new_connection = has_new_key || kind == UploaderKind::Custom && has_new_server;

        for (name, value) in next.as_object().into_iter().flatten() {
            if let Some(fields) = value.as_object() {
                // The key of one host says nothing about the key of another one.
                for (field, value) in fields {
                    if known[name][field] != *value {
                        merged[name][field] = value.clone();
                    }
                }
            } else if known[name] != *value || has_new_server && SERVER.contains(&name.as_str()) {
                merged[name] = value.clone();
            }
        }

        let mut merged = serde_json::from_value::<Self>(merged)?;

        if is_chosen {
            merged.uploader_kind = self.uploader_kind;
            merged.behavior.auto_upload_captures = self.behavior.auto_upload_captures;
        }

        // The key of the same host may be a newer one, and so it stays unless it is missing.
        let kept = merged.upload_target();
        let is_kept = kept.is_same_host(&self.upload_target()) && kept.validate().is_ok();

        if has_new_connection || is_chosen && !is_kept {
            merged.take_host(self);
        } else if merged.uploader_kind != kind {
            // Another process has chosen this host, and its connection was only typed here.
            merged.take_connection(stored);
        }

        Ok(merged)
    }

    /// Take over the chosen host with everything that belongs to it.
    ///
    /// Any part of it alone would send captures to a host that nobody has chosen.
    fn take_host(&mut self, from: &Self) {
        // Consent to upload every capture there was given for this host, and for no other one.
        self.behavior.auto_upload_captures = from.behavior.auto_upload_captures;
        self.uploader_kind = from.uploader_kind;
        self.take_connection(from);

        if from.uploader_kind == UploaderKind::Custom {
            self.lifetime_seconds = from.lifetime_seconds;
        }
    }

    /// Take over what it needs to reach the host that is chosen in `from`.
    fn take_connection(&mut self, from: &Self) {
        let kind = from.uploader_kind;

        if kind == UploaderKind::Custom {
            self.uploader_url.clone_from(&from.uploader_url);
            self.upload_header_name.clone_from(&from.upload_header_name);
            self.upload_header_value
                .clone_from(&from.upload_header_value);
            self.upload_header_endpoint
                .clone_from(&from.upload_header_endpoint);
        } else {
            self.uploader_credentials.set_for_provider(
                kind,
                from.uploader_credentials.for_provider(kind).to_owned(),
            );
        }
    }

    fn encoded(&self) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).context("failed to encode configuration")
    }
}

/// Whether loading failed because of what the saved settings say.
#[must_use]
pub fn is_undecodable(error: &(dyn Error + 'static)) -> bool {
    std::iter::successors(Some(error), |&error| error.source())
        .any(<dyn Error>::is::<serde_json::Error>)
}

/// Keep settings that cannot be decoded under another name, and save the defaults.
///
/// # Errors
///
/// Returns an error when the storage does not answer.
pub fn set_aside(storage: &impl Storage) -> Result<()> {
    if let Some(contents) = storage
        .read(CONFIG_KEY)
        .context("failed to read configuration")?
    {
        storage
            .write(DAMAGED_CONFIG_KEY, &contents)
            .context("failed to keep the damaged configuration")?;
    }

    AppConfig::default().write_preferences(storage)
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            settings_mode: SettingsMode::Simple,
            appearance: Appearance::System,
            history_view: HistoryView::List,
            uploader_kind: UploaderKind::ImgFish,
            uploader_url: String::new(),
            uploader_credentials: ProviderCredentials::default(),
            upload_header_name: String::new(),
            upload_header_value: String::new(),
            upload_header_endpoint: Some(String::new()),
            lifetime_seconds: DEFAULT_LIFETIME_SECONDS,
            litterbox_retention: LitterboxRetention::default(),
            recording_fps: DEFAULT_RECORDING_FPS,
            recording_max_seconds: DEFAULT_RECORDING_SECONDS,
            recording_max_gib: DEFAULT_RECORDING_GIB,
            recording_format: RecordingFormat::default(),
            capture_directory: String::new(),
            capture_naming: CaptureNamingConfig::default(),
            shortcuts: ShortcutConfig::default(),
            behavior: BehaviorConfig::default(),
            privacy: PrivacyConfig::default(),
        }
    }
}

impl fmt::Debug for AppConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AppConfig")
            .field("settings_mode", &self.settings_mode)
            .field("appearance", &self.appearance)
            .field("history_view", &self.history_view)
            .field("uploader_kind", &self.uploader_kind)
            .field("uploader_url_configured", &!self.uploader_url.is_empty())
            .field(
                "imgur_credential_configured",
                &!self.uploader_credentials.imgur.is_empty(),
            )
            .field(
                "vgy_credential_configured",
                &!self.uploader_credentials.vgy.is_empty(),
            )
            .field(
                "sul_credential_configured",
                &!self.uploader_credentials.sul.is_empty(),
            )
            .field("upload_header_name", &self.upload_header_name)
            .field("upload_header_value", &"[redacted]")
            .field(
                "upload_header_endpoint_configured",
                &self
                    .upload_header_endpoint
                    .as_ref()
                    .is_some_and(|endpoint| !endpoint.is_empty()),
            )
            .field("lifetime_seconds", &self.lifetime_seconds)
            .field("litterbox_retention", &self.litterbox_retention)
            .field("recording_fps", &self.recording_fps)
            .field("recording_max_seconds", &self.recording_max_seconds)
            .field("recording_max_gib", &self.recording_max_gib)
            .field("recording_format", &self.recording_format)
            .field("capture_directory", &self.capture_directory)
            .field("capture_naming", &self.capture_naming)
            .field("shortcuts", &self.shortcuts)
            .field("behavior", &self.behavior)
            .field("privacy", &self.privacy)
            .finish()
    }
}

/// Read a choice of a newer or a damaged configuration as the default one.
///
/// A newer version may know more of them, and one of them is no reason to lose all others.
/// Only for choices that decide neither where a file goes nor how long it stays there.
fn known_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + DeserializeOwned,
{
    let stored = Value::deserialize(deserializer)?;

    Ok(T::deserialize(stored).unwrap_or_default())
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
