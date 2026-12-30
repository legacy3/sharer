//! The hosts, what they have to be told, and what the page says about an upload.

use gpui_kit::{
    ClipboardItem, Role, TestAppContext,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use sharer::{
    clipboard::stand_in,
    config::{CaptureNameMode, SettingsMode},
    upload::UploaderKind,
};

use super::{
    A_WHILE, SAVE, bar, click, click_label, configured, draft, explanation, is_dirty, on, one,
};
use crate::{
    app::{
        desktop::Desktop,
        state::{SettingsSection, Work},
    },
    ui::tests::harness::{PASTE, SELECT_ALL, TestApp, UNDO, uploading, words},
};

#[gpui_kit::test]
fn a_host_is_chosen_with_everything_that_it_needs(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Upload);

    assert!(!app.shows("pixeldrain-key"));
    click(&mut app, "more-hosts");
    click(&mut app, one("host", "Pixeldrain"));
    assert_eq!(
        draft(&mut app, |draft| draft.uploader_kind),
        UploaderKind::Pixeldrain
    );
    assert!(app.shows("pixeldrain-key"));

    // Without automatic uploads the key can follow later.
    assert_eq!(bar(&mut app).as_deref(), Some("1 unsaved change"));

    click(&mut app, "pixeldrain-key");
    app.with(|window, cx| window.input("a-secret-key", cx));
    app.settle();
    assert_eq!(
        draft(&mut app, |draft| draft
            .uploader_credentials
            .pixeldrain
            .clone()),
        "a-secret-key"
    );
    assert!(app.with(|window, _| words(window).iter().all(|word| !word.contains("secret"))));

    app.press(SAVE);
    assert_eq!(
        app.config(|config| config.uploader_kind),
        UploaderKind::Pixeldrain
    );
}

/// The list above has several hosts, so the sentence below it says whose files these are.
#[gpui_kit::test]
fn a_remark_below_the_list_names_its_host(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Upload);

    for (name, remark) in [
        ("img.fish", "img.fish: you can delete files yourself."),
        (
            "Catbox",
            "Catbox: does not accept programs or Word documents. You cannot delete files yourself.",
        ),
        // Here the heading has the name already.
        (
            "Litterbox",
            "Many uploads failed in December 2026. Files cannot be deleted early.",
        ),
    ] {
        click(&mut app, one("host", name));
        assert!(app.says(remark), "{name}");
    }
}

#[gpui_kit::test]
fn another_address_visibly_empties_the_header(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.settings_mode = SettingsMode::Advanced;
        config.uploader_kind = UploaderKind::Custom;
        "https://files.example/upload".clone_into(&mut config.uploader_url);
    });

    click(&mut app, "header-name");
    app.retype("X-Token");
    click(&mut app, "header-value");
    app.retype("secret");
    assert_eq!(app.value("header-name"), "X-Token");
    assert_eq!(
        draft(&mut app, |draft| draft.upload_header_endpoint.clone()).as_deref(),
        Some("https://files.example/upload")
    );

    click(&mut app, "server-address");
    app.retype("https://other.example/upload");
    assert_eq!(app.value("header-name"), "Authorization");
    assert_eq!(header(&mut app), (String::new(), String::new()));
}

/// A name with a password, or a key in the query.
#[gpui_kit::test]
fn an_address_with_a_key_in_it_is_hidden_like_one(cx: &mut TestAppContext) {
    const ADDRESS: &str = "https://name:fake-password@files.example/upload?key=fake-key";

    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        ADDRESS.clone_into(&mut config.uploader_url);
    });

    app.simulate_screen_reader();
    click(&mut app, "server-address");
    assert!(!says_key(&mut app));

    // Whoever wants to change it can look at it.
    click_label(&mut app, "Show Server address");
    assert!(!says_key(&mut app), "a password is never read out");
    click_label(&mut app, "Hide Server address");

    // An ordinary address can be read as soon as the focus has left it and its button.
    click(&mut app, "server-address");
    app.retype("https://files.example/upload");
    app.press("tab");
    assert_eq!(app.focused_name().as_deref(), Some("Show Server address"));
    app.press("tab");
    assert!(app.is_focused("server-example"));
    assert_eq!(app.value("server-address"), "https://files.example/upload");
    assert!(!app.tells_screen_reader("Show Server address"));

    click(&mut app, "server-address");
    app.retype(ADDRESS);
    assert!(!says_key(&mut app), "nobody has left the field yet");
    app.press("tab");
    assert!(!says_key(&mut app));
    app.press(SAVE);
    assert_eq!(app.config(|config| config.uploader_url.clone()), ADDRESS);

    // It comes back with the saved settings as well.
    click(&mut app, "server-address");
    app.retype("https://files.example/upload");
    app.press("tab");
    app.press("tab");
    app.change(Desktop::discard_settings);
    assert!(!says_key(&mut app));
}

/// The field changes under the cursor, and whoever types must not notice more than the dots.
#[gpui_kit::test]
fn an_address_is_hidden_while_a_key_is_pasted_into_it(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        "files.example/upload".clone_into(&mut config.uploader_url);
    });

    app.simulate_screen_reader();
    click(&mut app, "server-address");
    app.press("home");

    let field = app.find("server-address");

    assert_eq!(field.role(), Some(Role::TextInput));
    app.with(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(
            "https://name:fake-password@".to_owned(),
        ));
    });
    app.press(PASTE);
    assert!(!says_key(&mut app));
    assert!(app.tells_screen_reader("Show Server address"));
    assert!(app.is_focused("server-address"));
    assert_eq!(app.find("server-address").role(), Some(Role::PasswordInput));
    assert_eq!(app.find("server-address").bounds(), field.bounds());

    // The cursor is still behind the password.
    app.write("my-");
    assert_eq!(
        address(&mut app),
        "https://name:fake-password@my-files.example/upload"
    );
    assert!(!says_key(&mut app));

    app.press(UNDO);
    app.press(UNDO);
    assert_eq!(address(&mut app), "files.example/upload");
    assert!(app.is_focused("server-address"));
    assert!(
        app.tells_screen_reader("Show Server address"),
        "it does not change back while somebody types"
    );
    app.press("tab");
    app.press("tab");
    assert_eq!(app.find("server-address").role(), Some(Role::TextInput));
    assert_eq!(app.value("server-address"), "files.example/upload");
}

/// Whoever has asked for the key wants to see what is typed behind it.
#[gpui_kit::test]
fn an_address_that_was_revealed_stays_readable_while_it_is_typed(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
    });

    app.simulate_screen_reader();
    click(&mut app, "server-address");
    app.retype("https://files.example/upload?key=fake-key");
    assert!(!says_key(&mut app));
    click_label(&mut app, "Show Server address");
    click(&mut app, "server-address");
    app.press("end");
    app.write("s");
    assert!(app.is_focused("server-address"));
    assert!(address(&mut app).ends_with("fake-keys"));
    assert!(app.tells_screen_reader("Hide Server address"));
    assert!(!says_key(&mut app), "it is never read out");
}

/// Until an input method is done, the field has a text that the draft does not know yet.
#[gpui_kit::test]
fn an_unfinished_word_survives_everything_that_has_nothing_to_do_with_it(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Pixeldrain;
        config.uploader_credentials.pixeldrain = "saved".to_owned();
        config.uploader_credentials.sul = "other".to_owned();
    });
    let key =
        |app: &mut TestApp<'_>| draft(app, |draft| draft.uploader_credentials.pixeldrain.clone());
    let unrelated = |desktop: &mut Desktop| desktop.state.work = uploading();
    let done = |desktop: &mut Desktop| desktop.state.work = Work::Idle;

    app.simulate_screen_reader();
    click(&mut app, "pixeldrain-key");
    app.press("end");
    app.compose("ni");
    app.change(unrelated);
    app.change(done);
    assert!(app.is_composing());
    assert_eq!(key(&mut app), "saved");
    app.compose("nihao");
    app.commit("\u{4f60}\u{597d}");
    assert!(!app.is_composing());
    assert_eq!(key(&mut app), "saved\u{4f60}\u{597d}");
    assert!(
        app.tells_screen_reader("Show Pixeldrain API key"),
        "it is still hidden"
    );

    // The saved key comes back, whatever was about to be written.
    app.compose("ni");
    app.change(Desktop::discard_settings);
    assert!(!app.is_composing());
    app.press("end");
    app.write("+");
    assert_eq!(key(&mut app), "saved+");

    // Another host gets nothing of it.
    app.compose("ni");
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.uploader_kind = UploaderKind::Sul);
    });
    assert_eq!(key(&mut app), "saved+");
    click(&mut app, "sul-key");
    app.press("end");
    app.write("+");
    assert_eq!(
        draft(&mut app, |draft| draft.uploader_credentials.sul.clone()),
        "other+"
    );
}

/// The button to show a key would disappear while the address is still being written.
#[gpui_kit::test]
fn an_address_that_loses_its_key_stays_hidden_while_a_word_is_composed(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        "https://files.example/upload?key=fake-key".clone_into(&mut config.uploader_url);
    });

    app.simulate_screen_reader();
    click(&mut app, "server-address");
    app.retype("https://files.example/");
    app.compose("ni");
    app.change(|desktop| desktop.state.work = uploading());
    assert!(app.is_composing());
    assert!(app.tells_screen_reader("Show Server address"));
    app.commit("up");
    assert_eq!(address(&mut app), "https://files.example/up");
}

/// Nobody thinks of twelve hours as 43200 seconds.
#[gpui_kit::test]
fn a_time_that_was_not_typed_is_shown_in_its_largest_unit(cx: &mut TestAppContext) {
    const NUMBER: &str = "Delete after, up to one week";
    const TIME: &str = "Ask the server to delete after";

    let shown = |app: &mut TestApp<'_>| {
        let number = app.with(|window, _| window.find_by_label(NUMBER).numeric_value());

        (number, app.value("unit-lifetime"))
    };
    let seconds = |app: &mut TestApp<'_>| draft(app, |draft| draft.lifetime_seconds);
    let choose = |app: &mut TestApp<'_>, name: &str| {
        click_label(app, &format!("{TIME}: {name}"));
        app.wait(A_WHILE);
    };

    // The page was built with a time that has no unit.
    for (before, hours, unit, second) in [
        (None, 12, "hours", "seconds"),
        (Some("1 hour"), 1, "hour", "second"),
    ] {
        let mut app = configured(cx, SettingsSection::Upload, |config| {
            config.uploader_kind = UploaderKind::Custom;
            "https://files.example/upload".clone_into(&mut config.uploader_url);
            config.lifetime_seconds = 0;
        });

        if let Some(before) = before {
            choose(&mut app, before);
        }

        choose(&mut app, "Custom");
        assert_eq!(shown(&mut app), (Some(f64::from(hours)), unit.to_owned()));
        assert_eq!(seconds(&mut app), hours * 3_600);

        // Whoever counts in seconds goes on with them.
        click(&mut app, "unit-lifetime");
        app.click_label(second);
        click_label(&mut app, NUMBER);
        app.retype("7200");
        assert_eq!(shown(&mut app), (Some(7_200.), "seconds".to_owned()));
        app.retype("5001");
        click(&mut app, "settings-upload");
        assert_eq!(shown(&mut app), (Some(5_001.), "seconds".to_owned()));
        assert_eq!(seconds(&mut app), 5_001);
        app.press(SAVE);
        assert_eq!(app.config(|config| config.lifetime_seconds), 5_001);
        assert_eq!(shown(&mut app), (Some(5_001.), "seconds".to_owned()));
    }
}

/// The address in the draft. A field that hides it does not tell it.
fn address(app: &mut TestApp<'_>) -> String {
    draft(app, |draft| draft.uploader_url.clone())
}

/// Whether anything in the window can be read that only the user may know.
fn says_key(app: &mut TestApp<'_>) -> bool {
    app.with(|window, _| words(window).iter().any(|word| word.contains("fake-")))
        || app.tells_screen_reader("fake-")
}

/// The name and the value of the header in the draft.
fn header(app: &mut TestApp<'_>) -> (String, String) {
    draft(app, |draft| {
        (
            draft.upload_header_name.clone(),
            draft.upload_header_value.clone(),
        )
    })
}

/// Whoever is sent to the key types it where the cursor is, without knowing about headers.
#[gpui_kit::test]
fn a_key_is_typed_without_a_thought_about_its_header(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        "https://files.example/upload".clone_into(&mut config.uploader_url);
    });

    assert!(!app.shows("header-value"));
    click(&mut app, "change-header");
    assert!(app.is_focused("header-value"));
    assert_eq!(app.value("header-name"), "Authorization");
    assert!(app.says("Key or token (header)"));
    assert!(!is_dirty(&mut app), "a field that opens is no change");
    assert_eq!(
        app.state(|state| state.settings.draft.settings_mode),
        SettingsMode::Simple,
        "nobody has asked for all options"
    );

    // Another line above the field would push it away from under the cursor.
    let about_address = explanation(&mut app, "Server address");

    assert!(about_address.ends_with("Changing the address clears the header."));
    app.retype("Bearer abc");
    assert_eq!(explanation(&mut app, "Server address"), about_address);
    assert_eq!(
        header(&mut app),
        ("Authorization".to_owned(), "Bearer abc".to_owned())
    );

    app.press(SAVE);
    assert_eq!(
        app.config(|config| config.upload_header_name.clone()),
        "Authorization"
    );
    assert!(app.shows("header-value"), "the fields stay for a look");
}

/// The name stands there from the beginning, and gives way to another one.
#[gpui_kit::test]
fn half_a_header_is_not_saved(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.settings_mode = SettingsMode::Advanced;
        config.uploader_kind = UploaderKind::Custom;
        config.behavior.auto_upload_captures = false;
        "https://files.example/upload".clone_into(&mut config.uploader_url);
    });

    click(&mut app, "header-name");
    app.retype("abc123");
    assert_eq!(
        bar(&mut app).as_deref(),
        Some("Enter a header value, or remove the header name")
    );
    app.press(SAVE);
    assert_eq!(
        app.config(|config| config.upload_header_name.clone()),
        "",
        "a key that was typed as the name does not look saved"
    );
    assert!(app.is_focused("header-value"));
    assert_eq!(
        explanation(&mut app, "Header value"),
        "Enter a header value, or remove the header name"
    );

    // Nobody wants a header any more, and the usual name comes back without being a change.
    click(&mut app, "header-name");
    app.press(SELECT_ALL);
    app.press("backspace");
    assert_eq!(app.value("header-name"), "", "somebody is typing");
    assert!(!is_dirty(&mut app));
    app.press("tab");
    assert_eq!(app.value("header-name"), "Authorization");
    assert!(!is_dirty(&mut app));
}

#[gpui_kit::test]
fn a_problem_is_named_and_leads_to_its_field(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
        config.behavior.auto_upload_captures = true;
    });

    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.uploader_kind = UploaderKind::Imgur);
        desktop.show_settings(SettingsSection::General);
    });
    assert_eq!(bar(&mut app).as_deref(), Some("Enter your Imgur client ID"));
    assert!(!app.offers("save-settings"));

    click(&mut app, "show-problem");
    assert_eq!(
        app.state(|state| state.settings.section),
        SettingsSection::Upload
    );
    assert_eq!(app.find("imgur-key").focused(), Some(true));
    assert_eq!(
        explanation(&mut app, "Imgur client ID"),
        "Enter your Imgur client ID"
    );

    // The shortcut for saving leads there as well.
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.uploader_kind = UploaderKind::Litterbox);
        desktop.edit_settings(|draft| draft.capture_naming.mode = CaptureNameMode::Custom);
    });
    app.press(SAVE);
    assert_eq!(app.find("custom-name").focused(), Some(true));
    assert_eq!(
        explanation(&mut app, "Custom name"),
        "Enter a name for new captures"
    );
    assert!(is_dirty(&mut app));
}

/// Uploads work with it, so it is no reason to refuse a setting that has nothing to do with it.
#[gpui_kit::test]
fn a_saved_header_without_a_value_stops_no_other_setting(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        config.uploader_url = "https://uploads.example/upload".to_owned();
        config.upload_header_name = "X-Upload".to_owned();
        config.upload_header_endpoint = Some(config.uploader_url.clone());
    });

    for uploads in [false, true] {
        app.change(|desktop| {
            desktop.edit_settings(|draft| {
                draft.behavior.auto_upload_captures = uploads;
                draft.privacy.remove_exif ^= true;
            });
        });
        app.click("save-settings");
        assert!(!is_dirty(&mut app), "{uploads}: {:?}", bar(&mut app));
    }

    app.change(|desktop| {
        desktop.edit_custom_header(|draft| draft.upload_header_name.push_str("-Key"));
    });
    assert_eq!(
        bar(&mut app).as_deref(),
        Some("Enter a header value, or remove the header name")
    );
}

/// No other host is chosen for anybody who used it.
#[gpui_kit::test]
fn the_page_of_the_uploads_says_that_a_host_has_closed(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Uguu;
    });

    assert_eq!(
        about_host(&mut app).as_deref(),
        Some("Uguu no longer works. Its operator shut down the service. Choose another host.")
    );
    assert!(!app.shows(one("host", "Uguu")));
    assert_eq!(app.find(one("host", "Litterbox")).checked(), Some(false));

    click(&mut app, one("host", "Litterbox"));
    app.press(SAVE);
    assert_eq!(about_host(&mut app), None);
    assert_eq!(
        app.config(|config| config.uploader_kind),
        UploaderKind::Litterbox
    );
}

#[gpui_kit::test]
fn a_field_stays_in_its_place_while_the_missing_address_is_typed(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::TransferSh;
    });

    assert_eq!(
        about_host(&mut app).as_deref(),
        Some(
            "transfer.sh no longer works. The public service was shut down. Choose another host \
             or your own server."
        )
    );

    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.uploader_kind = UploaderKind::Custom);
    });
    assert_eq!(
        about_host(&mut app).as_deref(),
        Some("Uploads are not ready yet. Enter your server address.")
    );
    click(&mut app, "server-address");

    let place = app.find("server-address").bounds().origin;

    app.retype("https://files.example/upload");
    assert_eq!(app.find("server-address").bounds().origin, place);
    assert_eq!(
        about_host(&mut app).as_deref(),
        Some("Uploads are not ready yet. Save your changes to use files.example.")
    );

    app.press(SAVE);
    assert!(!is_dirty(&mut app));
    assert_eq!(about_host(&mut app), None);
}

/// Whoever presses a host with the mouse goes on with what it needs.
#[gpui_kit::test]
fn a_host_that_needs_a_key_asks_for_it_at_once(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Upload);

    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.resize((640., 460.));
    click(&mut app, "more-hosts");
    pass_frames(&mut app);
    click(&mut app, one("host", "Imgur"));
    pass_frames(&mut app);

    let page = app.find("settings-content").bounds();
    let field = app.find("imgur-key").bounds();

    assert!(field.top() > page.top() && field.bottom() < page.bottom());
    assert_eq!(app.find("imgur-key").focused(), Some(true));
    // Nobody has made a mistake yet.
    assert!(explanation(&mut app, "Imgur client ID").starts_with("Find it in"));

    // The arrow keys pass by, and stay among the hosts.
    app.resize((1000., 900.));
    click(&mut app, one("host", "Litterbox"));
    app.press("down");
    assert_eq!(
        draft(&mut app, |draft| draft.uploader_kind),
        UploaderKind::Imgur
    );
    assert_eq!(app.find(one("host", "Imgur")).focused(), Some(true));
}

#[gpui_kit::test]
fn an_own_server_has_an_example_to_copy(cx: &mut TestAppContext) {
    stand_in::install();
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
    });

    assert!(!app.shows("server-example-text"));
    click(&mut app, "server-example");
    app.wait(A_WHILE);
    assert!(app.shows("server-example-text"));

    click(&mut app, "copy-server-example");

    let example = stand_in::read().unwrap_or_default();

    assert!(example.contains("file=@"));
    assert!(example.contains("\"link\""));
}

/// The table only says when a link would end where one would come out of an upload.
#[gpui_kit::test]
fn an_upload_that_cannot_work_is_not_called_public(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Litterbox;
    });
    let row = |app: &mut TestApp<'_>, name: &'static str| {
        app.find(one("host", name))
            .label()
            .unwrap_or_default()
            .to_owned()
    };

    // Litterbox deletes every file after the chosen time, so the end of a link is known.
    assert!(row(&mut app, "Litterbox").ends_with(" if uploaded now"));
    assert!(!row(&mut app, "Catbox").contains("if uploaded now"));
    app.change(|desktop| {
        desktop.edit_settings(|draft| draft.behavior.auto_upload_captures = true);
    });
    assert_eq!(
        explanation(&mut app, "Every new capture"),
        "New captures are uploaded right away."
    );

    for (kind, name, first) in [
        (UploaderKind::Imgur, "Imgur", "Needs a client ID"),
        (UploaderKind::Pixeldrain, "Pixeldrain", "Needs an API key"),
        (UploaderKind::Custom, "Your own server", "Needs an address"),
    ] {
        app.change(|desktop| desktop.edit_settings(|draft| draft.uploader_kind = kind));
        assert!(
            row(&mut app, name).starts_with(&format!("{name}, {first}, ")),
            "{}",
            row(&mut app, name)
        );
        assert!(!row(&mut app, name).contains("if uploaded now"));
        assert_eq!(
            explanation(&mut app, "Every new capture"),
            "Once the host above is set up."
        );
    }

    app.change(|desktop| {
        desktop.edit_settings(|draft| {
            "https://files.example/upload".clone_into(&mut draft.uploader_url);
        });
    });
    assert!(!row(&mut app, "Your own server").contains("Needs"));
}

/// The row must not ask for a key that is there already.
#[gpui_kit::test]
fn a_key_that_cannot_be_sent_is_not_called_missing(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Imgur;
        "client\u{7f}id".clone_into(&mut config.uploader_credentials.imgur);
    });
    let row = app.find(one("host", "Imgur"));

    assert!(
        row.label()
            .is_some_and(|row| row.starts_with("Imgur, Check the client ID, ")),
        "{:?}",
        row.label()
    );
}

#[gpui_kit::test]
fn no_host_moves_when_another_one_is_chosen(cx: &mut TestAppContext) {
    // All of them are shown because of the chosen one, and stay when it is another one.
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        "https://files.example/upload".clone_into(&mut config.uploader_url);
    });
    let names = [
        "img.fish",
        "Catbox",
        "Litterbox",
        "Imgur",
        "Pixeldrain",
        "s-ul",
        "Your own server",
    ];

    // The page may go on to what a host still needs. The list stays as it is.
    let places = |app: &mut TestApp<'_>| {
        let top = app.find(one("host", names[0])).bounds().top();

        names.map(|name| {
            let bounds = app.find(one("host", name)).bounds();

            (bounds.top() - top, bounds.size)
        })
    };
    let before = places(&mut app);

    for name in names {
        // Twice, as if the hand were too fast.
        app.with(|window, cx| window.double_click(one("host", name), cx));
        app.settle();
        assert_eq!(places(&mut app), before, "{name}");
        assert_eq!(app.find(one("host", name)).checked(), Some(true), "{name}");
    }
}

/// For a moment the details of both hosts are there, and a screen reader has to tell them apart.
#[gpui_kit::test]
fn the_details_of_two_hosts_trade_places(cx: &mut TestAppContext) {
    let mut app = configured(cx, SettingsSection::Upload, |config| {
        config.uploader_kind = UploaderKind::Custom;
        "https://files.example/upload".clone_into(&mut config.uploader_url);
    });

    app.cx.update(|cx| cx.set_reduce_motion(false));

    for (name, key) in [("Imgur", "imgur-key"), ("Pixeldrain", "pixeldrain-key")] {
        click(&mut app, one("host", name));
        pass_frames(&mut app);
        assert!(app.find(key).visible(), "{name}");
    }

    assert!(!app.shows("imgur-key"));
}

#[gpui_kit::test]
fn a_chosen_host_leads_to_what_it_needs(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Upload);

    app.resize((640., 460.));
    click(&mut app, "more-hosts");
    // The arrow keys only pass by, and so the way to the field is still to be taken.
    click(&mut app, one("host", "Litterbox"));
    app.press("down");
    click(&mut app, "set-up-host");
    assert_eq!(app.find("imgur-key").focused(), Some(true));
    assert!(app.find("imgur-key").visible());

    app.with(|window, cx| window.input("a-client-id", cx));
    app.settle();
    assert!(!app.shows("set-up-host"));
}

#[gpui_kit::test]
fn a_second_click_does_not_take_the_first_one_back(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Upload);

    app.with(|window, cx| window.double_click("more-hosts", cx));
    app.settle();
    assert!(app.shows(one("host", "Imgur")));

    // It was not meant for the host either that has come under the pointer.
    assert_eq!(
        draft(&mut app, |draft| draft.uploader_kind),
        UploaderKind::ImgFish
    );
}

/// While the list opens, its button is still under the pointer.
#[gpui_kit::test]
fn a_second_click_does_not_close_the_list_that_opens(cx: &mut TestAppContext) {
    let mut app = on(cx, SettingsSection::Upload);

    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.with(|window, cx| window.double_click("more-hosts", cx));
    app.wait(A_WHILE);
    assert!(app.shows(one("host", "Imgur")));
    assert!(!is_dirty(&mut app));
}

/// What the page says about a host that cannot be used.
fn about_host(app: &mut TestApp<'_>) -> Option<String> {
    app.with(|window, _| {
        window
            .try_find("unusable-host")
            .and_then(|note| note.label().map(ToOwned::to_owned))
    })
}

/// Let everything that moves come to its place.
fn pass_frames(app: &mut TestApp<'_>) {
    for _ in 0..60 {
        app.frame();
    }
}
