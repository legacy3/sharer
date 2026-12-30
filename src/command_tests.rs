use std::io;

use clap::error::ErrorKind;
use sharer::storage::monthly_capture_directory;

use super::*;

fn saved_custom_header() -> AppConfig {
    AppConfig {
        uploader_url: "https://uploads.example/upload".to_owned(),
        upload_header_name: "X-Api-Key".to_owned(),
        upload_header_value: "fake-saved-secret".to_owned(),
        upload_header_endpoint: Some("https://uploads.example/upload".to_owned()),
        ..AppConfig::default()
    }
}

#[test]
fn cli_endpoint_overrides_drop_saved_headers_including_during_initialization() {
    let config = saved_custom_header();
    let cli =
        Cli::try_parse_from(["ShareR", "--uploader-url", "https://other.example/upload"]).unwrap();
    let target = upload_target_for_command(&cli, &config).unwrap();

    assert_eq!(target.header_name, "");
    assert_eq!(target.header_value, "");
    assert_eq!(target.header_endpoint, "");

    let cli = Cli::try_parse_from(["ShareR", "--init", "https://other.example/upload"]).unwrap();
    let target = initialized_upload_target(cli.init.as_deref().unwrap(), &cli, &config).unwrap();

    assert_eq!(target.header_name, "");
    assert_eq!(target.header_value, "");
    assert_eq!(config.upload_header_value, "fake-saved-secret");
}

#[test]
fn an_address_that_lacks_its_beginning_does_not_bring_its_keys_into_the_error() {
    let address = "name:fake-password@files.example/up?key=fake-secret";
    let cli = Cli::try_parse_from(["ShareR", "--init", address]).unwrap();
    let error = initialized_upload_target(address, &cli, &AppConfig::default()).unwrap_err();

    assert_eq!(error.to_string(), "unknown uploader '(hidden)'");
}

#[test]
fn a_host_that_closed_is_refused_wherever_it_is_named() {
    for (name, kind) in [
        ("vgy", UploaderKind::Vgy),
        ("uguu", UploaderKind::Uguu),
        ("transfer.sh", UploaderKind::TransferSh),
    ] {
        let saved = AppConfig {
            uploader_kind: kind,
            ..AppConfig::default()
        };
        let init = Cli::try_parse_from(["ShareR", "--init", name]).unwrap();
        let once = Cli::try_parse_from(["ShareR", "--uploader", name]).unwrap();
        let plain = Cli::try_parse_from(["ShareR"]).unwrap();

        for refused in [
            initialized_upload_target(name, &init, &AppConfig::default()),
            upload_target_for_command(&once, &AppConfig::default()),
            upload_target_for_command(&plain, &saved),
        ] {
            assert_eq!(
                refused.unwrap_err().to_string(),
                kind.retirement_message().unwrap()
            );
        }
    }
}

/// Nobody has chosen this host, so it has to be known before the first upload.
#[test]
fn the_help_names_the_host_of_a_new_profile() {
    let target = |arguments: &[&str]| {
        let cli = Cli::try_parse_from(["ShareR", "capture.png"].iter().chain(arguments)).unwrap();

        upload_target_for_command(&cli, &AppConfig::default()).unwrap()
    };
    let unchosen = target(&[]);
    let help = <Cli as clap::CommandFactory>::command()
        .render_long_help()
        .to_string();

    assert_eq!(unchosen.kind, UploaderKind::Litterbox);
    assert_eq!(unchosen.litterbox_retention.seconds(), 3 * 24 * 60 * 60);
    assert!(
        help.contains("uploads go to Litterbox, which deletes them after 3 days"),
        "{help}"
    );

    assert_eq!(target(&["--uploader", "catbox"]).kind, UploaderKind::Catbox);
    assert_eq!(
        target(&["--uploader-url", "https://uploads.example/upload"]).kind,
        UploaderKind::Custom
    );
}

#[test]
fn a_login_in_the_address_and_one_in_a_header_are_refused_together() {
    let address = "https://fake-user:fake-password@uploads.example/upload";
    let header = ["--header", "authorization: fake-token"];
    let saved = AppConfig {
        uploader_kind: UploaderKind::Custom,
        uploader_url: address.to_owned(),
        upload_header_name: "Authorization".to_owned(),
        upload_header_value: "fake-token".to_owned(),
        upload_header_endpoint: Some(address.to_owned()),
        ..AppConfig::default()
    };
    let cli = |arguments: &[&str]| {
        Cli::try_parse_from(["ShareR"].iter().chain(arguments).chain(&header)).unwrap()
    };
    let plain = Cli::try_parse_from(["ShareR"]).unwrap();
    let defaults = AppConfig::default();

    for refused in [
        initialized_upload_target(address, &cli(&["--init", address]), &defaults),
        upload_target_for_command(&cli(&["--uploader-url", address]), &defaults),
        upload_target_for_command(&plain, &saved),
    ] {
        let error = format!("{:#}", refused.unwrap_err());

        assert!(error.contains("Authorization"), "{error}");
        assert!(!error.contains("fake"), "{error}");
    }

    // From the command line, nothing else removes a saved header and keeps the address.
    let removal = Cli::try_parse_from(["ShareR", "--init", address, "--header", ":"]).unwrap();
    let target = initialized_upload_target(address, &removal, &saved).unwrap();

    assert_eq!(target.custom_url, address);
    assert_eq!(
        (target.header_name, target.header_value),
        Default::default()
    );
}

/// Imgur gets it in a header, and every upload would fail there later.
#[test]
fn a_client_id_that_cannot_be_sent_is_refused_during_initialization() {
    let init = |name, credential| {
        let cli =
            Cli::try_parse_from(["ShareR", "--init", name, "--credential", credential]).unwrap();

        initialized_upload_target(name, &cli, &AppConfig::default())
    };

    for credential in ["fake-client\nfake-id", "fake-client\u{7f}id"] {
        let error = format!("{:#}", init("imgur", credential).unwrap_err());

        assert!(error.starts_with("invalid Imgur client ID"), "{error}");
        assert!(!error.contains("fake"), "{error}");
    }

    assert!(init("imgur", " ").is_err());
    assert!(init("imgur", " fake-client-id\n").is_ok());
    // These hosts get their keys in a form that holds every letter.
    assert!(init("pixeldrain", "fake\nkey").is_ok());
    assert!(init("s-ul", "fake\nkey").is_ok());
}

#[test]
fn cli_explicit_header_authorizes_the_new_endpoint() {
    let config = saved_custom_header();
    let cli = Cli::try_parse_from([
        "ShareR",
        "--uploader-url",
        "https://other.example/upload",
        "--header",
        "X-Api-Key: fake-explicit-secret",
    ])
    .unwrap();
    let target = upload_target_for_command(&cli, &config).unwrap();

    assert_eq!(target.header_value, "fake-explicit-secret");
    assert_eq!(target.header_endpoint, "https://other.example/upload");
    assert!(target.validate().is_ok());
}

#[test]
fn cli_equivalent_endpoint_keeps_its_authorized_header() {
    let config = saved_custom_header();
    let cli = Cli::try_parse_from([
        "ShareR",
        "--uploader-url",
        "HTTPS://Uploads.Example:443/upload#display",
    ])
    .unwrap();

    assert_eq!(
        upload_target_for_command(&cli, &config)
            .unwrap()
            .header_value,
        "fake-saved-secret"
    );
}

/// Otherwise the desktop app opens, and nobody learns that nothing was uploaded.
#[test]
fn options_for_one_upload_need_something_to_upload() {
    for option in [["--time", "60"].as_slice(), &["--no-copy"]] {
        let parse = |others: &[&'static str]| {
            Cli::try_parse_from(["ShareR"].iter().chain(others).chain(option))
        };

        for others in [
            [].as_slice(),
            &["--background"],
            &["--require-proxy"],
            &["--history"],
            &["--init", "catbox"],
            &["--uploader", "catbox"],
        ] {
            assert_eq!(
                parse(others).unwrap_err().kind(),
                ErrorKind::MissingRequiredArgument,
                "{others:?} {option:?}"
            );
        }

        for source in ["capture.png", "--clipboard", "--screenshot"] {
            assert!(parse(&[source]).unwrap().is_headless());
        }
    }

    let two_sources = Cli::try_parse_from(["ShareR", "capture.png", "--clipboard"]);

    assert_eq!(two_sources.unwrap_err().kind(), ErrorKind::ArgumentConflict);
}

/// Take the request of an upload, and do something before the host answers.
fn answer_after(listener: &std::net::TcpListener, answer: &str, act: impl FnOnce()) {
    let (mut stream, _) = listener.accept().unwrap();
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4_096];

    while !request.ends_with(b"--\r\n") {
        let read = io::Read::read(&mut stream, &mut chunk).unwrap();

        assert_ne!(read, 0, "the upload ended too early");
        request.extend_from_slice(&chunk[..read]);
    }

    act();
    io::Write::write_all(&mut stream, answer.as_bytes()).unwrap();
}

/// The file of an earlier one with the same name was taken away outside of `ShareR`.
#[test]
fn a_screenshot_is_recorded_before_it_travels_and_learns_how_that_ended() {
    const LINK: &str = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n\
        {\"data\":{\"originalName\":\"a\",\"size\":3,\"link\":\"https://files.example/new\",\
        \"deleteLink\":\"https://files.example/delete/new\",\"expiresAt\":\"\"}}";
    const REFUSED: &str = "HTTP/1.1 500 Internal Server Error\r\nConnection: close\r\n\r\n";

    for (case, answer) in [
        ("uploaded", LINK),
        ("taken away during the upload", LINK),
        ("not recorded at first", LINK),
        ("refused by the host", REFUSED),
        ("not answered", ""),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let folder = directory.path().join("captures");
        let path = monthly_capture_directory(&folder).join("screenshot.png");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = AppConfig {
            uploader_kind: UploaderKind::Custom,
            uploader_url: format!("http://{}/upload", listener.local_addr().unwrap()),
            capture_directory: folder.to_string_lossy().into_owned(),
            ..AppConfig::default()
        };
        let local = HistoryEntry::local("screenshot.png".to_owned(), 3, &path);
        let mut earlier = HistoryEntry {
            uploaded_at: 1,
            link: "https://files.example/earlier".to_owned(),
            delete_url: "https://files.example/delete/earlier".to_owned(),
            ..local.clone()
        };

        earlier.id = storage.insert_history(&earlier).unwrap();

        if case == "not recorded at first" {
            rusqlite::Connection::open(directory.path().join("sharer.sqlite3"))
                .unwrap()
                .execute_batch(
                    "CREATE TRIGGER refuse_entry BEFORE INSERT ON upload_history
                     WHEN NEW.link = ''
                     BEGIN SELECT RAISE(ABORT, 'injected database failure'); END;",
                )
                .unwrap();
        }

        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                answer_after(&listener, answer, || {
                    if case == "taken away during the upload" {
                        PlatformStorage::open_in(directory.path())
                            .unwrap()
                            .insert_new_capture(&local)
                            .unwrap();
                    }
                });
            });

            send(
                &Cli::try_parse_from(["ShareR", "--screenshot", "--no-copy"]).unwrap(),
                &storage,
                &config,
                &config.upload_target(),
                UploadPayload::from_bytes(
                    vec![1, 2, 3],
                    local.filename.clone(),
                    "image/png".to_owned(),
                ),
                &mut Vec::new(),
            )
        });
        let mut records = storage.history_page(0, 10).unwrap();

        records.sort_by_key(|record| record.id);
        let paths: Vec<_> = records.iter().map(|record| &*record.local_path).collect();
        let path = &*local.local_path;
        let expected = match case {
            "taken away during the upload" => &["", "", path][..],
            // Nobody knows any more whose file it is.
            "not recorded at first" => &[path, path],
            _ => &["", path],
        };

        assert_eq!(paths, expected, "{case}");
        assert_eq!(records[0].link, earlier.link, "{case}");
        assert_eq!(records[0].delete_url, earlier.delete_url, "{case}");
        assert_eq!(result.is_ok(), answer == LINK, "{case}: {result:?}");
        assert_eq!(
            (&*records[1].link, &*records[1].delete_url),
            if answer == LINK {
                (
                    "https://files.example/new",
                    "https://files.example/delete/new",
                )
            } else {
                ("", "")
            },
            "{case}"
        );
        assert_eq!(records[1].is_unanswered(), answer.is_empty(), "{case}");
    }
}
