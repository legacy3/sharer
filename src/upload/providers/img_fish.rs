use std::path::Path;

use anyhow::{Context, Result};
use reqwest::{
    Url,
    header::{ACCEPT, HeaderMap, HeaderValue},
};
use serde_json::Value;

use super::{Provider, ResponseMetadata};
use crate::upload::{
    UploadPayload, UploadReceipt, UploadTarget, parse_uploader_url,
    transfer::{Rejected, Unanswered},
};

const UPLOAD_URL: &str = "https://img.fish/up";
/// Whoever opens an address below this deletes a file.
const DELETION_PATH: &str = "/destroy/";
/// All that the documentation of the host names.
const EXTENSIONS: [&str; 29] = [
    "png", "jpeg", "jpg", "gif", "bmp", "tiff", "mp4", "flac", "mp3", "aac", "wav", "ogg", "opus",
    "avif", "jxl", "ico", "webm", "webp", "mkv", "m4a", "svg", "raw", "arw", "dng", "heif", "heic",
    "tga", "mov", "mka",
];
/// The documentation says 95 MB, which can mean less than this. The host decides about the rest.
const MAX_BYTES: u64 = 95 * 1024 * 1024;

#[derive(Debug)]
pub(super) struct ImgFish;

/// Refuse what the host never takes, before all of it is sent for nothing.
pub(super) fn validate(payload: &UploadPayload) -> Result<()> {
    let is_taken = extension(&payload.filename)
        .is_some_and(|extension| EXTENSIONS.contains(&extension.as_str()));

    anyhow::ensure!(
        is_taken,
        "only images, videos, and sound in common formats can go to img.fish; choose another \
         host for this file format"
    );
    anyhow::ensure!(
        payload.len() <= MAX_BYTES,
        "only files up to 95 MB can go to img.fish; choose another host for this file"
    );
    Ok(())
}

/// The host shows this name to everybody with the link, and only needs the format.
pub(super) fn neutral_name(filename: &str) -> String {
    extension(filename).map_or_else(
        || "file".to_owned(),
        |extension| format!("file.{extension}"),
    )
}

impl Provider for ImgFish {
    const NAME: &'static str = "img.fish";
    const FIELD: &'static str = "file";

    fn endpoint(_target: &UploadTarget, _lifetime_seconds: u32) -> Result<Url> {
        parse_uploader_url(UPLOAD_URL)
    }

    fn headers(_target: &UploadTarget) -> Result<HeaderMap> {
        let mut headers = HeaderMap::with_capacity(1);

        // With anything else the host answers with a page.
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        Ok(headers)
    }

    fn parse(
        body: &[u8],
        _target: &UploadTarget,
        metadata: ResponseMetadata,
    ) -> Result<UploadReceipt> {
        let answer: Value =
            serde_json::from_slice(body).context("the answer of img.fish is invalid JSON")?;
        let link = answer["link"]
            .as_str()
            .filter(|link| !link.is_empty())
            .context(Rejected("the answer of img.fish has no upload link"))?;

        let address = on_host(link).context("the answer of img.fish has an unexpected link")?;

        anyhow::ensure!(
            !address.path().starts_with(DELETION_PATH),
            Unanswered::OnlyDeletionLink
        );
        Ok(UploadReceipt {
            original_name: metadata.filename,
            size_bytes: metadata.size_bytes,
            link: link.to_owned(),
            // The file is public by now. Its link counts more than a way to delete it.
            delete_url: answer["destroy"]
                .as_str()
                .filter(|link| on_host(link).is_some())
                .unwrap_or_default()
                .to_owned(),
            expires_at: String::new(),
        })
    }
}

fn extension(filename: &str) -> Option<String> {
    let extension = Path::new(filename).extension()?.to_str()?;

    Some(extension.to_ascii_lowercase())
}

/// The address behind a link, if it leads to the host.
///
/// The origin alone does not tell that: a `blob:` address has the one of the site that made it.
fn on_host(link: &str) -> Option<Url> {
    let host = Url::parse(UPLOAD_URL).ok()?;

    Url::parse(link)
        .ok()
        .filter(|link| link.scheme() == host.scheme() && link.origin() == host.origin())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upload::{is_upload_unanswered, providers::tests::form_body};
    use reqwest::multipart;

    const LINK: &str = "https://img.fish/Ab12Cd34.png";
    const DELETION: &str = "https://img.fish/destroy/fake-token";

    #[test]
    fn anonymous_request_asks_for_json_and_sends_no_credential() {
        let target = UploadTarget {
            credential: "must-not-leak".to_owned(),
            header_name: "X-Api-Key".to_owned(),
            header_value: "must-not-leak".to_owned(),
            ..UploadTarget::default()
        };
        let headers = ImgFish::headers(&target).unwrap();
        let body = form_body(ImgFish::form(multipart::Part::text("capture"), &target));

        // No lifetime either: the host knows none.
        assert_eq!(ImgFish::endpoint(&target, 60).unwrap().as_str(), UPLOAD_URL);
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[ACCEPT], "application/json");
        assert!(body.contains("name=\"file\"\r\n\r\ncapture\r\n"));
        assert_eq!(body.matches("Content-Disposition").count(), 1);
        assert!(!body.contains("must-not-leak"));
    }

    #[test]
    fn the_file_and_deletion_links_are_read() {
        let receipt = parse(&answer(LINK, DELETION)).unwrap();

        assert_eq!(receipt.link, LINK);
        assert_eq!(receipt.delete_url, DELETION);
        assert_eq!(receipt.original_name, "Holiday plan.png");
        assert_eq!(receipt.expires_at, "");
    }

    /// Without it the file could be public and nobody would know where.
    #[test]
    fn an_odd_deletion_link_does_not_lose_the_link() {
        for body in [
            format!(r#"{{"link":"{LINK}"}}"#),
            format!(r#"{{"link":"{LINK}","destroy":null}}"#),
            format!(r#"{{"link":"{LINK}","destroy":{{"url":"{DELETION}"}}}}"#),
            answer(LINK, ""),
            answer(LINK, "fake-token"),
            answer(LINK, "http://img.fish/destroy/fake-token"),
            answer(LINK, "https://files.example/destroy/fake-token"),
            answer(LINK, "blob:https://img.fish/destroy/fake-token"),
        ] {
            let receipt = parse(&body).unwrap();

            assert_eq!(receipt.link, LINK, "{body}");
            assert_eq!(receipt.delete_url, "", "{body}");
        }
    }

    /// The host has the file, and whoever gets this link could delete it.
    #[test]
    fn a_deletion_link_is_never_the_public_link() {
        for body in [
            format!(r#"{{"link":"{DELETION}"}}"#),
            answer(DELETION, ""),
            answer(DELETION, LINK),
            answer(DELETION, "https://img.fish/destroy/another-token"),
            answer("https://img.fish:443/destroy/fake-token", DELETION),
        ] {
            let error = parse(&body).unwrap_err();

            assert!(is_upload_unanswered(error.as_ref()), "{body}");
            assert!(!format!("{error:#}").contains("fake-token"), "{error:#}");
        }
    }

    #[test]
    fn an_answer_without_a_link_is_a_refusal() {
        for body in [
            r#"{"error":"File type not allowed"}"#,
            r#"{"link":""}"#,
            r#"{"link":7}"#,
            "[]",
        ] {
            assert!(parse(body).unwrap_err().is::<Rejected>(), "{body}");
        }
    }

    /// It has the file, and only its link is unknown.
    #[test]
    fn a_page_or_a_link_elsewhere_is_no_refusal() {
        for body in [
            "<!DOCTYPE html><title>img.fish</title>".to_owned(),
            answer("http://img.fish/Ab12Cd34.png", DELETION),
            answer("https://img.fish:8443/Ab12Cd34.png", DELETION),
            answer("https://img.fish.example/Ab12Cd34.png", DELETION),
            answer("https://cdn.img.fish/Ab12Cd34.png", DELETION),
            answer("/Ab12Cd34.png", DELETION),
        ] {
            assert!(!parse(&body).unwrap_err().is::<Rejected>(), "{body}");
        }
    }

    #[test]
    fn only_documented_formats_are_sent() {
        for name in ["a.png", "A.PNG", "b.c.Mp4", "holiday.webm", "sound.FLAC"] {
            assert!(validate(&file(name, 1)).is_ok(), "{name}");
        }

        for name in ["notes.txt", "a.png.zip", "report.PDF", "png", ".png", "a."] {
            let error = validate(&file(name, 1)).unwrap_err().to_string();

            assert!(error.contains("choose another host"), "{name}: {error}");
        }
    }

    #[test]
    fn a_file_that_is_surely_too_large_is_not_sent() {
        assert!(validate(&file("a.mp4", 99_614_720)).is_ok());

        let error = validate(&file("a.mp4", 99_614_721)).unwrap_err();

        assert!(error.to_string().contains("up to 95 MB"), "{error}");
    }

    /// The app begins an error with a capital letter, and "Img.fish" is not its name.
    #[test]
    fn no_error_begins_with_the_name_of_the_host() {
        for error in [
            validate(&file("notes.txt", 1)).unwrap_err(),
            validate(&file("a.mp4", MAX_BYTES + 1)).unwrap_err(),
            parse("<!DOCTYPE html>").unwrap_err(),
            parse("[]").unwrap_err(),
            parse(&answer("/Ab12Cd34.png", DELETION)).unwrap_err(),
        ] {
            let error = error.to_string();

            assert!(error.contains(ImgFish::NAME), "{error}");
            assert!(!error.starts_with(ImgFish::NAME), "{error}");
        }
    }

    #[test]
    fn the_host_gets_to_know_only_the_format() {
        for (name, sent) in [
            ("Holiday plan.png", "file.png"),
            ("Letter to Jane.v2.JPEG", "file.jpeg"),
            ("screenshot-hdr.jpg", "file.jpg"),
            ("notes", "file"),
        ] {
            assert_eq!(neutral_name(name), sent);
        }
    }

    /// Says how large it is, and holds nothing.
    fn file(name: &str, length: u64) -> UploadPayload {
        UploadPayload::from_reader(
            std::io::empty(),
            length,
            name.to_owned(),
            "application/octet-stream".to_owned(),
        )
    }

    fn answer(link: &str, deletion: &str) -> String {
        format!(r#"{{"link":"{link}","destroy":"{deletion}"}}"#)
    }

    fn parse(body: &str) -> Result<UploadReceipt> {
        ImgFish::parse(
            body.as_bytes(),
            &UploadTarget::default(),
            ResponseMetadata {
                filename: "Holiday plan.png".to_owned(),
                size_bytes: 42,
            },
        )
    }
}
