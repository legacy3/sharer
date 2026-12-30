use std::{
    io::{self, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};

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

    assert_eq!(unchosen.kind, UploaderKind::ImgFish);
    assert!(help.contains("uploads go to img.fish."), "{help}");
    assert!(
        help.contains("does not say how long it keeps them"),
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

/// Take the complete request of an upload.
///
/// A proxy of this computer can keep it away, and no test may wait for ever then.
pub(crate) fn receive_upload(listener: &TcpListener) -> (TcpStream, Vec<u8>) {
    const PATIENCE: Duration = Duration::from_secs(30);

    let deadline = Instant::now() + PATIENCE;

    listener.set_nonblocking(true).unwrap();
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,

            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
                assert!(Instant::now() < deadline, "the upload never came");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    };
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4_096];

    // Some systems give it the mode of the listener.
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();

    while !request.ends_with(b"--\r\n") {
        let read = stream.read(&mut chunk).unwrap();

        assert_ne!(read, 0, "the upload ended too early");
        request.extend_from_slice(&chunk[..read]);
    }

    (stream, request)
}

/// The sizes tell the captures with one name apart.
const EARLIER: u64 = 5;
const OWN: u64 = 3;
const NEWER: u64 = 4;

fn screenshot(path: &Path, size: u64) -> HistoryEntry {
    HistoryEntry::local("screenshot.png".to_owned(), size, path)
}

/// Send a screenshot while something happens, and return every record that is there afterwards.
///
/// The file of an earlier one with the same name was taken away outside of `ShareR`.
fn send_while(
    answer: &str,
    is_refused_first: bool,
    act: impl FnOnce(&PlatformStorage, &Path) + Send,
) -> (Result<()>, Vec<HistoryEntry>) {
    let directory = tempfile::tempdir().unwrap();
    let open = || PlatformStorage::open_in(directory.path()).unwrap();
    let change_database = |change: &str| {
        rusqlite::Connection::open(directory.path().join("sharer.sqlite3"))
            .unwrap()
            .execute_batch(change)
            .unwrap();
    };
    let storage = open();
    let folder = directory.path().join("captures");
    let path = monthly_capture_directory(&folder).join("screenshot.png");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = AppConfig {
        uploader_kind: UploaderKind::Custom,
        uploader_url: format!("http://{}/upload", listener.local_addr().unwrap()),
        capture_directory: folder.to_string_lossy().into_owned(),
        ..AppConfig::default()
    };
    let earlier = HistoryEntry {
        created_at: 1,
        uploaded_at: 1,
        link: "https://files.example/earlier".to_owned(),
        delete_url: "https://files.example/delete/earlier".to_owned(),
        ..screenshot(&path, EARLIER)
    };

    storage.insert_history(&earlier).unwrap();

    if is_refused_first {
        change_database(
            "CREATE TRIGGER refuse_entry BEFORE INSERT ON upload_history
             BEGIN SELECT RAISE(ABORT, 'injected database failure'); END;",
        );
    }

    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            let (mut stream, _) = receive_upload(&listener);

            change_database("DROP TRIGGER IF EXISTS refuse_entry");
            act(&open(), &path);
            stream.write_all(answer.as_bytes()).unwrap();
        });

        send(
            &Cli::try_parse_from(["ShareR", "--screenshot", "--no-copy"]).unwrap(),
            &storage,
            &config,
            &config.upload_target(),
            UploadPayload::from_bytes(
                vec![1, 2, 3],
                "screenshot.png".to_owned(),
                "image/png".to_owned(),
            ),
            &mut Vec::new(),
        )
    });

    (result, storage.history_page(0, 10).unwrap())
}

/// Its file is taken away as well, and another process saves a capture with the free name.
#[test]
fn a_screenshot_is_recorded_before_it_travels_and_learns_how_that_ended() {
    const LINK: &str = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n\
        {\"data\":{\"originalName\":\"a\",\"size\":3,\"link\":\"https://files.example/new\",\
        \"deleteLink\":\"https://files.example/delete/new\",\"expiresAt\":\"\"}}";
    const REFUSED: &str = "HTTP/1.1 500 Internal Server Error\r\nConnection: close\r\n\r\n";
    const SHARED: (&str, &str, bool) = (
        "https://files.example/new",
        "https://files.example/delete/new",
        false,
    );
    const SHARED_EARLIER: (&str, &str, bool) = (
        "https://files.example/earlier",
        "https://files.example/delete/earlier",
        false,
    );

    for (is_refused_first, has_newer, removed, owner) in [
        (false, false, &[][..], Some(OWN)),
        (false, false, &[OWN], None),
        (false, true, &[], Some(NEWER)),
        (false, true, &[OWN], Some(NEWER)),
        (false, true, &[NEWER], None),
        (false, true, &[OWN, NEWER], None),
        // The database could not take the first record, so there is none to remove.
        (true, false, &[], Some(OWN)),
        (true, true, &[], Some(NEWER)),
    ] {
        for answer in [LINK, REFUSED, ""] {
            let case = format!("{is_refused_first}, {has_newer}, {removed:?}, {answer:?}");
            let (result, records) = send_while(answer, is_refused_first, |storage, path| {
                if has_newer {
                    storage
                        .insert_new_capture(&screenshot(path, NEWER))
                        .unwrap();
                }

                for record in storage.history_page(0, 10).unwrap() {
                    if removed.contains(&record.size_bytes) {
                        storage.remove_history(record.id).unwrap();
                    }
                }
            });
            let with_file = records
                .iter()
                .filter(|record| !record.local_path.is_empty())
                .map(|record| record.size_bytes);
            let links = |size| {
                let records = records
                    .iter()
                    .filter(move |record| record.size_bytes == size);

                records
                    .map(|record| (&*record.link, &*record.delete_url, record.is_unanswered()))
                    .collect::<Vec<_>>()
            };
            // An ordinary failure tells nothing new about a record that somebody has removed.
            let expected = if answer == LINK {
                vec![SHARED]
            } else if answer == REFUSED && removed.contains(&OWN) {
                Vec::new()
            } else {
                vec![("", "", answer.is_empty())]
            };

            assert_eq!(result.is_ok(), answer == LINK, "{case}: {result:?}");

            // Its record and its file can be gone by now, so only the past is certain.
            if let Err(error) = result {
                let message = error.to_string();

                assert!(
                    message.starts_with("the screenshot was saved at ")
                        && message.ends_with("screenshot.png, but the upload failed"),
                    "{case}: {message}"
                );
            }

            assert_eq!(Vec::from_iter(with_file), Vec::from_iter(owner), "{case}");
            assert_eq!(links(OWN), expected, "{case}");
            assert_eq!(links(EARLIER), [SHARED_EARLIER], "{case}");
        }
    }
}
