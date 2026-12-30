use super::*;

#[test]
fn legacy_settings_use_simple_view_without_resetting_advanced_values() {
    let config: AppConfig = serde_json::from_str(
        r#"{
            "recording_fps": 48,
            "recording_max_seconds": 900,
            "recording_max_gib": 3,
            "lifetime_seconds": 43200,
            "require_tor": true,
            "tray_click_action": "show",
            "capture_naming": {"mode": "custom", "custom_name": "project"}
        }"#,
    )
    .unwrap();

    assert_eq!(config.settings_mode, SettingsMode::Simple);
    assert_eq!(config.recording_fps, 48);
    assert_eq!(config.recording_max_seconds, 900);
    assert_eq!(config.recording_max_gib, 3);
    assert_eq!(config.lifetime_seconds, 43_200);
    assert!(config.privacy.require_tor);
    assert_eq!(config.behavior.tray_click_action, TrayClickAction::Show);
    assert_eq!(config.capture_naming.custom_name, "project");
}

#[test]
fn settings_mode_persists_without_changing_operational_preferences() {
    use crate::storage::PlatformStorage;

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut config = AppConfig {
        recording_fps: 48,
        recording_max_seconds: 900,
        lifetime_seconds: 43_200,
        ..AppConfig::default()
    };

    config.privacy.require_tor = true;
    config.behavior.onboarding_complete = true;
    config.uploader_credentials.imgur = "existing-client-id".to_owned();
    let original = config.clone();

    config
        .save_settings_mode(&storage, SettingsMode::Advanced)
        .unwrap();
    let mut restored = AppConfig::load(&storage).unwrap();

    assert_eq!(restored, config);
    restored
        .save_settings_mode(&storage, SettingsMode::Simple)
        .unwrap();
    assert_eq!(AppConfig::load(&storage).unwrap(), original);
}

#[test]
fn settings_mode_can_change_while_saved_uploader_needs_setup() {
    use crate::storage::PlatformStorage;

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut saved = AppConfig {
        uploader_kind: UploaderKind::Custom,
        ..AppConfig::default()
    };

    assert!(saved.upload_target().validate().is_err());
    saved
        .save_settings_mode(&storage, SettingsMode::Advanced)
        .unwrap();
    assert_eq!(AppConfig::load(&storage).unwrap(), saved);
    assert!(saved.upload_target().validate().is_err());
}

#[test]
fn failed_settings_mode_persistence_keeps_previous_mode() {
    struct ReadOnlyStorage;

    impl Storage for ReadOnlyStorage {
        fn read(&self, _name: &str) -> std::io::Result<Option<Vec<u8>>> {
            Ok(None)
        }

        fn write(&self, _name: &str, _contents: &[u8]) -> std::io::Result<()> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        }

        fn update(
            &self,
            name: &str,
            change: impl FnOnce(Option<Vec<u8>>) -> Result<Vec<u8>>,
        ) -> Result<()> {
            Ok(self.write(name, &change(self.read(name)?)?)?)
        }
    }

    let mut saved = AppConfig::default();
    let before = saved.clone();

    assert!(
        saved
            .save_settings_mode(&ReadOnlyStorage, SettingsMode::Advanced)
            .is_err()
    );
    assert_eq!(saved, before);
}

#[test]
fn provider_credentials_never_cross_provider_boundaries() {
    let config = AppConfig {
        uploader_credentials: ProviderCredentials {
            imgur: "imgur-secret".to_owned(),
            pixeldrain: "pixeldrain-secret".to_owned(),
            vgy: "vgy-secret".to_owned(),
            sul: "sul-secret".to_owned(),
        },
        ..AppConfig::default()
    };

    assert_eq!(
        config.upload_target_for(UploaderKind::Imgur).credential,
        "imgur-secret"
    );
    assert_eq!(
        config
            .upload_target_for(UploaderKind::Pixeldrain)
            .credential,
        "pixeldrain-secret"
    );
    assert_eq!(
        config.upload_target_for(UploaderKind::Vgy).credential,
        "vgy-secret"
    );
    assert_eq!(
        config.upload_target_for(UploaderKind::Sul).credential,
        "sul-secret"
    );
    assert_eq!(
        config.upload_target_for(UploaderKind::Custom).credential,
        ""
    );
    assert_eq!(
        config.upload_target_for(UploaderKind::Litterbox).credential,
        ""
    );
}

#[test]
fn legacy_metadata_privacy_setting_is_still_readable() {
    let privacy =
        serde_json::from_str::<PrivacyConfig>(r#"{"strip_capture_metadata":true}"#).unwrap();

    assert!(privacy.private_capture_names);
    assert!(!privacy.remove_exif);
}

#[test]
fn recordings_of_existing_configs_show_the_pointer() {
    let stored = |json| {
        serde_json::from_str::<AppConfig>(json)
            .unwrap()
            .behavior
            .record_pointer
    };

    assert!(stored("{}"));
    assert!(!stored(r#"{"record_pointer": false}"#));
}

#[test]
fn existing_configs_default_to_native_capture_resolution() {
    let config = serde_json::from_str::<AppConfig>("{}").unwrap();

    assert_eq!(
        config.behavior.capture_resolution,
        CaptureResolution::Native
    );
    assert_eq!(config.behavior.resize_quality, ResizeQuality::Fast);

    let migrated = serde_json::from_str::<AppConfig>(r#"{"downscale_filter":"lanczos3"}"#).unwrap();

    assert_eq!(migrated.behavior.resize_quality, ResizeQuality::Sharp);
}

#[test]
fn new_configs_enable_uploads_and_sound_with_a_usable_provider() {
    let config = AppConfig::default();

    assert!(config.behavior.save_captures);
    assert!(config.behavior.auto_upload_captures);
    assert_eq!(config.uploader_kind, UploaderKind::Litterbox);
    assert!(config.upload_target().validate().is_ok());
    assert!(config.behavior.completion_sound);
    assert!(config.behavior.copy_link_after_upload);
    assert!(!config.behavior.onboarding_complete);
    assert_eq!(config.recording_max_gib, crate::DEFAULT_RECORDING_GIB);
    assert_eq!(config.recording_format, RecordingFormat::Webp);
    assert_eq!(config.shortcuts.clipboard, "");
    assert_eq!(config.behavior.tray_click_action, TrayClickAction::Region);
    assert_eq!(config.capture_naming.mode, CaptureNameMode::ActiveWindow);
    assert_eq!(config.capture_naming.custom_name, "");
}

#[test]
fn a_keyboard_without_print_screen_gets_shortcuts_that_it_has() {
    let shortcuts = |has_print_screen| {
        let ShortcutConfig {
            region,
            recording,
            screen,
            clipboard,
        } = ShortcutConfig::for_keyboard(has_print_screen);

        [region, recording, screen, clipboard]
    };

    assert_eq!(
        shortcuts(true),
        [
            "control+PrintScreen",
            "control+shift+PrintScreen",
            "PrintScreen",
            ""
        ]
    );
    assert_eq!(
        shortcuts(false),
        ["super+shift+2", "super+shift+7", "super+shift+1", ""]
    );
}

#[test]
fn existing_configs_are_not_shown_the_first_run_setup_again() {
    use crate::storage::{PlatformStorage, Storage as _};

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage
        .write(CONFIG_KEY, br#"{"completion_sound":false}"#)
        .unwrap();

    let config = AppConfig::load(&storage).unwrap();

    assert!(config.behavior.onboarding_complete);
    assert!(!config.behavior.completion_sound);
    assert!(!config.behavior.auto_upload_captures);
    assert_eq!(config.uploader_kind, UploaderKind::Custom);
    assert!(config.behavior.copy_link_after_upload);
}

/// Version 0.1.3 stored uploads of every capture for somebody who was never asked.
#[test]
fn a_setup_that_only_an_old_init_has_finished_is_open_again() {
    let init: Value =
        serde_json::from_str(include_str!("../tests/fixtures/settings-0.1.3-init.json")).unwrap();
    let loaded = |stored: &Value| AppConfig::decoded(stored.to_string().as_bytes()).unwrap();
    let mut expected: AppConfig = serde_json::from_value(init.clone()).unwrap();

    assert!(expected.behavior.onboarding_complete);
    expected.behavior.onboarding_complete = false;
    assert_eq!(loaded(&init), expected);

    for (name, value, why) in [
        (
            "capture_directory",
            Some("/captures".into()),
            "the old desktop app was used",
        ),
        (
            "settings_mode",
            Some("simple".into()),
            "a newer version has saved it",
        ),
        (
            "auto_upload_captures",
            Some(false.into()),
            "nothing is uploaded unasked",
        ),
        (
            "onboarding_complete",
            None,
            "it is older than the first setup",
        ),
        ("capture_directory", None, "that version stores every key"),
    ] {
        let mut stored = init.clone();
        let fields = stored.as_object_mut().unwrap();

        fields.remove(name);
        fields.extend(value.map(|value| (name.to_owned(), value)));
        assert!(loaded(&stored).behavior.onboarding_complete, "{why}");
    }
}

/// Version 0.1.0 uploaded every capture, and had no setting that could say so.
#[test]
fn a_profile_that_only_ever_uploaded_is_asked_again() {
    use crate::storage::PlatformStorage;

    let first: Value = serde_json::from_str(include_str!(
        "../tests/fixtures/settings-0.1.0-upload-only.json"
    ))
    .unwrap();
    let behavior = |changes: &[(&str, bool)]| {
        let mut stored = first.clone();

        for (name, value) in changes {
            stored[*name] = (*value).into();
        }

        AppConfig::decoded(stored.to_string().as_bytes())
            .unwrap()
            .behavior
    };
    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage
        .write(CONFIG_KEY, first.to_string().as_bytes())
        .unwrap();
    let mut upgraded = AppConfig::load(&storage).unwrap();

    upgraded.validate().unwrap();
    assert!(!upgraded.behavior.onboarding_complete);
    assert!(!upgraded.behavior.auto_upload_captures);
    assert!(upgraded.behavior.save_captures);
    assert_eq!(upgraded.capture_directory, "/captures");
    assert_eq!(upgraded.uploader_url, "https://uploads.example.test/upload");

    // The question is still open after the next start, whatever is stored until then.
    upgraded
        .save_history_view(&storage, HistoryView::Pictures)
        .unwrap();
    assert_eq!(AppConfig::load(&storage).unwrap(), upgraded);

    let saving = behavior(&[("save_captures", true)]);

    assert!(saving.onboarding_complete && saving.save_captures);
    assert!(!saving.auto_upload_captures);

    // Newer versions store an answer, and nobody else changes that.
    let answered = behavior(&[("auto_upload_captures", true)]);

    assert!(answered.onboarding_complete && !answered.save_captures);
    assert!(answered.auto_upload_captures);

    // This is no answer: version 0.2.0 could store it together with the view of its settings.
    let viewed = behavior(&[
        ("auto_upload_captures", false),
        ("onboarding_complete", true),
    ]);

    assert_eq!(viewed, upgraded.behavior);
}

#[test]
fn loading_saved_preferences_preserves_explicit_choices_and_credentials() {
    use crate::storage::PlatformStorage;

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut saved = AppConfig::default();

    saved.behavior.auto_upload_captures = false;
    saved.behavior.completion_sound = false;
    saved.behavior.onboarding_complete = true;
    saved.uploader_kind = UploaderKind::Sul;
    saved.uploader_credentials.sul = "fake-sul-key".to_owned();
    saved.uploader_credentials.imgur = "fake-imgur-id".to_owned();
    saved.upload_header_name = "Authorization".to_owned();
    saved.upload_header_value = "fake-custom-key".to_owned();
    saved.uploader_url = "https://uploads.example.test/upload".to_owned();
    saved.upload_header_endpoint = Some(saved.uploader_url.clone());
    saved.save(&storage).unwrap();

    assert_eq!(AppConfig::load(&storage).unwrap(), saved);
}

#[test]
fn old_recording_limits_are_clamped_to_the_supported_container_limit() {
    use crate::storage::{PlatformStorage, Storage as _};

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();

    storage
        .write(CONFIG_KEY, br#"{"recording_max_gib":16}"#)
        .unwrap();
    assert_eq!(
        AppConfig::load(&storage).unwrap().recording_max_gib,
        MAX_RECORDING_GIB
    );
    storage
        .write(CONFIG_KEY, br#"{"recording_max_gib":0}"#)
        .unwrap();
    assert_eq!(
        AppConfig::load(&storage).unwrap().recording_max_gib,
        DEFAULT_RECORDING_GIB
    );
}

#[test]
fn doing_nothing_is_a_stored_tray_click_action() {
    assert_eq!(
        serde_json::to_string(&TrayClickAction::None).unwrap(),
        r#""none""#
    );
    assert_eq!(
        serde_json::from_str::<TrayClickAction>(r#""none""#).unwrap(),
        TrayClickAction::None
    );
}

#[test]
fn appearance_follows_the_system_until_it_is_chosen() {
    let older: AppConfig = serde_json::from_str(r#"{"recording_fps": 48}"#).unwrap();

    assert_eq!(older.appearance, Appearance::System);

    let chosen = AppConfig {
        appearance: Appearance::Dark,
        ..AppConfig::default()
    };
    let saved = serde_json::to_value(&chosen).unwrap();

    assert_eq!(saved["appearance"], "dark");
    assert_eq!(serde_json::from_value::<AppConfig>(saved).unwrap(), chosen);
}

#[test]
fn the_history_is_a_list_until_pictures_are_chosen() {
    let stored = |json: &str| {
        serde_json::from_str::<AppConfig>(json)
            .unwrap()
            .history_view
    };

    assert_eq!(stored("{}"), HistoryView::List);
    assert_eq!(
        stored(r#"{"history_view": "pictures"}"#),
        HistoryView::Pictures
    );
}

#[test]
fn an_unknown_choice_does_not_cost_the_other_settings() {
    let expected: AppConfig = serde_json::from_str(r#"{"recording_fps": 48}"#).unwrap();

    for unknown in [r#""sepia""#, "null", "7"] {
        for choice in [
            "settings_mode",
            "appearance",
            "history_view",
            "recording_format",
            "capture_resolution",
            "resize_quality",
            "downscale_filter",
            "tray_click_action",
        ] {
            let json = format!(r#"{{"{choice}": {unknown}, "recording_fps": 48}}"#);
            let config: AppConfig = serde_json::from_str(&json).unwrap();

            assert_eq!(config, expected, "{choice}: {unknown}");
        }
    }
}

#[test]
fn an_unknown_host_is_not_replaced_by_another_one() {
    assert!(serde_json::from_str::<AppConfig>(r#"{"uploader_kind": "newer_host"}"#).is_err());
}

#[test]
fn the_history_view_is_remembered_and_nothing_else_changes() {
    use crate::storage::PlatformStorage;

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    // An incomplete uploader does not stop it, because nothing is uploaded.
    let mut config = AppConfig {
        uploader_kind: UploaderKind::Custom,
        ..AppConfig::default()
    };

    config.behavior.onboarding_complete = true;
    let before = config.clone();

    config
        .save_history_view(&storage, HistoryView::Pictures)
        .unwrap();

    let restored = AppConfig::load(&storage).unwrap();

    assert_eq!(restored.history_view, HistoryView::Pictures);
    assert_eq!(
        AppConfig {
            history_view: HistoryView::List,
            ..restored
        },
        before
    );
}

#[test]
fn a_remembered_choice_keeps_what_another_process_has_stored() {
    use crate::storage::PlatformStorage;

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let mut known = AppConfig::default();

    known.save(&storage).unwrap();
    let mut other = AppConfig::load(&storage).unwrap();

    other.uploader_kind = UploaderKind::Imgur;
    other.uploader_credentials.imgur = "fake-imgur-id".to_owned();
    other.save(&storage).unwrap();
    known
        .save_history_view(&storage, HistoryView::Pictures)
        .unwrap();
    known
        .save_settings_mode(&storage, SettingsMode::Advanced)
        .unwrap();

    assert_eq!(
        AppConfig::load(&storage).unwrap(),
        AppConfig {
            settings_mode: SettingsMode::Advanced,
            history_view: HistoryView::Pictures,
            ..other
        }
    );
    // This process goes on with the host that it shows.
    assert_eq!(known.uploader_kind, AppConfig::default().uploader_kind);
}

#[test]
fn saved_changes_keep_what_another_process_has_stored() {
    use crate::storage::PlatformStorage;

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let known = AppConfig::default();
    let server = |config: &mut AppConfig, address: &str, key: &str| {
        address.clone_into(&mut config.uploader_url);
        config.upload_header_endpoint = Some(address.to_owned());
        "Authorization".clone_into(&mut config.upload_header_name);
        key.clone_into(&mut config.upload_header_value);
    };
    let mut other = known.clone();

    other.uploader_credentials.imgur = "fake-imgur-id".to_owned();
    server(&mut other, "https://uploads.example/a", "fake-key");
    other.save(&storage).unwrap();
    let mut next = known.clone();

    next.recording_fps = 48;
    next.uploader_credentials.sul = "fake-sul-key".to_owned();
    next.save_changes(&known, &storage).unwrap();
    other.recording_fps = 48;
    other.uploader_credentials.sul = "fake-sul-key".to_owned();
    assert_eq!(AppConfig::load(&storage).unwrap(), other);

    // A header never gets to an address that it was not entered for.
    let known = next.clone();

    next.uploader_url = "https://uploads.example/b".to_owned();
    next.save_changes(&known, &storage).unwrap();
    let saved = AppConfig::load(&storage).unwrap();

    assert_eq!(saved.uploader_credentials, other.uploader_credentials);
    assert_eq!(
        saved.upload_target_for(UploaderKind::Custom),
        next.upload_target_for(UploaderKind::Custom)
    );
}

#[test]
fn an_address_without_a_header_does_not_make_another_server() {
    use crate::storage::{PlatformStorage, Storage as _};

    // The first one was stored before a header was bound to an address.
    for stored in [
        r#"{"uploader_url":"https://old.example/up"}"#,
        r#"{"uploader_url":"https://old.example/up","upload_header_endpoint":"https://old.example/up"}"#,
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();

        storage.write(CONFIG_KEY, stored.as_bytes()).unwrap();
        let known = AppConfig::load(&storage).unwrap();
        let mut other = known.clone();

        other.uploader_url = "https://new.example/up".to_owned();
        other.upload_header_name = "Authorization".to_owned();
        other.upload_header_value = "fake-new-key".to_owned();
        other.upload_header_endpoint = Some(other.uploader_url.clone());
        other.save(&storage).unwrap();
        let next = AppConfig {
            recording_fps: 48,
            // The settings page takes it away.
            upload_header_endpoint: Some(String::new()),
            ..known.clone()
        };

        next.save_changes(&known, &storage).unwrap();
        other.recording_fps = 48;
        assert_eq!(AppConfig::load(&storage).unwrap(), other, "{stored}");
    }
}

#[test]
fn a_host_that_is_changed_here_is_the_one_that_is_stored() {
    use crate::storage::PlatformStorage;

    let own = |address: &str| AppConfig {
        uploader_kind: UploaderKind::Custom,
        uploader_url: address.to_owned(),
        ..AppConfig::default()
    };
    // Each host is remembered while another one is chosen.
    let with_imgur = |kind, config| AppConfig {
        uploader_kind: kind,
        uploader_credentials: ProviderCredentials {
            imgur: "fake-imgur-id".to_owned(),
            ..ProviderCredentials::default()
        },
        ..config
    };
    let [mine, other] = ["https://mine.example/a", "https://other.example/b"].map(own);
    let other = AppConfig {
        upload_header_name: "Authorization".to_owned(),
        upload_header_value: "fake-key".to_owned(),
        upload_header_endpoint: Some(other.uploader_url.clone()),
        ..other
    };
    let moved = own("https://mine.example/b");
    let chosen = |kind| with_imgur(kind, mine.clone());

    for (known, stored, next, expected) in [
        // Another address.
        (
            mine.clone(),
            chosen(UploaderKind::Imgur),
            moved.clone(),
            with_imgur(UploaderKind::Custom, moved),
        ),
        // Another host, whose address was entered before.
        (
            chosen(UploaderKind::Litterbox),
            other.clone(),
            chosen(UploaderKind::Custom),
            mine.clone(),
        ),
        // The server of the other process stays, because this is not about it.
        (
            chosen(UploaderKind::Litterbox),
            other.clone(),
            chosen(UploaderKind::Imgur),
            with_imgur(UploaderKind::Imgur, other.clone()),
        ),
        // Nothing about the host that was chosen.
        (
            mine.clone(),
            other.clone(),
            AppConfig {
                lifetime_seconds: 3600,
                litterbox_retention: LitterboxRetention::OneHour,
                ..mine.clone()
            },
            AppConfig {
                lifetime_seconds: 3600,
                litterbox_retention: LitterboxRetention::OneHour,
                ..other
            },
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();

        stored.save(&storage).unwrap();
        next.save_changes(&known, &storage).unwrap();
        assert_eq!(AppConfig::load(&storage).unwrap(), expected);
    }
}

/// Somebody types another connection, and goes back to the host that was chosen before.
#[test]
fn what_is_only_typed_here_changes_nothing_about_a_chosen_host() {
    use crate::storage::PlatformStorage;

    let config = |kind, key: &str, server: &str| {
        let address = format!("https://{server}.example/up");
        let mut config = AppConfig {
            uploader_kind: kind,
            uploader_url: address.clone(),
            upload_header_name: "Authorization".to_owned(),
            upload_header_value: format!("fake-{server}-key"),
            upload_header_endpoint: Some(address),
            ..AppConfig::default()
        };

        for host in UploaderKind::AVAILABLE {
            config
                .uploader_credentials
                .set_for_provider(host, key.to_owned());
        }

        config
    };
    let with_key = |host, key: &str, mut config: AppConfig| {
        config
            .uploader_credentials
            .set_for_provider(host, key.to_owned());
        config
    };

    for chosen_here in UploaderKind::AVAILABLE {
        // The own server is the chosen host then, and not only typed.
        if chosen_here == UploaderKind::Custom {
            continue;
        }

        // Another process has stored newer keys, and has chosen the same host or another one.
        for chosen_there in UploaderKind::AVAILABLE {
            let directory = tempfile::tempdir().unwrap();
            let storage = PlatformStorage::open_in(directory.path()).unwrap();
            let known = config(chosen_here, "fake-old-id", "old");
            let typed = config(chosen_here, "fake-typed-id", "typed");
            let next = with_key(chosen_here, "fake-old-id", typed);
            let server = if chosen_there == UploaderKind::Custom {
                "new"
            } else {
                "typed"
            };
            let expected = [chosen_here, chosen_there].into_iter().fold(
                config(chosen_there, "fake-typed-id", server),
                |config, host| with_key(host, "fake-new-id", config),
            );

            config(chosen_there, "fake-new-id", "new")
                .save(&storage)
                .unwrap();
            next.save_changes(&known, &storage).unwrap();
            assert_eq!(
                AppConfig::load(&storage).unwrap(),
                expected,
                "{chosen_here:?} here, {chosen_there:?} there"
            );
        }
    }
}

/// Whoever wants every capture uploaded has read the name of a host.
#[test]
fn uploads_of_every_capture_are_stored_together_with_their_host() {
    use crate::storage::PlatformStorage;

    let config = |kind, uploads| {
        let mut config = AppConfig {
            uploader_kind: kind,
            uploader_url: "https://mine.example/a".to_owned(),
            uploader_credentials: ProviderCredentials {
                imgur: "fake-imgur-id".to_owned(),
                ..ProviderCredentials::default()
            },
            ..AppConfig::default()
        };

        config.behavior.auto_upload_captures = uploads;
        config
    };
    let with_key = |key: &str, config: AppConfig| AppConfig {
        upload_header_name: "Authorization".to_owned(),
        upload_header_value: key.to_owned(),
        upload_header_endpoint: Some(config.uploader_url.clone()),
        ..config
    };
    let (mine, other) = (UploaderKind::Custom, UploaderKind::Imgur);

    for (known, stored, next, expected) in [
        // Turned on here, for the host of this process.
        (
            config(mine, false),
            config(other, false),
            config(mine, true),
            config(mine, true),
        ),
        // The same, but this host has got a newer key meanwhile.
        (
            with_key("fake-old-key", config(mine, false)),
            with_key("fake-new-key", config(mine, false)),
            with_key("fake-old-key", config(mine, true)),
            with_key("fake-new-key", config(mine, true)),
        ),
        // Another host was chosen after that.
        (
            with_key("fake-old-key", config(mine, false)),
            with_key("fake-new-key", config(other, false)),
            with_key("fake-old-key", config(mine, true)),
            with_key("fake-new-key", config(mine, true)),
        ),
        // Turned off here, and another host is still welcome.
        (
            config(mine, true),
            config(other, true),
            config(mine, false),
            config(other, false),
        ),
        // Another host was chosen here, where uploads were off all the time.
        (
            config(mine, false),
            config(mine, true),
            config(other, false),
            config(other, false),
        ),
        // The same, but another process has chosen that host as well.
        (
            config(mine, false),
            config(other, true),
            config(other, false),
            config(other, false),
        ),
        // It has also stored a newer key of it.
        (
            with_key("fake-old-key", config(other, false)),
            with_key("fake-new-key", config(mine, false)),
            with_key("fake-old-key", config(mine, false)),
            with_key("fake-new-key", config(mine, false)),
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();

        stored.save(&storage).unwrap();
        next.save_changes(&known, &storage).unwrap();
        assert_eq!(AppConfig::load(&storage).unwrap(), expected);
    }
}

#[test]
fn undecodable_settings_are_kept_and_replaced_by_the_defaults() {
    use crate::storage::{PlatformStorage, Storage as _};

    let directory = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(directory.path()).unwrap();
    let damaged = br#"{"recording_fps":"#;

    storage.write(CONFIG_KEY, damaged).unwrap();
    let error = AppConfig::load(&storage).unwrap_err();

    assert!(is_undecodable(error.as_ref()), "{error:#}");
    set_aside(&storage).unwrap();
    assert_eq!(AppConfig::load(&storage).unwrap(), AppConfig::default());
    assert_eq!(storage.read(DAMAGED_CONFIG_KEY).unwrap().unwrap(), damaged);
}
