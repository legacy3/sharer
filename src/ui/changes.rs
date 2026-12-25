//! Every setting: its name, its place, and what differs between two configurations.
//!
//! There is only this one list.
//! The settings page takes the names of its rows from it, and marks what was changed.
//! The save bar counts the changes, and the question before quitting names them.
//! A setup that was opened again names in the same words what it will change.
//!
//! Who can see a capture comes first.
//! Keys and headers are only called changed, and an address is shown without its keys.

use gpui_kit::{
    App, Div, InteractiveElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    component::{h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};
use sharer::{
    config::{AppConfig, SettingsMode},
    upload::{UploaderKind, address_without_secrets},
};

use super::{
    assets::Lucide,
    hosts::HostField,
    lifetime::time_in_words,
    options::{APPEARANCES, FORMATS, NAME_MODES, QUALITIES, RESOLUTIONS, TRAY_CLICKS, word_of},
    theme::{Palette as _, TypeRoles as _},
    widgets::{Named, actions::icon},
    words,
};
use crate::app::state::{SettingsSection, SettingsState, ShortcutSlot};

/// One thing that can be set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Setting {
    Shortcut(ShortcutSlot),
    StartAtLogin,
    KeepRunning,
    Notifications,
    TrayClick,
    CopyLink,
    Sound,
    Appearance,

    UploadCaptures,
    SaveCaptures,
    Folder,
    CopyImage,
    StandardColor,
    Resolution,
    ResizeQuality,
    Format,
    FrameRate,
    RecordPointer,
    LongestRecording,
    LargestRecording,

    Host,
    LitterboxTime,
    Lifetime,
    Connection(HostField),

    FileName,
    CustomName,
    SendWindowTitle,
    RemoveMetadata,
    RequireProxy,
    CheckForUpdates,
}

/// What is known about a setting, whatever its control looks like.
struct Entry {
    setting: Setting,
    /// The id of its control.
    id: &'static str,
    /// The label of its row, which is also what a screen reader calls the control.
    label: &'static str,
    /// Its name where no heading says what it belongs to.
    name: &'static str,
    /// Whether saving would change it.
    ///
    /// Spaces around a value that is typed are not saved and therefore no change.
    differs: fn(&AppConfig, &AppConfig) -> bool,
    /// What it is set to, or nothing if this may not be shown.
    value: Option<fn(&AppConfig) -> SharedString>,
}

/// A setting that gets another value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Change {
    name: &'static str,
    /// The value before and after, unless it may not be shown.
    values: Option<(SharedString, SharedString)>,
}

/// Compares one field of two configurations.
macro_rules! differs {
    ($($field:ident).+) => {
        |draft, saved| draft.$($field).+ != saved.$($field).+
    };
}

/// The same for a value that is typed.
macro_rules! typed {
    ($($field:ident).+) => {
        |draft, saved| draft.$($field).+.trim() != saved.$($field).+.trim()
    };
}

/// What concerns others comes first, and what is only a matter of taste last.
const ENTRIES: [Entry; 38] = [
    entry(
        Setting::UploadCaptures,
        "upload-captures",
        "Upload every capture",
        differs!(behavior.auto_upload_captures),
        |config| on(config.behavior.auto_upload_captures),
    ),
    entry(
        Setting::RequireProxy,
        "require-proxy",
        "Only upload through a local proxy",
        differs!(privacy.require_tor),
        |config| on(config.privacy.require_tor),
    ),
    entry(
        Setting::RemoveMetadata,
        "remove-metadata",
        "Remove image metadata",
        differs!(privacy.remove_exif),
        |config| on(config.privacy.remove_exif),
    ),
    entry(
        Setting::FileName,
        "file-name",
        "Filename",
        differs!(capture_naming.mode),
        |config| word_of(&NAME_MODES, &config.capture_naming.mode).into(),
    )
    .alone("Capture filenames"),
    entry(
        Setting::CustomName,
        "custom-name",
        "Custom name",
        typed!(capture_naming.custom_name),
        |config| written(&config.capture_naming.custom_name),
    )
    .alone("Custom name for captures"),
    entry(
        Setting::SendWindowTitle,
        "send-window-title",
        "Use the window title in uploads",
        differs!(capture_naming.send_window_title),
        |config| on(config.capture_naming.send_window_title),
    ),
    entry(
        Setting::CheckForUpdates,
        "check-for-updates",
        "Check for updates when ShareR starts",
        differs!(privacy.check_for_updates),
        |config| on(config.privacy.check_for_updates),
    ),
    entry(
        Setting::Host,
        "host",
        "Host for public links",
        differs!(uploader_kind),
        host,
    ),
    entry(
        Setting::Connection(HostField::Address),
        HostField::Address.id(),
        HostField::Address.label(),
        typed!(uploader_url),
        |config| written(&address_without_secrets(&config.uploader_url)),
    ),
    secret(
        Setting::Connection(HostField::HeaderName),
        HostField::HeaderName.id(),
        HostField::HeaderName.label(),
        typed!(upload_header_name),
    ),
    secret(
        Setting::Connection(HostField::HeaderValue),
        HostField::HeaderValue.id(),
        HostField::HeaderValue.label(),
        // Spaces can belong to a header, so they are saved.
        differs!(upload_header_value),
    ),
    secret(
        Setting::Connection(HostField::ImgurKey),
        HostField::ImgurKey.id(),
        HostField::ImgurKey.label(),
        typed!(uploader_credentials.imgur),
    ),
    secret(
        Setting::Connection(HostField::PixeldrainKey),
        HostField::PixeldrainKey.id(),
        HostField::PixeldrainKey.label(),
        typed!(uploader_credentials.pixeldrain),
    ),
    secret(
        Setting::Connection(HostField::SulKey),
        HostField::SulKey.id(),
        HostField::SulKey.label(),
        typed!(uploader_credentials.sul),
    ),
    entry(
        Setting::Lifetime,
        "lifetime",
        "Ask the server to delete after",
        differs!(lifetime_seconds),
        lifetime,
    )
    .alone("Your server deletes files after"),
    entry(
        Setting::LitterboxTime,
        "litterbox-time",
        "Delete after",
        differs!(litterbox_retention),
        litterbox_time,
    )
    .alone("Litterbox deletes files after"),
    entry(
        Setting::CopyLink,
        "copy-link",
        "Copy the link",
        differs!(behavior.copy_link_after_upload),
        |config| on(config.behavior.copy_link_after_upload),
    )
    .alone("Copy the link after an upload"),
    entry(
        Setting::SaveCaptures,
        "save-captures",
        words::by_system("Save on this Mac", "Save on this PC"),
        differs!(behavior.save_captures),
        |config| on(config.behavior.save_captures),
    ),
    entry(
        Setting::Folder,
        "folder",
        "Capture folder",
        typed!(capture_directory),
        |config| written(&config.capture_directory),
    ),
    entry(
        Setting::Shortcut(ShortcutSlot::Region),
        "shortcut-region",
        "Capture region",
        typed!(shortcuts.region),
        |config| shortcut(config, ShortcutSlot::Region),
    )
    .alone("Shortcut to capture a region"),
    entry(
        Setting::Shortcut(ShortcutSlot::Screen),
        "shortcut-screen",
        "Capture full screen",
        typed!(shortcuts.screen),
        |config| shortcut(config, ShortcutSlot::Screen),
    )
    .alone("Shortcut to capture the full screen"),
    entry(
        Setting::Shortcut(ShortcutSlot::Recording),
        "shortcut-recording",
        "Record region",
        typed!(shortcuts.recording),
        |config| shortcut(config, ShortcutSlot::Recording),
    )
    .alone("Shortcut to record a region"),
    entry(
        Setting::Shortcut(ShortcutSlot::Clipboard),
        "shortcut-clipboard",
        "Upload clipboard",
        typed!(shortcuts.clipboard),
        |config| shortcut(config, ShortcutSlot::Clipboard),
    )
    .alone("Shortcut to upload the clipboard"),
    entry(
        Setting::StartAtLogin,
        "start-at-login",
        "Start at login",
        differs!(behavior.start_at_login),
        |config| on(config.behavior.start_at_login),
    ),
    entry(
        Setting::KeepRunning,
        "keep-running",
        "Keep running when the window is closed",
        differs!(behavior.minimize_to_tray),
        |config| on(config.behavior.minimize_to_tray),
    ),
    entry(
        Setting::Notifications,
        "show-notifications",
        "Show a notification after a capture",
        differs!(behavior.show_notifications),
        |config| on(config.behavior.show_notifications),
    ),
    entry(
        Setting::TrayClick,
        "tray-click",
        words::by_system("Menu bar icon click", "Tray icon click"),
        differs!(behavior.tray_click_action),
        |config| word_of(&TRAY_CLICKS, &config.behavior.tray_click_action).into(),
    ),
    entry(
        Setting::Sound,
        "sound",
        "Play a sound",
        differs!(behavior.completion_sound),
        |config| on(config.behavior.completion_sound),
    )
    .alone("Play a sound when an upload finishes"),
    entry(
        Setting::Format,
        "format",
        "Format",
        differs!(recording_format),
        |config| word_of(&FORMATS, &config.recording_format).into(),
    )
    .alone("Recording format"),
    entry(
        Setting::FrameRate,
        "frame-rate",
        "Frame rate",
        differs!(recording_fps),
        |config| format!("{} fps", config.recording_fps).into(),
    )
    .alone("Recording frame rate"),
    entry(
        Setting::RecordPointer,
        "record-pointer",
        "Show the mouse pointer",
        differs!(behavior.record_pointer),
        |config| on(config.behavior.record_pointer),
    )
    .alone("Show the mouse pointer in recordings"),
    entry(
        Setting::LongestRecording,
        "longest-recording",
        "Maximum length",
        differs!(recording_max_seconds),
        |config| time_in_words(config.recording_max_seconds).into(),
    )
    .alone("Maximum recording length"),
    entry(
        Setting::LargestRecording,
        "largest-recording",
        "Maximum file size",
        differs!(recording_max_gib),
        |config| format!("{} GB", config.recording_max_gib).into(),
    )
    .alone("Maximum recording size"),
    entry(
        Setting::CopyImage,
        "copy-image",
        "Copy the image",
        differs!(behavior.copy_image_after_capture),
        |config| on(config.behavior.copy_image_after_capture),
    )
    .alone("Copy the image after a capture"),
    entry(
        Setting::StandardColor,
        "convert-hdr",
        "Convert HDR screenshots to SDR",
        differs!(behavior.force_sdr_captures),
        |config| on(config.behavior.force_sdr_captures),
    ),
    entry(
        Setting::Resolution,
        "resolution",
        "Size on Retina displays",
        differs!(behavior.capture_resolution),
        |config| word_of(&RESOLUTIONS, &config.behavior.capture_resolution).into(),
    ),
    entry(
        Setting::ResizeQuality,
        "resize-quality",
        "Downscaling quality",
        differs!(behavior.resize_quality),
        |config| word_of(&QUALITIES, &config.behavior.resize_quality).into(),
    ),
    entry(
        Setting::Appearance,
        "appearance",
        "Appearance",
        differs!(appearance),
        |config| word_of(&APPEARANCES, &config.appearance).into(),
    ),
];

/// It is saved as soon as it changes. Only a reset has it in its list.
pub(super) const ALL_OPTIONS: &str = "Show all options";

const fn entry(
    setting: Setting,
    id: &'static str,
    label: &'static str,
    differs: fn(&AppConfig, &AppConfig) -> bool,
    value: fn(&AppConfig) -> SharedString,
) -> Entry {
    Entry {
        value: Some(value),
        ..secret(setting, id, label, differs)
    }
}

/// Keys and headers are never shown.
const fn secret(
    setting: Setting,
    id: &'static str,
    label: &'static str,
    differs: fn(&AppConfig, &AppConfig) -> bool,
) -> Entry {
    Entry {
        setting,
        id,
        label,
        name: label,
        differs,
        value: None,
    }
}

impl Entry {
    const fn alone(self, name: &'static str) -> Self {
        Self { name, ..self }
    }

    fn change(&self, before: &AppConfig, after: &AppConfig) -> Change {
        let values = self.value.map(|value| (value(before), value(after)));

        Change::new(self.name, values)
    }
}

impl Setting {
    pub(super) fn label(self) -> &'static str {
        self.entry().label
    }

    /// Its name where no heading says what it belongs to.
    pub(super) fn name(self) -> &'static str {
        self.entry().name
    }

    /// The id of its control.
    pub(super) fn id(self) -> &'static str {
        self.entry().id
    }

    /// Whether saving would change it.
    pub(super) fn is_changed(self, draft: &AppConfig, saved: &AppConfig) -> bool {
        (self.entry().differs)(draft, saved)
    }

    pub(super) const fn section(self) -> SettingsSection {
        match self {
            Self::Shortcut(_)
            | Self::StartAtLogin
            | Self::KeepRunning
            | Self::Notifications
            | Self::TrayClick
            | Self::CopyLink
            | Self::Sound
            | Self::Appearance => SettingsSection::General,

            Self::UploadCaptures
            | Self::SaveCaptures
            | Self::Folder
            | Self::CopyImage
            | Self::StandardColor
            | Self::Resolution
            | Self::ResizeQuality
            | Self::Format
            | Self::FrameRate
            | Self::RecordPointer
            | Self::LongestRecording
            | Self::LargestRecording => SettingsSection::Capture,

            Self::Host | Self::LitterboxTime | Self::Lifetime | Self::Connection(_) => {
                SettingsSection::Upload
            }

            Self::FileName
            | Self::CustomName
            | Self::SendWindowTitle
            | Self::RemoveMetadata
            | Self::RequireProxy
            | Self::CheckForUpdates => SettingsSection::Privacy,
        }
    }

    /// Whether the control is only there with "Show all options".
    ///
    /// The header of the own server also unfolds on its own.
    pub(super) const fn is_advanced(self) -> bool {
        matches!(
            self,
            Self::Resolution
                | Self::ResizeQuality
                | Self::LongestRecording
                | Self::LargestRecording
        )
    }

    /// Whether something about the setting can appear below its row.
    pub(super) const fn unfolds(self) -> bool {
        matches!(self, Self::Shortcut(_) | Self::FrameRate | Self::Lifetime)
    }

    fn entry(self) -> &'static Entry {
        ENTRIES
            .iter()
            .find(|entry| entry.setting == self)
            .unwrap_or(&ENTRIES[0])
    }
}

impl Change {
    fn new(name: &'static str, values: Option<(SharedString, SharedString)>) -> Self {
        Self {
            name,
            // Two spellings of one shortcut look the same.
            values: values.filter(|(before, after)| before != after),
        }
    }

    /// The change as a sentence for a screen reader.
    pub(super) fn sentence(&self) -> SharedString {
        self.values.as_ref().map_or_else(
            || format!("{}: changed", self.name).into(),
            |(before, after)| format!("{}: {before} to {after}", self.name).into(),
        )
    }
}

/// How many settings saving would change.
pub(super) fn count(settings: &SettingsState, saved: &AppConfig) -> usize {
    if !settings.dirty {
        return 0;
    }

    // The controller compares everything, also what has no row of its own.
    ENTRIES
        .iter()
        .filter(|entry| (entry.differs)(&settings.draft, saved))
        .count()
        .max(1)
}

/// The first setting that saving would change.
pub(super) fn first(draft: &AppConfig, saved: &AppConfig) -> Option<Setting> {
    ENTRIES
        .iter()
        .find(|entry| (entry.differs)(draft, saved))
        .map(|entry| entry.setting)
}

/// Everything that is different `after`, with what concerns others first.
pub(super) fn between(before: &AppConfig, after: &AppConfig) -> Vec<Change> {
    let shows_all = |config: &AppConfig| on(config.settings_mode == SettingsMode::Advanced);
    let mode = (before.settings_mode != after.settings_mode)
        .then(|| Change::new(ALL_OPTIONS, Some((shows_all(before), shows_all(after)))));

    ENTRIES
        .iter()
        .filter(|entry| (entry.differs)(after, before))
        .map(|entry| entry.change(before, after))
        .chain(mode)
        .collect()
}

const fn on(is_on: bool) -> SharedString {
    SharedString::new_static(if is_on { "On" } else { "Off" })
}

fn written(value: &str) -> SharedString {
    let value = value.trim();

    if value.is_empty() {
        "None".into()
    } else {
        words::safe(value)
    }
}

fn shortcut(config: &AppConfig, slot: ShortcutSlot) -> SharedString {
    words::saved_shortcut(config, slot).unwrap_or_else(|| "None".into())
}

fn host(config: &AppConfig) -> SharedString {
    match config.uploader_kind {
        UploaderKind::Custom => "Your own server".into(),
        host => host.name().into(),
    }
}

fn lifetime(config: &AppConfig) -> SharedString {
    if config.lifetime_seconds == 0 {
        "Never".into()
    } else {
        time_in_words(config.lifetime_seconds).into()
    }
}

fn litterbox_time(config: &AppConfig) -> SharedString {
    time_in_words(config.litterbox_retention.seconds()).into()
}

/// One line for each change, with a line between them. Give it an area that scrolls.
pub(super) fn list(id: &'static str, changes: &[Change], cx: &App) -> Named {
    let rows = changes.iter().enumerate().map(|(place, change)| {
        row(change, cx)
            .id(("change", place))
            .test_support()
            .role(Role::ListItem)
            .aria_label(change.sentence())
            .when(place > 0, |row| {
                row.border_t_1().border_color(cx.tk().hairline)
            })
    });

    v_flex()
        .id(id)
        .test_support()
        .role(Role::List)
        .aria_label("Changes")
        .items_stretch()
        .children(rows)
}

/// The values go below the name where there is no room beside it. They keep their column.
fn row(change: &Change, cx: &App) -> Div {
    let t = cx.tk();
    let values = match &change.values {
        Some((before, after)) => h_flex()
            .gap(px(6.))
            .child(value(before).text_color(t.ink_2))
            .child(icon(Lucide::ArrowRight).size(px(12.)).text_color(t.ink_2))
            .child(value(after).text_color(t.ink)),

        None => h_flex().child(div().t_small().text_color(t.ink_2).child("Changed")),
    };

    div()
        .flex()
        .flex_wrap()
        .gap_x(px(16.))
        .py(px(7.))
        .child(div().t_body().child(change.name))
        .child(
            values
                .ml_auto()
                .min_w_0()
                .max_w_full()
                .min_h(gpui_kit::rems(1.25)),
        )
}

fn value(words: &SharedString) -> Div {
    div()
        .min_w_0()
        .t_small()
        .text_ellipsis_middle()
        .child(words.clone())
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use sharer::{
        config::{Appearance, CaptureNameMode, RecordingFormat, TrayClickAction},
        upload::LitterboxRetention,
    };

    use super::*;
    use crate::app::{desktop::Desktop, shell::testing::LoneDesktop};

    fn counted(desktop: &Desktop) -> usize {
        count(&desktop.state.settings, desktop.config())
    }

    fn changed(change: impl FnOnce(&mut AppConfig)) -> Vec<Setting> {
        let saved = AppConfig::default();
        let mut draft = saved.clone();

        change(&mut draft);

        ENTRIES
            .iter()
            .map(|entry| entry.setting)
            .filter(|setting| setting.is_changed(&draft, &saved))
            .collect()
    }

    #[test]
    fn every_setting_has_an_id_of_its_own() {
        for (place, entry) in ENTRIES.iter().enumerate() {
            assert_eq!(entry.setting.id(), entry.id);
            assert_ne!(entry.label, "");
            assert!(ENTRIES[..place].iter().all(|other| other.id != entry.id));
        }
    }

    #[test]
    fn every_change_belongs_to_one_setting() {
        assert_eq!(changed(|_| {}), []);
        assert_eq!(
            changed(|draft| draft.shortcuts.clipboard = "alt+V".to_owned()),
            [Setting::Shortcut(ShortcutSlot::Clipboard)]
        );
        assert_eq!(
            changed(|draft| draft.litterbox_retention = LitterboxRetention::OneHour),
            [Setting::LitterboxTime]
        );
        assert_eq!(
            changed(|draft| draft.uploader_credentials.sul = "key".to_owned()),
            [Setting::Connection(HostField::SulKey)]
        );
        assert_eq!(
            changed(|draft| {
                draft.privacy.require_tor = true;
                draft.recording_max_gib = 1;
            }),
            [Setting::RequireProxy, Setting::LargestRecording]
        );
    }

    #[test]
    fn spaces_around_a_value_are_no_change() {
        assert_eq!(changed(|draft| draft.uploader_url = "  ".to_owned()), []);
        assert_eq!(
            changed(|draft| draft.upload_header_value = " ".to_owned()),
            [Setting::Connection(HostField::HeaderValue)]
        );
    }

    #[test]
    fn whatever_the_controller_calls_changed_is_counted() {
        let mut lone = LoneDesktop::new();
        let desktop = lone.desktop();

        assert_eq!(counted(desktop), 0);

        desktop.edit_settings(|draft| {
            draft.behavior.completion_sound = !draft.behavior.completion_sound;
            draft.recording_fps = 24;
        });
        assert_eq!(counted(desktop), 2);

        // This key has no field any more, and saving it is still a change.
        desktop.discard_settings();
        desktop.edit_settings(|draft| draft.uploader_credentials.vgy = "old".to_owned());
        assert_eq!(counted(desktop), 1);
    }

    fn sentences(change: impl FnOnce(&mut AppConfig)) -> Vec<SharedString> {
        let before = AppConfig::default();
        let mut after = before.clone();

        change(&mut after);

        between(&before, &after)
            .iter()
            .map(Change::sentence)
            .collect()
    }

    #[test]
    fn what_others_can_see_comes_first() {
        assert_eq!(
            sentences(|config| {
                config.appearance = Appearance::Dark;
                config.recording_max_seconds = 600;
                config.behavior.auto_upload_captures = false;
                config.privacy.require_tor = true;
            }),
            [
                "Upload every capture: On to Off",
                "Only upload through a local proxy: Off to On",
                "Maximum recording length: 5 minutes to 10 minutes",
                "Appearance: System to Dark",
            ]
        );
    }

    #[test]
    fn keys_are_never_named() {
        let changes = sentences(|config| {
            config.uploader_credentials.pixeldrain = "a-secret-key".to_owned();
            config.upload_header_value = "Bearer abc".to_owned();
        });

        assert_eq!(
            changes,
            ["Header value: changed", "Pixeldrain API key: changed"]
        );
    }

    #[test]
    fn a_server_is_named_without_what_can_be_a_key() {
        let config = |address: &str| AppConfig {
            uploader_url: address.to_owned(),
            ..AppConfig::default()
        };
        let named = |before, after| between(&config(before), &config(after))[0].sentence();
        let with_keys = "https://name:fake-password@files.example/up?key=fake";

        assert_eq!(
            named(with_keys, "https://uploads.example/up"),
            "Server address: https://files.example/up to https://uploads.example/up"
        );
        // Only the key is another one, and it is not shown.
        assert_eq!(
            named(with_keys, "https://files.example/up"),
            "Server address: changed"
        );
    }

    /// A setting that has no name here would be changed without a word.
    #[test]
    fn every_setting_that_a_reset_touches_has_a_name() {
        let defaults = AppConfig::default();
        let mut other = defaults.clone();

        other.appearance = Appearance::Dark;
        other.settings_mode = SettingsMode::Advanced;
        other.lifetime_seconds = 3_600;
        other.recording_fps = 24;
        other.recording_max_gib = 1;
        other.recording_format = RecordingFormat::Mp4;
        other.shortcuts.clipboard = "alt+V".to_owned();
        other.behavior.copy_link_after_upload = false;
        other.behavior.tray_click_action = TrayClickAction::None;
        other.capture_naming.mode = CaptureNameMode::Random;

        assert_eq!(between(&other, &defaults).len(), 10);
        assert_eq!(between(&other, &other), []);
    }
}
