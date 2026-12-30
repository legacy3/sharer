//! Headless subprocess output must remain usable by scripts and pipelines.

use std::{
    io::{Read as _, Write as _},
    net::TcpListener,
    process::{Command, Output, Stdio},
    thread,
    time::Duration,
};

use sharer::{
    config::AppConfig,
    storage::{PlatformStorage, Storage as _},
    upload::UploaderKind,
};

const PHOTO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/images/minnie_sdr_with_exif.jpg"
);
const LINK: &str = "https://files.example/photo";
const DELETION_LINK: &str = "https://files.example/delete/photo";

fn command(profile: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ShareR"));

    command.env("SHARER_CONFIG_DIR", profile);

    command
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "CLI failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Upload a photo to a host of its own, and return what it got.
///
/// That host answers with a size of its own.
fn upload_photo(command: &mut Command, storage: &PlatformStorage, size: u64) -> (Output, Vec<u8>) {
    let host = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = AppConfig::load(storage).unwrap();

    config.uploader_kind = UploaderKind::Custom;
    config.uploader_url = format!("http://{}/upload", host.local_addr().unwrap());
    config.save(storage).unwrap();
    command.arg(PHOTO);

    thread::scope(|scope| {
        let received = scope.spawn(|| receive_file(&host, size));

        (command.output().unwrap(), received.join().unwrap())
    })
}

fn receive_file(host: &TcpListener, size: u64) -> Vec<u8> {
    let (mut stream, _) = host.accept().unwrap();
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4_096];

    while !request.ends_with(b"--\r\n") {
        let read = stream.read(&mut chunk).unwrap();

        assert_ne!(read, 0, "the upload ended too early");
        request.extend_from_slice(&chunk[..read]);
    }

    write!(
        stream,
        "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n\
         {{\"data\":{{\"originalName\":\"a\",\"size\":{size},\"link\":\"{LINK}\",\
         \"deleteLink\":\"{DELETION_LINK}\",\"expiresAt\":\"\"}}}}"
    )
    .unwrap();

    let after = |part: &[u8], mark: &[u8]| {
        part.windows(mark.len())
            .position(|window| window == mark)
            .map(|start| part[start + mark.len()..].to_vec())
            .unwrap()
    };
    // One blank line ends the header of the request, and another one that of the file.
    let mut file = after(&after(&request, b"\r\n\r\n"), b"\r\n\r\n");
    let end = file.windows(4).rposition(|window| window == b"\r\n--");

    file.truncate(end.unwrap());
    file
}

#[test]
fn initialization_and_history_preserve_piped_stdout() {
    let profile = tempfile::tempdir().unwrap();
    let initialized = command(profile.path())
        .args(["--init", "https://uploads.example.invalid"])
        .output()
        .unwrap();

    assert_success(&initialized);
    assert!(
        String::from_utf8(initialized.stdout)
            .unwrap()
            .contains("Uploader configured:")
    );
    let history = command(profile.path())
        .args(["--history", "--json"])
        .output()
        .unwrap();

    assert_success(&history);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&history.stdout).unwrap(),
        serde_json::json!([])
    );
}

/// Only the setup or the settings of the desktop app turn uploads of every capture on.
#[test]
fn initialization_leaves_uploads_of_every_capture_to_the_desktop_app() {
    let config = |is_finished, uploads, saves| {
        let mut config = AppConfig::default();

        config.behavior.onboarding_complete = is_finished;
        config.behavior.auto_upload_captures = uploads;
        config.behavior.save_captures = saves;
        config
    };

    for (stored, expected) in [
        (None, config(true, false, true)),
        // The app was open, but its setup was never finished.
        (Some(config(false, true, false)), config(true, false, true)),
        (Some(config(true, true, false)), config(true, true, false)),
        (Some(config(true, false, true)), config(true, false, true)),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(profile.path()).unwrap();

        if let Some(stored) = stored {
            stored.save(&storage).unwrap();
        }

        let initialized = command(profile.path())
            .args(["--init", "catbox"])
            .output()
            .unwrap();

        assert_success(&initialized);
        assert_eq!(
            AppConfig::load(&storage).unwrap(),
            AppConfig {
                uploader_kind: UploaderKind::Catbox,
                ..expected
            }
        );
    }
}

/// Version 0.1.3 left them on, although nobody was asked.
#[test]
fn initialization_turns_off_the_uploads_of_an_older_one() {
    let profile = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(profile.path()).unwrap();

    storage
        .write(
            "application",
            include_bytes!("fixtures/settings-0.1.3-init.json"),
        )
        .unwrap();
    let before = AppConfig::load(&storage).unwrap();
    let mut expected = AppConfig {
        uploader_kind: UploaderKind::Catbox,
        ..before
    };

    assert!(expected.behavior.auto_upload_captures);
    expected.behavior.auto_upload_captures = false;
    expected.behavior.onboarding_complete = true;

    // Nothing is left to turn off the second time.
    for _ in 0..2 {
        assert_success(
            &command(profile.path())
                .args(["--init", "catbox"])
                .output()
                .unwrap(),
        );
        assert_eq!(AppConfig::load(&storage).unwrap(), expected);
    }
}

/// Version 0.1.0 could be told to save nothing, and had no setting for its uploads.
#[test]
fn initialization_leaves_a_profile_that_only_ever_uploaded_with_saved_captures() {
    let profile = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(profile.path()).unwrap();

    storage
        .write(
            "application",
            include_bytes!("fixtures/settings-0.1.0-upload-only.json"),
        )
        .unwrap();
    assert_success(
        &command(profile.path())
            .args(["--init", "catbox"])
            .output()
            .unwrap(),
    );
    let config = AppConfig::load(&storage).unwrap();

    assert_eq!(config.uploader_kind, UploaderKind::Catbox);
    assert!(config.behavior.onboarding_complete);
    assert!(config.behavior.save_captures);
    assert!(!config.behavior.auto_upload_captures);
}

/// The desktop app can save its settings at the same moment.
#[test]
fn initialization_keeps_what_the_desktop_app_is_saving() {
    let profile = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(profile.path()).unwrap();
    let mut expected = AppConfig::default();
    let mut initializer = None;

    expected.behavior.onboarding_complete = true;
    expected.save(&storage).unwrap();
    expected.behavior.auto_upload_captures = false;
    expected.privacy.require_tor = true;
    storage
        .update("application", |_| {
            initializer = Some(
                command(profile.path())
                    .args(["--init", "catbox"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?,
            );
            // Long enough to read the old settings, and shorter than it waits for the database.
            thread::sleep(Duration::from_secs(1));

            Ok(serde_json::to_vec(&expected)?)
        })
        .unwrap();
    assert_success(&initializer.unwrap().wait_with_output().unwrap());
    expected.uploader_kind = UploaderKind::Catbox;

    assert_eq!(AppConfig::load(&storage).unwrap(), expected);
}

#[test]
fn headless_failure_preserves_piped_stderr() {
    let profile = tempfile::tempdir().unwrap();
    let output = command(profile.path())
        .args(["--init", "not-a-provider"])
        .stdout(Stdio::null())
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("ShareR:")
    );
}

#[test]
fn history_preserves_stdout_when_stderr_is_not_piped() {
    let profile = tempfile::tempdir().unwrap();
    let output = command(profile.path())
        .args(["--history", "--json"])
        .stderr(Stdio::null())
        .output()
        .unwrap();

    assert_success(&output);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!([])
    );
}

/// Nobody can say yes there, so nothing may reach the host.
#[test]
fn a_video_that_keeps_its_metadata_is_refused_before_the_upload() {
    let profile = tempfile::tempdir().unwrap();
    let storage = PlatformStorage::open_in(profile.path()).unwrap();
    let host = TcpListener::bind("127.0.0.1:0").unwrap();
    let video = profile.path().join("00001.MTS");
    let mut config = AppConfig {
        uploader_kind: UploaderKind::Custom,
        uploader_url: format!("http://{}/upload", host.local_addr().unwrap()),
        ..AppConfig::default()
    };

    config.behavior.onboarding_complete = true;
    config.privacy.remove_exif = true;
    config.save(&storage).unwrap();
    host.set_nonblocking(true).unwrap();
    std::fs::write(
        &video,
        [&b"\x0e\xbf\x46\x22G\x40\x11\x10"[..], &[0xff; 184]]
            .concat()
            .repeat(3),
    )
    .unwrap();
    let output = command(profile.path()).arg(&video).output().unwrap();

    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("nothing was uploaded")
    );
    assert_eq!(
        host.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

/// A host can count differently, or name a size that the history cannot hold.
#[test]
fn the_history_has_the_size_of_the_file_that_was_sent() {
    let photo = std::fs::read(PHOTO).unwrap();

    for removes_metadata in [false, true] {
        for claimed in [1, u64::MAX] {
            let profile = tempfile::tempdir().unwrap();
            let storage = PlatformStorage::open_in(profile.path()).unwrap();
            let mut config = AppConfig::default();

            config.privacy.remove_exif = removes_metadata;
            config.save(&storage).unwrap();
            let (output, sent) =
                upload_photo(command(profile.path()).arg("--no-copy"), &storage, claimed);
            let entries = storage.history_page(0, 10).unwrap();

            assert_success(&output);
            assert_eq!(sent != photo, removes_metadata);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].size_bytes, u64::try_from(sent.len()).unwrap());
            assert_eq!(entries[0].link, LINK);
            assert_eq!(entries[0].delete_url, DELETION_LINK);
        }
    }
}

/// The upload itself went well, and scripts read only the link.
#[test]
#[cfg(target_os = "linux")]
fn a_link_that_cannot_be_copied_is_printed_with_a_remark() {
    for (options, expected) in [
        (&[][..], "ShareR: The link could not be copied: "),
        (&["--no-copy"], ""),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(profile.path()).unwrap();
        // Without a desktop there is no clipboard, and the real one stays as it is.
        let (output, _) = upload_photo(
            command(profile.path())
                .args(options)
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY"),
            &storage,
            1,
        );
        let remarks = String::from_utf8(output.stderr.clone()).unwrap();

        assert_success(&output);
        assert_eq!(output.stdout, format!("{LINK}\n").as_bytes());
        assert!(remarks.starts_with(expected), "{remarks}");
        assert_eq!(remarks.lines().count(), usize::from(!expected.is_empty()));
        assert!(!remarks.contains(DELETION_LINK));
    }
}
