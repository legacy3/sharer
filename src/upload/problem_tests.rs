use super::*;

fn target() -> UploadTarget {
    let mut target = UploadTarget {
        kind: UploaderKind::Custom,
        custom_url: "https://user:open-sesame@files.example/up?key=in-the-address".to_owned(),
        ..UploadTarget::default()
    };

    target
        .authorize_custom_header("Authorization", "Bearer top-secret")
        .unwrap();
    target
}

fn explained(target: &UploadTarget, status: StatusCode, answer: &str) -> Explanation {
    Explanation::of(target.refused(status, answer.as_bytes()).as_ref())
}

#[test]
fn a_refusal_says_what_helps_and_keeps_the_answer_apart() {
    let open = UploadTarget::default();
    let account = UploadTarget {
        kind: UploaderKind::Imgur,
        ..target()
    };

    for (target, status, words) in [
        (
            &account,
            StatusCode::UNAUTHORIZED,
            "the host did not accept your key",
        ),
        (
            &account,
            StatusCode::FORBIDDEN,
            "the host did not accept your key",
        ),
        (&open, StatusCode::UNAUTHORIZED, "the host asks for a key"),
        (&open, StatusCode::FORBIDDEN, "the host refused the upload"),
        (
            &open,
            StatusCode::PAYLOAD_TOO_LARGE,
            "the file is too large for this host",
        ),
        (
            &open,
            StatusCode::BAD_GATEWAY,
            "the host has a problem, try again later",
        ),
        (
            &open,
            StatusCode::NOT_FOUND,
            "the host does not take uploads at this address",
        ),
        (
            &open,
            StatusCode::FOUND,
            "the host does not take uploads at this address",
        ),
    ] {
        let told = explained(target, status, "");
        let details = told.details.unwrap();

        assert_eq!(told.words, words);
        assert!(
            details.starts_with(&format!("HTTP {}: ", status.as_u16())),
            "{details}"
        );
    }
}

/// The header stays in the settings for the own server, and no other host ever gets it.
#[test]
fn a_host_that_gets_no_key_refuses_none() {
    for (kind, takes_key) in [
        (UploaderKind::Custom, true),
        (UploaderKind::Imgur, true),
        (UploaderKind::ImgFish, false),
        (UploaderKind::Catbox, false),
        (UploaderKind::Litterbox, false),
    ] {
        let host = UploadTarget { kind, ..target() };
        let error = host.refused(StatusCode::FORBIDDEN, b"");

        assert_eq!(is_key_refused(error.as_ref()), takes_key, "{kind:?}");
    }
}

#[test]
fn one_plain_sentence_of_the_host_is_told_at_once() {
    let told = |answer| {
        explained(
            &UploadTarget::default(),
            StatusCode::UNPROCESSABLE_ENTITY,
            answer,
        )
        .words
    };

    assert_eq!(
        told("Only pictures are allowed."),
        "the host refused the upload: Only pictures are allowed."
    );
    assert_eq!(
        told(r#"{"success":false,"data":{"error":"Only pictures are allowed."}}"#),
        "the host refused the upload: Only pictures are allowed."
    );
    assert_eq!(
        told(r#"{"error":"File type not allowed"}"#),
        "the host refused the upload: File type not allowed"
    );
    assert_eq!(told(r#"{"code":17}"#), "the host refused the upload");
}

#[test]
fn litterbox_gets_the_blame_for_a_file_that_it_misses() {
    let own_words = "Litterbox did not accept the file, try again later";
    let missed = StatusCode::PRECONDITION_FAILED;

    for (kind, status, answer, words) in [
        (UploaderKind::Litterbox, missed, "No file!", own_words),
        (UploaderKind::Litterbox, missed, " No  file!\r\n", own_words),
        (
            UploaderKind::Litterbox,
            missed,
            "Wrong album!",
            "the host refused the upload: Wrong album!",
        ),
        (
            UploaderKind::Litterbox,
            StatusCode::INTERNAL_SERVER_ERROR,
            "No file!",
            "the host has a problem, try again later",
        ),
        (
            UploaderKind::Custom,
            missed,
            "No file!",
            "the host refused the upload: No file!",
        ),
    ] {
        let target = UploadTarget {
            kind,
            ..UploadTarget::default()
        };
        let answered = answer.split_whitespace().collect::<Vec<_>>().join(" ");

        assert_eq!(
            explained(&target, status, answer),
            Explanation {
                words: words.to_owned(),
                details: Some(format!("HTTP {}: {answered}", status.as_u16())),
            }
        );
    }
}

#[test]
fn a_web_page_is_reduced_to_its_text() {
    let page = "<!DOCTYPE html>\n<html><head><title>502 Bad Gateway</title>\
                <style>body { color: red }</style></head>\
                <body><h1>Bad  Gateway</h1><script>if (a < b) { x() }</script></body></html>";
    let told = explained(&UploadTarget::default(), StatusCode::BAD_GATEWAY, page);

    assert_eq!(
        told.details.as_deref(),
        Some("HTTP 502: 502 Bad Gateway Bad Gateway")
    );
}

#[test]
fn a_long_answer_is_cut_between_letters() {
    let told = explained(
        &UploadTarget::default(),
        StatusCode::BAD_REQUEST,
        &"\u{e9}".repeat(MAX_DETAIL + 1),
    );

    assert_eq!(
        told.details.unwrap().chars().count(),
        "HTTP 400: ".len() + MAX_DETAIL
    );
}

#[test]
fn secrets_that_a_host_sends_back_are_hidden() {
    let echo = "Bearer top-secret, top-secret, open-sesame, and in-the-address: \
                Authorization is wrong";
    let told = explained(&target(), StatusCode::FORBIDDEN, echo);

    assert_eq!(
        told.details.as_deref(),
        Some(
            "HTTP 403: (hidden), (hidden), (hidden), and (hidden): \
             Authorization is wrong"
        )
    );

    let account = UploadTarget {
        kind: UploaderKind::Pixeldrain,
        credential: "a\"key".to_owned(),
        ..UploadTarget::default()
    };

    // The host has got it encoded, and answers in JSON.
    assert_eq!(
        account.without_secrets(r#"{"key":"a\"key","sent":"Basic OmEia2V5"}"#),
        r#"{"key":"(hidden)","sent":"(hidden)"}"#
    );
}

#[test]
fn another_error_stays_whole() {
    let error = anyhow::anyhow!("no space left").context("failed to read the file");

    assert_eq!(
        Explanation::of(error.as_ref()),
        Explanation {
            words: "failed to read the file: no space left".to_owned(),
            details: None,
        }
    );
}
