use std::{
    net::TcpListener,
    sync::{Arc, mpsc},
    thread,
};

use reqwest::StatusCode;

use super::*;

/// How long a stalled server says nothing before it hangs up.
///
/// A busy test machine can stop a thread for some tenths of it.
const STALL: Duration = Duration::from_secs(1);

/// Sends to a server of the test, without a proxy.
fn client_for(endpoint: &str, header: Option<(&str, &str)>) -> UploadClient {
    let mut target = UploadTarget {
        kind: UploaderKind::Custom,
        custom_url: endpoint.to_owned(),
        ..UploadTarget::default()
    };

    if let Some((name, value)) = header {
        target.authorize_custom_header(name, value).unwrap();
    }

    UploadClient::for_target(&target, &UploadRoute::Direct).unwrap()
}

fn stalled_server(
    send_partial_response: bool,
) -> (String, mpsc::Receiver<()>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (accepted_tx, accepted_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 4096];
        let _ = stream.read(&mut request);

        accepted_tx.send(()).unwrap();

        if send_partial_response {
            // The client may have given up already.
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\nx");
        }

        thread::sleep(STALL);
    });

    (format!("http://{address}/upload"), accepted_rx, server)
}

fn non_reading_server() -> (String, mpsc::Receiver<()>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (accepted_tx, accepted_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (_stream, _) = listener.accept().unwrap();

        accepted_tx.send(()).unwrap();
        thread::sleep(STALL);
    });

    (format!("http://{address}/upload"), accepted_rx, server)
}

fn impatient_client(endpoint: &str, silence: Duration) -> UploadClient {
    let target = UploadTarget {
        kind: UploaderKind::Custom,
        custom_url: endpoint.to_owned(),
        ..UploadTarget::default()
    };

    UploadClient::for_target_with_timeouts(
        &target,
        &UploadRoute::Direct,
        UploadTimeouts {
            connect: Duration::from_secs(1),
            silence,
        },
    )
    .unwrap()
}

/// A server that takes its time to read the request, and then answers.
fn slow_server(pauses: u32, pause: Duration, link: &str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let answer = format!(
        r#"{{"data":{{"originalName":"a","size":3,"link":"{link}","deleteLink":"","expiresAt":""}}}}"#
    );
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = vec![0_u8; 256 * 1024];
        let mut end = Vec::new();
        let mut left = pauses;

        // Every form ends like this. Silence is no sign of the end: a busy computer pauses
        // the client too, and whoever hangs up on it then fails the upload.
        while !end.ends_with(b"--\r\n") {
            let Ok(read @ 1..) = stream.read(&mut request) else {
                break;
            };

            end.extend_from_slice(&request[read.saturating_sub(4)..read]);

            if left > 0 {
                left -= 1;
                thread::sleep(pause);
            }
        }

        let _ = stream.write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            )
            .as_bytes(),
        );
    });

    (format!("http://{address}/upload"), server)
}

fn small_payload() -> UploadPayload {
    UploadPayload::from_bytes(
        vec![1, 2, 3],
        "sample.bin".to_owned(),
        "application/octet-stream".to_owned(),
    )
}

#[test]
fn retired_providers_report_the_removal_reason_before_credentials_or_network_setup() {
    for kind in [
        UploaderKind::Vgy,
        UploaderKind::Uguu,
        UploaderKind::TransferSh,
    ] {
        let target = UploadTarget {
            kind,
            ..UploadTarget::default()
        };
        let expected = kind.retirement_message().unwrap();

        assert_eq!(target.validate().unwrap_err().to_string(), expected);
        assert_eq!(
            UploadClient::for_target(&target, &UploadRoute::Direct)
                .unwrap_err()
                .to_string(),
            expected
        );
    }
}

fn read_upload_request(stream: impl Read) -> String {
    read_upload(stream).0
}

/// The headers of a request, and everything behind them.
fn read_upload(mut stream: impl Read) -> (String, Vec<u8>) {
    let mut request = Vec::new();
    let mut buffer = [0_u8; 4096];

    loop {
        let count = stream.read(&mut buffer).unwrap();

        assert_ne!(count, 0, "request ended before its multipart body");
        request.extend_from_slice(&buffer[..count]);

        if let Some(boundary) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..boundary]);
            let length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;

                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .expect("test payload should have a known multipart length");

            if request.len() >= boundary + 4 + length {
                let headers = headers.into_owned();

                return (headers, request.split_off(boundary + 4));
            }
        }
    }
}

/// Upload to a server that keeps what it gets, and return the headers of the file and its content.
///
/// Fails unless the body is one complete form of the announced length.
fn received_file(
    payload: UploadPayload,
    progress: impl Fn(u64, u64) + Send + 'static,
) -> (String, Vec<u8>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let received = read_upload(&stream);
        let answer = r#"{"data":{"originalName":"a","size":0,"link":"https://files.example/a","deleteLink":""}}"#;

        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        )
        .unwrap();
        received
    });

    client_for(&endpoint, None)
        .upload_with_progress_and_cancellation(payload, 0, &UploadCancellation::new(), progress)
        .unwrap();
    let (headers, body) = server.join().unwrap();
    let boundary = headers
        .lines()
        .find_map(|line| line.split_once("boundary="))
        .unwrap()
        .1;
    let part = body
        .strip_prefix(format!("--{boundary}\r\n").as_bytes())
        .and_then(|part| part.strip_suffix(format!("\r\n--{boundary}--\r\n").as_bytes()))
        .expect("the form should end with its boundary");
    let end = part.windows(4).position(|bytes| bytes == b"\r\n\r\n");
    let (headers, content) = part.split_at(end.unwrap());

    (
        String::from_utf8(headers.to_owned()).unwrap(),
        content[4..].to_owned(),
    )
}

/// Another program may still be writing to the file. The host was told the length already.
#[test]
fn what_is_added_to_a_file_during_its_upload_is_not_sent() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("growing.log");

    for original in [vec![7_u8; 3 * UPLOAD_CHUNK_BYTES / 2], Vec::new()] {
        std::fs::write(&path, &original).unwrap();
        let file = UploadPayload::from_path(&path).unwrap();
        let length = file.len();
        let mut longer = original.clone();

        longer.resize(original.len() + 2 * UPLOAD_CHUNK_BYTES, b'+');
        std::fs::write(&path, &longer).unwrap();
        let reader = UploadPayload::from_reader(
            Cursor::new(longer),
            length,
            "growing.log".to_owned(),
            "text/plain".to_owned(),
        );

        for payload in [file, reader] {
            let (told, progress) = mpsc::channel();
            let (_, received) = received_file(payload, move |done, total| {
                told.send((done, total)).unwrap();
            });

            assert!(received == original, "{} bytes", received.len());
            assert_eq!(progress.iter().last(), Some((length, length)));
        }
    }
}

/// Unix allows line breaks in a name, and behind one of them another header would begin.
#[test]
fn the_name_of_a_file_stays_on_its_line() {
    for (name, sent) in [
        ("notes\r\nX-Other: a\nb.txt", "notes--X-Other: a-b.txt"),
        (
            "Gr\u{fc}\u{df}e \"1\"\\2.txt",
            "Gr\u{fc}\u{df}e \\\"1\\\"\\\\2.txt",
        ),
    ] {
        let payload = UploadPayload::from_bytes(
            b"one\r\ntwo\n".to_vec(),
            name.to_owned(),
            "text/plain".to_owned(),
        );
        let (headers, content) = received_file(payload, |_, _| {});

        assert_eq!(
            headers,
            format!(
                "Content-Disposition: form-data; name=\"file\"; filename=\"{sent}\"\r\n\
                 Content-Type: text/plain"
            )
        );
        assert_eq!(content, b"one\r\ntwo\n");
    }
}

#[test]
fn upload_redirects_never_send_headers_or_requests_to_another_origin() {
    for status in [301, 302, 303, 307, 308] {
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        let destination_url = format!("http://{}/receive", destination.local_addr().unwrap());

        destination.set_nonblocking(true).unwrap();
        let source = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/upload", source.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = source.accept().unwrap();

            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let headers = read_upload_request(&mut stream);
            let response = format!(
                "HTTP/1.1 {status} Redirect\r\nLocation: {destination_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );

            stream.write_all(response.as_bytes()).unwrap();
            headers
        });
        let client = client_for(&endpoint, Some(("X-Api-Key", "fake-upload-secret")));

        assert!(
            client.upload(small_payload(), 60).is_err(),
            "status {status}"
        );
        let headers = server.join().unwrap().to_ascii_lowercase();

        assert!(headers.contains("x-api-key: fake-upload-secret"));
        assert!(!headers.contains("referer:"));
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
    }
}

#[test]
fn custom_header_binding_covers_the_entire_normalized_endpoint() {
    let mut target = UploadTarget {
        custom_url: "HTTPS://Uploads.Example:443/a/../upload?mode=private#display".to_owned(),
        ..UploadTarget::default()
    };

    target
        .authorize_custom_header("X-Api-Key", "fake-secret")
        .unwrap();
    assert_eq!(
        target.header_endpoint,
        "https://uploads.example/upload?mode=private"
    );
    assert!(target.validate().is_ok());

    for endpoint in [
        "http://uploads.example/upload?mode=private",
        "https://other.example/upload?mode=private",
        "https://uploads.example:8443/upload?mode=private",
        "https://uploads.example/other?mode=private",
        "https://uploads.example/upload?mode=public",
    ] {
        let mut changed = target.clone();

        endpoint.clone_into(&mut changed.custom_url);
        assert!(changed.validate().is_err(), "{endpoint}");
        assert!(UploadClient::for_target(&changed, &UploadRoute::Direct).is_err());
    }

    target.custom_url = "https://uploads.example/upload?mode=private#another".to_owned();
    assert!(target.validate().is_ok());
    assert!(!format!("{target:?}").contains("fake-secret"));
}

#[test]
fn endpoint_changes_drop_old_headers_and_explicit_headers_authorize_the_new_target() {
    let mut target = UploadTarget {
        custom_url: "https://uploads.example/upload".to_owned(),
        ..UploadTarget::default()
    };

    target
        .authorize_custom_header("X-Api-Key", "fake-old-secret")
        .unwrap();
    let queued = target.clone();

    target
        .set_custom_url("https://other.example/upload")
        .unwrap();
    assert_eq!(target.header_name, "");
    assert_eq!(target.header_value, "");
    assert_eq!(target.header_endpoint, "");
    assert!(target.validate().is_ok());
    assert_eq!(queued.custom_url, "https://uploads.example/upload");
    assert_eq!(queued.header_value, "fake-old-secret");
    assert!(queued.validate().is_ok());

    target
        .authorize_custom_header("X-Api-Key", "fake-new-secret")
        .unwrap();
    assert_eq!(target.header_endpoint, "https://other.example/upload");
    assert!(target.validate().is_ok());
}

#[test]
fn another_spelling_of_an_address_is_the_same_host() {
    let target = |address: &str| UploadTarget {
        kind: UploaderKind::Custom,
        custom_url: address.to_owned(),
        ..UploadTarget::default()
    };
    let typed = target("https://Uploads.example");

    assert!(typed.is_same_host(&target("https://uploads.example/")));

    for other in [
        "https://uploads.example/other",
        "https://uploads.example/?account=other",
        "http://uploads.example/",
        "https://other.example/",
        "",
    ] {
        assert!(!typed.is_same_host(&target(other)), "{other}");
    }

    // Nothing can be sent to either of them, but they are not the same.
    assert!(!target("").is_same_host(&target("uploads")));
}

#[test]
fn basic_auth_endpoints_upload_without_forwarding_credentials_on_redirects() {
    for status in [200, 302] {
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        let destination_url = format!("http://{}/receive", destination.local_addr().unwrap());

        destination.set_nonblocking(true).unwrap();
        let source = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://fake-user:fake-password@{}/upload",
            source.local_addr().unwrap()
        );
        let server = thread::spawn(move || {
            let (mut stream, _) = source.accept().unwrap();

            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let headers = read_upload_request(&mut stream);
            let body = if status == 200 {
                r#"{"data":{"originalName":"sample.bin","size":3,"link":"https://files.example/sample.bin","deleteLink":"","expiresAt":"soon"}}"#
            } else {
                ""
            };
            let response = format!(
                "HTTP/1.1 {status} Test\r\nLocation: {destination_url}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );

            stream.write_all(response.as_bytes()).unwrap();
            headers
        });
        let client = client_for(&endpoint, Some(("X-Api-Key", "fake-upload-secret")));
        let result = client.upload(small_payload(), 60);

        if status == 200 {
            assert_eq!(result.unwrap().link, "https://files.example/sample.bin");
        } else {
            assert!(result.is_err());
        }

        let headers = server.join().unwrap().to_ascii_lowercase();

        assert!(headers.contains("authorization: basic zmfrzs11c2vyomzha2utcgfzc3dvcmq="));
        assert!(headers.contains("x-api-key: fake-upload-secret"));
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
    }
}

/// Only one of them could be sent, and nobody would learn that it was not the header.
#[test]
fn an_address_with_a_login_takes_no_other_one() {
    let target = |login: &str, header: &str| {
        let mut target = UploadTarget {
            custom_url: format!("https://{login}uploads.example/upload"),
            ..UploadTarget::default()
        };

        target
            .authorize_custom_header(header, "fake-token")
            .unwrap();
        target
    };

    for login in ["fake-user:fake-password@", "fake-user@", ":fake-password@"] {
        for header in ["Authorization", "aUTHORIZATION"] {
            let both = target(login, header);
            let error = format!("{:#}", both.validate().unwrap_err());

            assert!(both.has_two_logins());
            assert!(error.contains("Authorization"), "{error}");
            assert!(!error.contains("fake"), "{error}");
            assert!(UploadClient::for_target(&both, &UploadRoute::Direct).is_err());

            // Saved settings can hold spaces that are not sent.
            let spaced = UploadTarget {
                header_name: format!(" {header} "),
                ..both.clone()
            };

            assert!(spaced.validate().is_err());

            // Other hosts get neither of them.
            let other = UploadTarget {
                kind: UploaderKind::Catbox,
                ..both
            };

            assert!(other.validate().is_ok());
        }

        assert!(target(login, "X-Api-Key").validate().is_ok());
    }

    assert!(target("", "Authorization").validate().is_ok());
}

/// The own server gets one in its address, and a proxy wants one for itself.
#[test]
fn a_login_is_not_taken_for_a_key() {
    let own = UploadTarget {
        kind: UploaderKind::Custom,
        custom_url: "https://fake-user:fake-password@uploads.example/upload".to_owned(),
        ..UploadTarget::default()
    };
    let mut both = own.clone();

    both.authorize_custom_header("X-Api-Key", "fake-token")
        .unwrap();
    assert!(both.validate().is_ok());

    // It gets neither the login nor the saved header.
    let public = UploadTarget {
        kind: UploaderKind::Litterbox,
        ..both.clone()
    };
    let refused = ("the host did not accept your login", true);
    let either_refused = ("the host did not accept your login or key", true);
    let on_the_way = ("the proxy asks for a login", false);

    for (target, status, told) in [
        (&own, StatusCode::UNAUTHORIZED, refused),
        (&own, StatusCode::FORBIDDEN, refused),
        (&both, StatusCode::UNAUTHORIZED, either_refused),
        (&both, StatusCode::FORBIDDEN, either_refused),
        (&own, StatusCode::PROXY_AUTHENTICATION_REQUIRED, on_the_way),
        (
            &public,
            StatusCode::PROXY_AUTHENTICATION_REQUIRED,
            on_the_way,
        ),
    ] {
        let error = target.refused(status, b"");
        let words = Explanation::of(error.as_ref()).words;

        assert_eq!((words.as_str(), is_key_refused(error.as_ref())), told);
    }
}

#[test]
fn account_changes_on_the_same_endpoint_require_custom_header_authorization() {
    let mut target = UploadTarget {
        custom_url: "https://fake-user:fake-password@uploads.example/upload".to_owned(),
        ..UploadTarget::default()
    };

    target
        .authorize_custom_header("X-Api-Key", "fake-secret")
        .unwrap();
    assert!(target.validate().is_ok());

    for endpoint in [
        "https://other-user:fake-password@uploads.example/upload",
        "https://fake-user:other-password@uploads.example/upload",
        "https://uploads.example/upload",
    ] {
        let mut changed = target.clone();

        endpoint.clone_into(&mut changed.custom_url);
        assert!(changed.validate().is_err());
        changed.set_custom_url(endpoint).unwrap();
        assert_eq!(changed.header_name, "");
        assert_eq!(changed.header_value, "");
        assert!(changed.validate().is_ok());
    }
}

#[test]
fn lifetime_is_appended_as_seconds() {
    let endpoint = Url::parse("https://uploads.example/upload?source=desktop").unwrap();
    let url = endpoint_with_lifetime(&endpoint, 3_600);

    assert_eq!(
        url.as_str(),
        "https://uploads.example/upload?source=desktop&time=3600"
    );
}

#[test]
fn configured_lifetime_is_replaced() {
    let endpoint =
        Url::parse("https://uploads.example/upload?time=12&token=public&time=300").unwrap();
    let url = endpoint_with_lifetime(&endpoint, 60);

    assert_eq!(
        url.as_str(),
        "https://uploads.example/upload?token=public&time=60"
    );
}

#[test]
fn no_requested_expiry_removes_saved_lifetimes_and_preserves_other_parameters() {
    let endpoint =
        Url::parse("https://uploads.example/upload?time=12&token=public&time=300").unwrap();

    assert_eq!(
        endpoint_with_lifetime(&endpoint, 0).as_str(),
        "https://uploads.example/upload?token=public"
    );

    for endpoint in [
        "https://uploads.example/upload",
        "https://uploads.example/upload?time=12",
    ] {
        assert_eq!(
            endpoint_with_lifetime(&Url::parse(endpoint).unwrap(), 0).as_str(),
            "https://uploads.example/upload"
        );
    }
}

/// A server can compare the query of its address letter by letter.
#[test]
fn everything_but_the_lifetime_stays_in_an_address_as_it_was_typed() {
    for (typed, kept) in [
        ("token", "token"),
        ("key=a/b%20c~d+e", "key=a/b%20c~d+e"),
        ("b=2&a=1&b=1&&a", "b=2&a=1&b=1&&a"),
        ("times=1&Time=2&time%20=3", "times=1&Time=2&time%20=3"),
        ("time=12&token&time=300", "token"),
        ("%74ime=12&t%69me&a=time", "a=time"),
        // The parser encodes what may not stand in the query of a web address.
        ("k=a'b c\"\u{fc}&t", "k=a%27b%20c%22%C3%BC&t"),
        ("time", ""),
        ("", ""),
    ] {
        let endpoint = Url::parse(&format!("https://uploads.example/upload?{typed}")).unwrap();
        let sent = |lifetime| {
            endpoint_with_lifetime(&endpoint, lifetime)
                .query()
                .unwrap_or_default()
                .to_owned()
        };
        let separator = if kept.is_empty() { "" } else { "&" };

        assert_eq!(sent(0), kept);
        assert_eq!(sent(60), format!("{kept}{separator}time=60"));
    }
}

#[test]
fn uploads_without_requested_expiry_accept_server_managed_retention() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/upload?time=60&source=desktop",
        listener.local_addr().unwrap()
    );
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();

        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let request = read_upload_request(&mut stream);
        let body = r#"{"data":{"originalName":"sample.bin","size":3,"link":"https://files.example/sample.bin","deleteLink":""}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );

        stream.write_all(response.as_bytes()).unwrap();
        request
    });
    let client = client_for(&endpoint, None);
    let receipt = client.upload(small_payload(), 0).unwrap();

    assert_eq!(receipt.link, "https://files.example/sample.bin");
    assert_eq!(receipt.expires_at, "managed by Custom");
    assert!(
        server
            .join()
            .unwrap()
            .starts_with("POST /upload?source=desktop HTTP/1.1\r\n")
    );
}

#[test]
fn a_path_without_a_file_is_explained() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("gone.txt");
    let words = |path: &Path| UploadPayload::from_path(path).unwrap_err().to_string();

    assert_eq!(
        words(directory.path()),
        "Folders cannot be uploaded. Choose a single file instead."
    );
    assert_eq!(
        words(&missing),
        format!("There is no file at {}", missing.display())
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_in_another_folder_can_be_uploaded() {
    let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let [file, link] = [0, 1].map(|index| folders[index].path().join(format!("{index}.txt")));

    std::fs::write(&file, "notes").unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let payload = UploadPayload::from_path(&link).unwrap();

    assert_eq!(payload.filename, "1.txt");
    assert_eq!(payload.len(), 5);
}

/// Somebody has chosen the capture, and not what another program has linked in its place.
#[cfg(unix)]
#[test]
fn a_capture_is_only_read_in_its_own_folder() {
    let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let [captures, elsewhere] = [0, 1].map(|index| folders[index].path());
    let secret = elsewhere.join("secret.png");
    let link = captures.join("linked.png");
    let length = |path: &Path| UploadPayload::from_capture(path).map(|payload| payload.len());

    std::fs::write(captures.join("shot.png"), "shot").unwrap();
    std::fs::write(&secret, "secret").unwrap();
    std::os::unix::fs::symlink(&secret, &link).unwrap();
    assert_eq!(
        length(&link).unwrap_err().to_string(),
        format!("{} is a link that leads out of its folder", link.display())
    );
    assert_eq!(
        length(&captures.join("gone.png")).unwrap_err().to_string(),
        format!(
            "There is no file at {}",
            captures.join("gone.png").display()
        )
    );

    // Captures can be on another drive, to which only a link leads.
    let folder = elsewhere.join("captures");

    std::os::unix::fs::symlink(captures, &folder).unwrap();
    assert_eq!(length(&folder.join("shot.png")).unwrap(), 4);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("shot.png", &link).unwrap();
    assert_eq!(length(&link).unwrap(), 4, "it is a capture as well");
}

#[cfg(target_os = "linux")]
#[test]
fn a_pipe_keeps_nobody_waiting() {
    let directory = tempfile::tempdir().unwrap();
    let pipe = directory.path().join("pipe");

    rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, rustix::fs::Mode::RUSR).unwrap();

    for open in [UploadPayload::from_path, UploadPayload::from_capture] {
        let error = open(&pipe).unwrap_err();

        assert!(error.to_string().ends_with("is a device and not a file"));
    }
}

#[test]
fn stalled_upload_can_be_cancelled() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("large-sparse.bin");

    std::fs::File::create(&path)
        .unwrap()
        .set_len(512 * 1024 * 1024)
        .unwrap();
    let payload = UploadPayload::from_path(&path).unwrap();
    let (endpoint, accepted, server) = non_reading_server();
    let client = impatient_client(&endpoint, Duration::from_secs(2));
    let cancellation = Arc::new(UploadCancellation::new());
    let cancellation_for_upload = Arc::clone(&cancellation);
    let upload = thread::spawn(move || {
        client.upload_with_progress_and_cancellation(
            payload,
            60,
            cancellation_for_upload.as_ref(),
            |_, _| {},
        )
    });

    accepted.recv_timeout(Duration::from_secs(1)).unwrap();
    let cancellation_started = std::time::Instant::now();

    cancellation.cancel();
    let error = upload.join().unwrap().unwrap_err();

    assert!(is_upload_cancelled(error.as_ref()));
    assert!(
        !is_upload_unanswered(error.as_ref()),
        "a part of a file is no file"
    );
    assert!(
        cancellation_started.elapsed() < STALL,
        "nobody waits for the host to hang up"
    );
    server.join().unwrap();
}

/// Upload a small file, and hear when the last byte has left.
fn sent_upload(
    endpoint: &str,
    cancellation: &Arc<UploadCancellation>,
) -> thread::JoinHandle<Result<UploadReceipt>> {
    let client = impatient_client(endpoint, Duration::from_secs(10));
    let (sent, is_sent) = mpsc::channel();
    let handle = Arc::clone(cancellation);
    let upload = thread::spawn(move || {
        client.upload_with_progress_and_cancellation(
            small_payload(),
            60,
            &handle,
            move |transferred, total| {
                if transferred >= total {
                    let _ = sent.send(());
                }
            },
        )
    });

    is_sent.recv_timeout(Duration::from_secs(5)).unwrap();
    upload
}

/// The system can take half a minute to find out that no name server answers.
#[test]
fn nobody_waits_for_a_lookup_that_an_upload_has_left_behind() {
    let client = impatient_client("http://127.0.0.1:9/upload", STALL);
    let (begun, has_begun) = mpsc::channel();
    let (answer, name_server) = mpsc::channel::<()>();

    client.runtime.as_ref().unwrap().spawn_blocking(move || {
        begun.send(()).unwrap();
        let _ = name_server.recv_timeout(4 * STALL);
    });
    has_begun.recv().unwrap();
    let ended = std::time::Instant::now();

    drop(client);
    assert!(ended.elapsed() < STALL);
    answer.send(()).expect("the lookup should still be waiting");
}

#[test]
fn a_client_can_send_more_than_one_file() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        for link in ["https://files.example/a", "https://files.example/b"] {
            let (mut stream, _) = listener.accept().unwrap();
            let answer = format!(
                r#"{{"data":{{"originalName":"a","size":3,"link":"{link}","deleteLink":""}}}}"#
            );

            read_upload_request(&stream);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
        }
    });
    let client = client_for(&endpoint, None);
    let links = [(); 2].map(|()| client.upload(small_payload(), 0).unwrap().link);

    server.join().unwrap();
    assert_eq!(
        links,
        ["https://files.example/a", "https://files.example/b"]
    );
}

/// Only its answer has the link that can delete the file.
#[test]
fn a_cancelled_upload_waits_for_the_links_of_a_file_that_the_host_has() {
    let (endpoint, server) =
        slow_server(1, Duration::from_millis(300), "https://files.example/kept");
    let cancellation = Arc::new(UploadCancellation::new());
    let upload = sent_upload(&endpoint, &cancellation);

    cancellation.cancel();
    assert_eq!(
        upload.join().unwrap().unwrap().link,
        "https://files.example/kept"
    );
    assert!(cancellation.is_cancelled());
    server.join().unwrap();
}

#[test]
fn an_abandoned_upload_ends_at_once_and_says_what_is_uncertain() {
    let pause = Duration::from_millis(900);
    let (endpoint, server) = slow_server(1, pause, "https://files.example/a");
    let cancellation = Arc::new(UploadCancellation::new());
    let upload = sent_upload(&endpoint, &cancellation);
    let started = std::time::Instant::now();

    cancellation.cancel();
    cancellation.abandon();
    let error = upload.join().unwrap().unwrap_err();

    assert!(started.elapsed() < pause, "nobody waits for the answer");
    assert!(is_upload_cancelled(error.as_ref()));
    assert!(is_upload_unanswered(error.as_ref()));
    server.join().unwrap();
}

/// A gateway in front of a host can give up on it after the host has got the whole file.
#[test]
fn a_gateway_that_gives_up_leaves_open_what_the_host_has() {
    let sent = |status: &str| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
        let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();

            read_upload_request(&stream);
            stream.write_all(answer.as_bytes()).unwrap();
        });
        let upload = sent_upload(&endpoint, &Arc::new(UploadCancellation::new()));
        let error = upload.join().unwrap().unwrap_err();

        server.join().unwrap();
        error
    };

    for (status, is_open) in [
        ("502 Bad Gateway", true),
        ("504 Gateway Timeout", true),
        ("524 A Timeout Occurred", true),
        ("412 Precondition Failed", false),
        ("413 Payload Too Large", false),
        ("500 Internal Server Error", false),
        ("503 Service Unavailable", false),
    ] {
        let error = sent(status);
        let told = Explanation::of(error.as_ref());

        assert_eq!(is_upload_unanswered(error.as_ref()), is_open, "{status}");
        assert_eq!(
            told.words == "the host may have the file, but sent no link",
            is_open,
            "{status}"
        );
        assert!(
            told.details
                .is_some_and(|details| details.starts_with(&format!("HTTP {}: ", &status[..3]))),
            "{status}"
        );
    }
}

/// Such a gateway has not even got the file.
#[test]
fn a_gateway_that_gives_up_early_has_refused_the_upload() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0_u8; 4096]).unwrap();

        stream
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        // Hanging up at once could take the answer away again.
        thread::sleep(STALL);
    });
    let payload = UploadPayload::from_bytes(
        vec![7; 64 * 1024 * 1024],
        "recording.mp4".to_owned(),
        "video/mp4".to_owned(),
    );
    let error = client_for(&endpoint, None).upload(payload, 0).unwrap_err();

    server.join().unwrap();
    assert!(!is_upload_unanswered(error.as_ref()));
    assert_eq!(
        format!("{error:#}"),
        "the host has a problem, try again later: HTTP 502: Bad Gateway"
    );
}

/// Some hosts show the name to everybody with the link.
#[test]
fn the_name_of_a_file_stays_in_the_history_where_the_host_would_show_it() {
    for (kind, sent) in [
        (UploaderKind::ImgFish, "file.png"),
        (UploaderKind::Catbox, "Holiday plan.PNG"),
        (UploaderKind::Imgur, "Holiday plan.PNG"),
        (UploaderKind::Custom, "Holiday plan.PNG"),
    ] {
        let target = UploadTarget {
            kind,
            custom_url: "https://uploads.example/upload".to_owned(),
            credential: "example-key".to_owned(),
            ..UploadTarget::default()
        };
        let client = UploadClient::for_target(&target, &UploadRoute::Direct).unwrap();
        let payload = UploadPayload::from_bytes(
            b"picture".to_vec(),
            "Holiday plan.PNG".to_owned(),
            "image/png".to_owned(),
        );
        let (form, metadata) = client
            .form(payload, Arc::new(Transfer::default()), |_, _| {})
            .unwrap();
        let body = providers::tests::form_body(form);

        assert_eq!(metadata.filename, "Holiday plan.PNG", "{kind:?}");
        assert!(body.contains(&format!("filename=\"{sent}\"")), "{kind:?}");
        assert!(body.contains("\r\n\r\npicture\r\n"), "{kind:?}");
    }
}

/// Nothing listens at this proxy, so nothing could leave this computer either.
#[test]
fn what_a_host_never_takes_is_refused_before_the_upload() {
    let target = UploadTarget {
        kind: UploaderKind::ImgFish,
        ..UploadTarget::default()
    };
    let route = UploadRoute::Socks5("socks5h://127.0.0.1:1".to_owned());
    let refusal = |name: &str, length| {
        let payload = UploadPayload::from_reader(
            std::io::empty(),
            length,
            name.to_owned(),
            "application/octet-stream".to_owned(),
        );
        let error = UploadClient::for_target(&target, &route)
            .unwrap()
            .upload(payload, 0)
            .unwrap_err();

        Explanation::of(error.as_ref()).words
    };

    assert_eq!(
        refusal("notes.txt", 5),
        "only images, videos, and sound in common formats can go to img.fish; choose another host \
         for this file format"
    );
    assert_eq!(
        refusal("holiday.mp4", 200_000_000),
        "only files up to 95 MB can go to img.fish; choose another host for this file"
    );
}

/// The word of the host counts: it has not kept a file that it refuses.
#[test]
fn an_answer_that_names_no_link_leaves_it_open_unless_it_refuses() {
    let transfer = Transfer::default();

    transfer.sent();

    for (host, answer, is_open) in [
        (
            UploaderKind::Imgur,
            &br#"{"success":false,"data":{"link":"","deletehash":""}}"#[..],
            false,
        ),
        (UploaderKind::Imgur, b"<html>", true),
        (UploaderKind::ImgFish, br#"{"error":"Unknown"}"#, false),
        (UploaderKind::ImgFish, b"<html>", true),
    ] {
        let error = host
            .parse(
                answer,
                &UploadTarget::default(),
                providers::ResponseMetadata {
                    filename: "capture.png".to_owned(),
                    size_bytes: 1,
                },
            )
            .unwrap_err();

        assert_eq!(
            is_upload_unanswered(transfer.explained(error).as_ref()),
            is_open
        );
    }
}

#[test]
fn silence_bounds_a_server_that_never_responds() {
    let (endpoint, accepted, server) = stalled_server(false);
    let client = impatient_client(&endpoint, Duration::from_millis(100));
    let error = client.upload(small_payload(), 60).unwrap_err();

    accepted.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(is_upload_timeout(error.as_ref()));
    server.join().unwrap();
}

/// The limit is about silence. A slow line that keeps sending is not silent.
#[test]
fn an_upload_may_take_longer_than_the_host_may_be_silent() {
    let (endpoint, server) = slow_server(20, Duration::from_millis(100), "https://files.example/a");
    let client = impatient_client(&endpoint, Duration::from_secs(1));
    let payload = UploadPayload::from_bytes(
        vec![7; 32 * 1024 * 1024],
        "recording.mp4".to_owned(),
        "video/mp4".to_owned(),
    );
    let started = std::time::Instant::now();
    let receipt = client.upload(payload, 60).unwrap();

    assert_eq!(receipt.link, "https://files.example/a");
    assert!(started.elapsed() > Duration::from_secs(1));
    server.join().unwrap();
}

/// On Linux, the HTTP client would end the connection after half of the minute.
#[test]
#[ignore = "takes 40 seconds"]
fn a_host_may_stop_reading_for_most_of_the_minute() {
    let pause = Duration::from_secs(40);
    let (endpoint, server) = slow_server(1, pause, "https://files.example/a");
    let payload = UploadPayload::from_bytes(
        vec![7; 32 * 1024 * 1024],
        "recording.mp4".to_owned(),
        "video/mp4".to_owned(),
    );
    let started = std::time::Instant::now();
    let receipt = client_for(&endpoint, None).upload(payload, 60).unwrap();

    assert_eq!(receipt.link, "https://files.example/a");
    assert!(started.elapsed() > pause);
    server.join().unwrap();
}

#[test]
fn silence_bounds_a_stalled_response_body() {
    let (endpoint, accepted, server) = stalled_server(true);
    let client = impatient_client(&endpoint, Duration::from_millis(100));
    let error = client.upload(small_payload(), 60).unwrap_err();

    accepted.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(is_upload_timeout(error.as_ref()));
    server.join().unwrap();
}

#[test]
fn failures_are_told_in_plain_words_and_without_the_address() {
    let (endpoint, _accepted, server) = stalled_server(true);
    let client = impatient_client(
        &format!("{endpoint}?key=private"),
        Duration::from_millis(100),
    );
    let slow = format!("{:#}", client.upload(small_payload(), 60).unwrap_err());

    server.join().unwrap();
    // Windows tries a closed port again for two seconds, longer than this client connects.
    let unreachable = impatient_client(&format!("{endpoint}?key=private"), Duration::from_secs(10));
    let gone = format!("{:#}", unreachable.upload(small_payload(), 60).unwrap_err());

    assert_eq!(
        slow,
        "the host may have the file, but sent no link: \
         the host did not answer in time"
    );
    assert!(gone.starts_with("the host could not be reached"));
    assert!(
        [slow, gone]
            .iter()
            .all(|reason| !reason.contains("private") && !reason.contains("127.0.0.1"))
    );
}

/// Nothing was sent to such a host, so it is not one that has the file and says nothing.
#[test]
fn a_host_that_takes_too_long_to_connect_could_not_be_reached() {
    // It takes the connection, and never lets it go on to the host.
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let route = UploadRoute::Socks5(format!("socks5h://{}", proxy.local_addr().unwrap()));
    let target = UploadTarget {
        kind: UploaderKind::Custom,
        custom_url: "http://files.example/upload?key=private".to_owned(),
        ..UploadTarget::default()
    };
    let client = UploadClient::for_target_with_timeouts(
        &target,
        &route,
        UploadTimeouts {
            connect: Duration::from_millis(100),
            silence: Duration::from_secs(10),
        },
    )
    .unwrap();
    let error = client.upload(small_payload(), 60).unwrap_err();
    let told = format!("{error:#}");

    assert!(told.starts_with("the host could not be reached"), "{told}");
    assert!(!told.contains("private"), "{told}");
    assert!(!is_upload_timeout(error.as_ref()));
    assert!(!is_upload_unanswered(error.as_ref()));
}

/// A proxy that lets a client go on with these parts, and then answers in the place of the host.
///
/// It gives back where it was asked to go: the kind of the address, the address, and the port.
fn socks_proxy(parts: &'static [&'static [u8]]) -> (UploadRoute, thread::JoinHandle<Vec<u8>>) {
    const ANSWER: &str = r#"{"data":{"originalName":"a","size":3,"link":"https://files.example/a","deleteLink":""}}"#;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let route = UploadRoute::Socks5(format!("socks5h://{}", listener.local_addr().unwrap()));
    let proxy = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 512];

        stream.set_nodelay(true).unwrap();
        assert_eq!(stream.read(&mut request).unwrap(), 3);
        stream.write_all(&[5, 0]).unwrap();

        let length = stream.read(&mut request).unwrap();

        for part in parts {
            // The client has to see every part on its own.
            thread::sleep(Duration::from_millis(50));
            stream.write_all(part).unwrap();
        }

        if parts.concat().len() == 10 {
            read_upload_request(&stream);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ANSWER}",
                ANSWER.len()
            )
            .unwrap();
        }

        request[3..length].to_vec()
    });

    (route, proxy)
}

fn upload_through(route: &UploadRoute, endpoint: &str) -> Result<UploadReceipt> {
    let target = UploadTarget {
        kind: UploaderKind::Custom,
        custom_url: endpoint.to_owned(),
        ..UploadTarget::default()
    };

    UploadClient::for_target(&target, route)?.upload(small_payload(), 0)
}

#[test]
fn a_proxy_can_send_its_answer_in_parts_but_not_only_a_part_of_it() {
    let (route, proxy) = socks_proxy(&[&[5, 0, 0, 1], &[127, 0], &[0, 1, 0, 80]]);
    let receipt = upload_through(&route, "http://files.example/upload").unwrap();

    assert_eq!(receipt.link, "https://files.example/a");
    // The proxy gets the name, so nobody else is asked for the address behind it.
    assert_eq!(proxy.join().unwrap(), b"\x03\x0dfiles.example\0\x50");

    let (route, proxy) = socks_proxy(&[&[5, 0, 0, 1], &[127, 0]]);
    let error = upload_through(&route, "http://files.example/upload").unwrap_err();

    proxy.join().unwrap();
    assert!(format!("{error:#}").starts_with("the host could not be reached"));
}

#[test]
fn a_proxy_gets_an_ipv6_address_and_not_a_name() {
    let (route, proxy) = socks_proxy(&[&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80]]);

    upload_through(&route, "http://[2001:db8::1]/upload").unwrap();
    assert_eq!(
        proxy.join().unwrap(),
        b"\x04\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x01\0\x50"
    );
}

/// The proxy decides about such an address too, and `ShareR` goes no other way.
#[test]
fn an_address_on_this_computer_is_no_way_around_a_proxy() {
    let host = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = host.local_addr().unwrap().port();
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let route = UploadRoute::Socks5(format!("socks5h://{}", proxy.local_addr().unwrap()));
    let target = UploadTarget {
        custom_url: format!("http://127.0.0.1:{port}/upload"),
        ..UploadTarget::default()
    };
    let asked = thread::spawn(move || {
        let (mut stream, _) = proxy.accept().unwrap();
        let (mut greeting, mut request) = ([0_u8; 3], [0_u8; 10]);

        stream.read_exact(&mut greeting).unwrap();
        stream.write_all(&[5, 0]).unwrap();
        stream.read_exact(&mut request).unwrap();
        // "Connection not allowed by ruleset"
        stream.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        request
    });

    host.set_nonblocking(true).unwrap();
    let client = UploadClient::for_target(&target, &route).unwrap();
    let error = client.upload(small_payload(), 0).unwrap_err();

    assert!(
        error
            .to_string()
            .starts_with("the host could not be reached")
    );
    assert_eq!(&asked.join().unwrap()[4..8], [127, 0, 0, 1]);
    assert_eq!(host.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

/// A host of the user's own can answer with everything that it was sent.
#[test]
fn a_host_that_repeats_the_key_does_not_bring_it_to_the_screen() {
    for (status, prefix) in [("403 Forbidden", ""), ("200 OK", "\"")] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_upload_request(&stream);
            let echo = request
                .lines()
                .find(|line| line.to_ascii_lowercase().starts_with("authorization"))
                .unwrap();
            let answer = format!("{prefix}{echo}{prefix}");
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}", answer.len());

            stream
                .write_all(format!("{head}\r\nConnection: close\r\n\r\n{answer}").as_bytes())
                .unwrap();
        });
        let client = client_for(&endpoint, Some(("Authorization", "Bearer top-secret")));
        let error = client.upload(small_payload(), 0).unwrap_err();
        let told = format!("{error:#}").to_ascii_lowercase();

        server.join().unwrap();
        assert!(told.contains("authorization: (hidden)"), "{told}");
        assert!(!told.contains("top-secret"), "{told}");
    }
}

#[test]
fn response_links_must_be_absolute_http_urls() {
    assert!(web_link("https://files.example/a").is_ok());
    assert!(web_link("file:///tmp/secret").is_err());
    assert!(web_link("javascript:alert(1)").is_err());
    assert!(web_link("/relative").is_err());
}

#[test]
fn a_link_of_a_host_has_no_characters_that_a_terminal_would_run_or_hide() {
    for (answer, link) in [
        (
            "https://files.example/a\ntouch /tmp/x\n",
            "https://files.example/atouch%20/tmp/x",
        ),
        ("https://files.example/a\r\tb", "https://files.example/ab"),
        (
            "https://files.example/\u{202e}gnp.exe",
            "https://files.example/%E2%80%AEgnp.exe",
        ),
        (
            "https://files.example/a?b=\u{1b}[2J#\u{202e} c",
            "https://files.example/a?b=%1B[2J#%E2%80%AE%20c",
        ),
    ] {
        assert_eq!(web_link(answer).unwrap(), link);
    }

    assert!(web_link("https://files\u{202e}.example/a").is_err());
}

#[test]
fn generated_payload_retains_bytes() {
    let payload = UploadPayload::from_bytes(
        vec![1, 2, 3],
        "sample.bin".to_owned(),
        "application/octet-stream".to_owned(),
    );

    assert_eq!(payload.bytes(), Some([1, 2, 3].as_slice()));
}

/// The answer comes in parts, and the host names its length, or not.
#[test]
fn the_answer_of_a_host_is_bounded() {
    const RECEIPT: &str = r#"{"data":{"originalName":"a","size":3,"link":"https://files.example/a","deleteLink":""}}"#;

    for (length, is_named) in [
        (MAX_RESPONSE_BYTES, true),
        (MAX_RESPONSE_BYTES, false),
        (MAX_RESPONSE_BYTES + 1, true),
        (MAX_RESPONSE_BYTES + 1, false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/upload", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let named = if is_named {
                format!("Content-Length: {length}\r\n")
            } else {
                String::new()
            };

            let padding = " ".repeat(length - RECEIPT.len());

            read_upload_request(&mut stream);
            // The client hangs up as soon as it has heard enough.
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\n{named}Connection: close\r\n\r\n{RECEIPT}{padding}"
            );
        });
        let answer = client_for(&endpoint, None).upload(small_payload(), 0);

        server.join().unwrap();

        if length > MAX_RESPONSE_BYTES {
            let error = format!("{:#}", answer.unwrap_err());

            assert!(error.contains("exceeded 65536 bytes"), "{error}");
        } else {
            assert_eq!(answer.unwrap().link, "https://files.example/a");
        }
    }
}

#[test]
fn progress_callback_count_is_bounded_by_percentage() {
    use std::sync::{Arc, Mutex};

    let events = Arc::new(Mutex::new(Vec::new()));
    let captured_events = Arc::clone(&events);
    let source = Cursor::new(vec![0_u8; 1024 * 1024]);
    let mut reader = ProgressReader::new(source, 1024 * 1024, move |done, total| {
        captured_events.lock().unwrap().push((done, total));
    });
    let mut buffer = [0_u8; 1024];

    while reader.read(&mut buffer).unwrap() != 0 {}

    let events = events.lock().unwrap();

    assert!(events.len() <= 101);
    assert_eq!(events.last(), Some(&(1024 * 1024, 1024 * 1024)));
}

#[test]
fn custom_header_validation_rejects_injection() {
    assert!(validate_upload_header("Authorization", "Bearer secret").is_ok());
    assert!(validate_upload_header("", "secret").is_err());
    assert!(validate_upload_header("Authorization\r\nInjected", "secret").is_err());
    assert!(validate_upload_header("Authorization", "secret\r\nInjected: yes").is_err());
    assert!(validate_upload_header("Content-Length", "1").is_err());
    assert!(validate_upload_header("Host", "elsewhere.example").is_err());
    assert!(validate_upload_header("Content-Type", "text/plain").is_err());
    assert!(validate_upload_header("Expect", "100-continue").is_err());
}

#[test]
fn generated_copies_never_replace_an_existing_capture() {
    let directory = tempfile::tempdir().unwrap();
    let mut payload = UploadPayload::from_bytes(
        vec![1, 2, 3],
        "sample.png".to_owned(),
        "image/png".to_owned(),
    );

    let first = payload.save_generated_copy(directory.path()).unwrap();
    let second = payload.save_generated_copy(directory.path()).unwrap();

    assert_eq!(first.file_name().unwrap(), "sample.png");
    assert_eq!(second.file_name().unwrap(), "sample-1.png");
    assert_eq!(std::fs::read(first).unwrap(), [1, 2, 3]);
    assert_eq!(std::fs::read(second).unwrap(), [1, 2, 3]);
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names = std::fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();

    names.sort();
    names
}

/// `ShareR` can end while a capture is written, for example because the computer is shut down.
#[test]
fn a_capture_has_its_name_only_once_it_is_complete() {
    /// Looks into the folder before every read, and breaks off after the last part.
    struct Interrupted {
        folder: PathBuf,
        parts: Vec<u8>,
        seen: mpsc::Sender<Vec<String>>,
    }

    impl Read for Interrupted {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.seen.send(names_in(&self.folder)).unwrap();
            buffer[0] = self
                .parts
                .pop()
                .ok_or_else(|| std::io::Error::from(ErrorKind::StorageFull))?;

            Ok(1)
        }
    }

    impl Seek for Interrupted {
        fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
            Ok(0)
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let (seen, looks) = mpsc::channel();
    let mut payload = UploadPayload::from_reader(
        Interrupted {
            folder: directory.path().to_owned(),
            parts: vec![1, 2],
            seen,
        },
        3,
        "sample.webp".to_owned(),
        "image/webp".to_owned(),
    );

    assert!(payload.save_generated_copy(directory.path()).is_err());
    assert_eq!(
        looks.try_iter().collect::<Vec<_>>(),
        [const { [".sample.webp.part"] }; 3]
    );
    assert_eq!(names_in(directory.path()), [""; 0]);
}

type Save = fn(&mut UploadPayload, &Path) -> anyhow::Result<PathBuf>;

/// A finished recording in the profile, and a folder for captures.
fn recording() -> (tempfile::TempDir, PathBuf, PathBuf, UploadPayload) {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("a1b2c3.recording.webp");
    let captures = profile.path().join("captures");

    std::fs::create_dir(&captures).unwrap();
    std::fs::write(&path, [4, 5, 6]).unwrap();
    let payload = UploadPayload::from_recording(&path, "recording.webp".to_owned()).unwrap();

    (profile, path, captures, payload)
}

#[test]
fn a_recording_is_moved_and_can_still_be_read() {
    let (_profile, path, captures, mut payload) = recording();

    std::fs::write(captures.join("recording.webp"), "another one").unwrap();
    let saved = payload.move_generated(&captures).unwrap();

    assert_eq!(saved, captures.join("recording-1.webp"));
    assert_eq!(std::fs::read(saved).unwrap(), [4, 5, 6]);
    assert!(!path.exists());

    let copy = payload.save_generated_copy(&captures).unwrap();

    assert_eq!(std::fs::read(copy).unwrap(), [4, 5, 6]);
    assert_eq!(
        names_in(&captures),
        ["recording-1.webp", "recording-2.webp", "recording.webp"]
    );
}

/// Whoever finds the saved file can work with it at once. The host must not get any of that.
#[test]
fn a_change_to_the_saved_copy_of_a_recording_does_not_reach_its_upload() {
    let (profile, path, captures, mut payload) = recording();
    let saved = payload.save_generated_copy(&captures).unwrap();

    assert!(!payload.outlives_program());
    std::fs::write(saved, [7, 8, 9]).unwrap();
    let sent = payload.move_generated(profile.path()).unwrap();

    assert_eq!(std::fs::read(sent).unwrap(), [4, 5, 6]);
    // Some drives of Windows keep the name for as long as somebody reads the file.
    drop(payload);
    assert!(!path.exists(), "another start would save it once more");
}

/// The last session has ended while this recording was copied.
///
/// Meanwhile another computer copies one with the same name into the same folder.
#[test]
fn what_an_interrupted_copy_has_left_is_replaced_and_nothing_else() {
    let others = [".d4e5f6.recording.webp.part", ".recording.webp.part"];
    let [copy, moved]: [Save; 2] = [
        UploadPayload::save_generated_copy,
        UploadPayload::move_generated,
    ];

    for (save, is_elsewhere) in [(copy, false), (moved, false), (moved, true)] {
        let (_profile, path, captures, mut payload) = recording();

        if is_elsewhere {
            // Like a recording on another drive, this one cannot be moved.
            std::fs::rename(&path, path.with_file_name("elsewhere")).unwrap();
        }

        for name in others.iter().chain(&[".a1b2c3.recording.webp.part"]) {
            std::fs::write(captures.join(name), "half of it").unwrap();
        }

        let saved = save(&mut payload, &captures).unwrap();

        assert_eq!(std::fs::read(saved).unwrap(), [4, 5, 6]);
        assert_eq!(
            names_in(&captures),
            [others[0], others[1], "recording.webp"]
        );

        for name in others {
            assert_eq!(std::fs::read(captures.join(name)).unwrap(), b"half of it");
        }
    }
}

#[test]
fn a_recording_stays_in_the_profile_until_a_folder_has_it() {
    let (profile, path, captures, mut payload) = recording();
    let not_a_folder = profile.path().join("a file");

    std::fs::write(&not_a_folder, "").unwrap();
    assert!(payload.save_generated_copy(&not_a_folder).is_err());
    assert!(payload.move_generated(&not_a_folder).is_err());
    assert!(path.exists());

    let mut second = payload.share().unwrap();

    drop(payload);
    assert!(path.exists());
    second.move_generated(&captures).unwrap();
    assert!(!path.exists());
}

/// A full drive in the network takes every byte, and tells only afterwards that it has no room.
#[test]
fn a_capture_that_the_drive_did_not_take_is_kept_for_another_folder() {
    let (_profile, path, captures, recording) = recording();
    let refuge = tempfile::tempdir().unwrap();
    let screenshot = UploadPayload::from_bytes(
        vec![4, 5, 6],
        "screenshot.png".to_owned(),
        "image/png".to_owned(),
    );

    for mut payload in [screenshot, recording] {
        let refusal = payload
            .save_generated(&captures, false, |file| {
                // Before the last byte the drive cannot know whether it has room for all of them.
                assert_eq!(file.metadata()?.len(), 3);

                Err(ErrorKind::StorageFull.into())
            })
            .unwrap_err();

        assert_eq!(
            refusal
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind),
            Some(ErrorKind::StorageFull)
        );
        assert_eq!(names_in(&captures), [""; 0]);
        assert!(path.exists());

        let saved = payload.save_generated_copy(refuge.path()).unwrap();

        assert_eq!(std::fs::read(saved).unwrap(), [4, 5, 6]);
    }

    assert!(!path.exists());
    assert_eq!(
        names_in(refuge.path()),
        ["recording.webp", "screenshot.png"]
    );
}

#[test]
fn a_recording_that_is_moved_is_not_written_again() {
    let (_profile, path, captures, mut payload) = recording();
    let saved = payload
        .save_generated(&captures, true, |_| unreachable!("nothing was written"))
        .unwrap();

    assert_eq!(std::fs::read(saved).unwrap(), [4, 5, 6]);
    assert!(!path.exists());
}

/// Windows shares its drives with administrators, so one of this computer can be a network drive.
#[cfg(windows)]
#[test]
fn a_network_drive_takes_captures_and_gives_up_recordings() {
    let ways: [Save; 2] = [
        UploadPayload::save_generated_copy,
        UploadPayload::move_generated,
    ];

    for save in ways {
        let (_profile, path, captures, _) = recording();
        let [path, captures] = [path, captures].map(|path| {
            let shared = path.display().to_string().replacen(':', "$", 1);

            PathBuf::from(format!(r"\\localhost\{shared}"))
        });

        // Not everybody who works on ShareR is an administrator.
        if !captures.is_dir() {
            return;
        }

        std::fs::write(captures.join("recording.webp"), "another one").unwrap();
        let mut payload = UploadPayload::from_recording(&path, "recording.webp".into()).unwrap();
        let saved = save(&mut payload, &captures).unwrap();

        assert_eq!(saved, captures.join("recording-1.webp"));
        assert_eq!(std::fs::read(saved).unwrap(), [4, 5, 6]);
        assert_eq!(names_in(&captures), ["recording-1.webp", "recording.webp"]);
        // Some drives of Windows keep the name for as long as somebody reads the file.
        drop(payload);
        assert!(!path.exists());
    }
}

/// Such a drive has told of every error that it knows when the bytes were written.
#[cfg(unix)]
#[test]
fn a_drive_that_does_not_know_the_question_has_taken_everything() {
    use std::os::fd::OwnedFd;

    let (_reader, writer) = std::io::pipe().unwrap();
    let unknown = File::from_std(OwnedFd::from(writer).into());

    assert!(rustix::fs::fsync(&unknown).is_err());
    assert!(HAND_OVER(&unknown).is_ok());
}

/// Linux always refuses the question for a file that was opened only for its name.
#[cfg(target_os = "linux")]
#[test]
fn a_drive_that_refuses_the_question_is_heard() {
    use rustix::fs::{Mode, OFlags};

    let place = rustix::fs::open("/", OFlags::PATH, Mode::empty()).unwrap();

    assert!(HAND_OVER(&File::from_std(place.into())).is_err());
}

/// The folder can be open to everybody, and a screen can show anything.
#[cfg(unix)]
#[test]
fn a_saved_capture_can_only_be_read_by_its_owner() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = tempfile::tempdir().unwrap();
    let mut payload =
        UploadPayload::from_bytes(vec![1], "sample.png".to_owned(), "image/png".to_owned());
    let path = payload.save_generated_copy(directory.path()).unwrap();
    let mode = std::fs::metadata(path).unwrap().permissions().mode();

    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn generated_file_payload_can_be_stored_after_its_source_is_removed() {
    let source_directory = tempfile::tempdir().unwrap();
    let source = source_directory.path().join("capture.png");

    std::fs::write(&source, [1, 2, 3]).unwrap();

    let mut payload = UploadPayload::from_generated_path(&source).unwrap();

    drop(source_directory);

    let output_directory = tempfile::tempdir().unwrap();
    let output = payload
        .save_generated_copy(output_directory.path())
        .unwrap();

    assert_eq!(std::fs::read(output).unwrap(), [1, 2, 3]);
}

#[test]
fn generated_reader_is_rewound_after_each_local_copy() {
    let directory = tempfile::tempdir().unwrap();
    let mut payload = UploadPayload::from_reader(
        Cursor::new(vec![4, 5, 6]),
        3,
        "sample.webp".to_owned(),
        "image/webp".to_owned(),
    );

    let first = payload.save_generated_copy(directory.path()).unwrap();
    let second = payload.save_generated_copy(directory.path()).unwrap();

    assert_eq!(std::fs::read(first).unwrap(), [4, 5, 6]);
    assert_eq!(std::fs::read(second).unwrap(), [4, 5, 6]);
}

/// The host answers with nothing but a link, so the record gets what the host has published.
#[test]
fn a_receipt_without_an_end_says_what_the_host_promises() {
    for (kind, words) in [
        (UploaderKind::Litterbox, "12 hours (requested)"),
        (UploaderKind::Catbox, "2 years without access"),
    ] {
        let target = UploadTarget {
            kind,
            litterbox_retention: LitterboxRetention::TwelveHours,
            ..UploadTarget::default()
        };
        let client = UploadClient::for_target(&target, &UploadRoute::Direct).unwrap();
        let receipt = client
            .receipt(
                b"https://files.example/capture.png",
                providers::ResponseMetadata {
                    filename: "capture.png".to_owned(),
                    size_bytes: 42,
                },
            )
            .unwrap();

        assert_eq!(receipt.expires_at, words);
    }
}

#[test]
fn a_deletion_link_is_no_public_link() {
    let client = client_for("https://files.example/upload", None);
    let receipt = |link: &str, delete_link: &str| {
        let body = format!(
            r#"{{"data":{{"originalName":"a.png","size":3,"link":"{link}","deleteLink":"{delete_link}","expiresAt":"Until {delete_link} is opened"}}}}"#
        );

        client.receipt(
            body.as_bytes(),
            providers::ResponseMetadata {
                filename: "a.png".to_owned(),
                size_bytes: 3,
            },
        )
    };
    let deletion = "https://files.example:443/d/fake-token";
    let transfer = Transfer::default();

    transfer.sent();
    let error = receipt("https://files.example/d/fake-token", deletion).unwrap_err();
    let error = transfer.explained(client.without_echo(error, b""));

    assert!(is_upload_unanswered(error.as_ref()));
    assert_eq!(
        Explanation::of(error.as_ref()),
        Explanation {
            words: "the host has the file, but its only link would also delete it".to_owned(),
            details: None,
        }
    );

    let receipt = receipt("https://files.example/a.png", deletion).unwrap();

    assert_eq!(receipt.link, "https://files.example/a.png");
    assert_eq!(receipt.delete_url, "https://files.example/d/fake-token");
    assert!(!receipt.expires_at.contains("fake-token"));
}

/// A parser quotes the part of an answer that it does not expect.
#[test]
fn an_answer_that_cannot_be_read_does_not_tell_its_deletion_link() {
    let body = br#"{"deleteLink":"https://files.example/d/fake-token","data":"https:\/\/files.example\/d\/fake-token"}"#;
    let client = client_for("https://files.example/upload", None);
    let error = client
        .receipt(
            body,
            providers::ResponseMetadata {
                filename: "a.png".to_owned(),
                size_bytes: 3,
            },
        )
        .unwrap_err();

    assert!(format!("{error:#}").contains("fake-token"));
    let told = client.without_echo(error, body).to_string();

    assert!(told.contains(r#""(hidden)""#), "{told}");
    assert!(!told.contains("fake-token"), "{told}");
}

/// The address of an ordinary page answers as well, and it can have hundreds of links.
#[test]
fn a_page_with_too_many_links_is_told_in_our_own_words() {
    let links = (0..100)
        .map(|index| format!("<a href='https://files.example/{index}'>Remove</a>"))
        .collect::<Vec<_>>()
        .concat();
    let client = client_for("https://files.example/upload", None);
    let told = |body: &str| {
        let error = client
            .receipt(
                body.as_bytes(),
                providers::ResponseMetadata {
                    filename: "a.png".to_owned(),
                    size_bytes: 3,
                },
            )
            .unwrap_err();

        client.without_echo(error, body.as_bytes()).to_string()
    };

    assert_eq!(told(&links), "uploader returned invalid JSON");
    // This is where a parser quotes the answer.
    assert_eq!(
        told(&serde_json::json!({ "data": links }).to_string()),
        "uploader returned invalid JSON"
    );
}
