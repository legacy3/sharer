//! Why an upload did not lead to a link, in plain words.
//!
//! What a host or a library writes is technical, and often a whole page.
//! So an error begins with words of `ShareR`, and everything else is a cause of it.

use std::error::Error as StdError;

use reqwest::StatusCode;
use serde_json::Value;

use super::{
    MetadataStays, UploadTarget, UploaderKind,
    secrets::{HIDDEN, hide_deletions},
    transfer::{Unanswered, error_chain},
};

/// What is kept of an answer, in letters.
const MAX_DETAIL: usize = 300;
/// An answer in one short sentence is worth reading at once.
const MAX_SENTENCE: usize = 90;
/// Fields in which hosts explain themselves.
const EXPLANATIONS: [&str; 6] = [
    "error",
    "message",
    "description",
    "detail",
    "reason",
    "errors",
];

/// What kind of problem it was, as far as it changes what helps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    /// Nobody has answered in time.
    Silent,
    /// The host wants another key, or one at all.
    Key,
    Other,
}

/// An upload that has ended without a link, in plain words.
#[derive(Debug, thiserror::Error)]
#[error("{words}")]
pub(super) struct UploadProblem {
    pub kind: Kind,
    pub words: String,
    #[source]
    pub details: Option<Details>,
}

/// What a host or a library wrote.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(super) struct Details(pub String);

/// An error in plain words, apart from what only helps to find its cause.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Explanation {
    pub words: String,
    pub details: Option<String>,
}

impl Explanation {
    /// Take an error apart that begins with words for the user. Any other error stays whole.
    #[must_use]
    pub fn of(error: &(dyn StdError + 'static)) -> Self {
        let mut causes = error_chain(error).skip_while(|cause| {
            !cause.is::<UploadProblem>()
                && !cause.is::<Unanswered>()
                && !cause.is::<MetadataStays>()
        });
        let words = causes.next().map(ToString::to_string);

        Self {
            details: words.is_some().then(|| joined(causes)).flatten(),
            words: words
                .or_else(|| joined(error_chain(error)))
                .unwrap_or_default(),
        }
    }
}

/// Return whether the host has refused the key, or asks for one.
#[must_use]
pub fn is_key_refused(error: &(dyn StdError + 'static)) -> bool {
    is_kind(error, Kind::Key)
}

/// Return whether an upload error was caused by a request or response timeout.
#[must_use]
pub fn is_upload_timeout(error: &(dyn StdError + 'static)) -> bool {
    is_kind(error, Kind::Silent)
}

fn joined<'a>(causes: impl Iterator<Item = &'a (dyn StdError + 'static)>) -> Option<String> {
    let causes = causes.map(ToString::to_string).collect::<Vec<_>>();

    (!causes.is_empty()).then(|| causes.join(": "))
}

fn is_kind(error: &(dyn StdError + 'static), kind: Kind) -> bool {
    error_chain(error).any(|cause| {
        cause
            .downcast_ref::<UploadProblem>()
            .is_some_and(|problem| problem.kind == kind)
    })
}

impl UploadTarget {
    /// Explain an answer other than success.
    pub(super) fn refused(&self, status: StatusCode, answer: &[u8]) -> anyhow::Error {
        let details = self.answered(status, answer);
        let answer = self.readable(&String::from_utf8_lossy(answer));
        let (kind, words) = self.words_for(status, &answer);

        UploadProblem {
            kind,
            words,
            details: Some(details),
        }
        .into()
    }

    /// Such an answer alone, without words about what helps.
    pub(super) fn answered(&self, status: StatusCode, answer: &[u8]) -> Details {
        let answer = self.readable(&String::from_utf8_lossy(answer));
        let code = status.as_u16();
        let answer = if answer.is_empty() {
            status.canonical_reason().unwrap_or("no reason given")
        } else {
            &answer
        };

        Details(format!("HTTP {code}: {answer}"))
    }

    /// Whether the host gets something that it can refuse as a key.
    ///
    /// The settings keep the header of the own server while another host is chosen.
    fn sends_key(&self) -> bool {
        if self.kind == UploaderKind::Custom {
            !self.header_name.is_empty()
        } else {
            self.kind.requires_credential()
        }
    }

    fn words_for(&self, status: StatusCode, answer: &str) -> (Kind, String) {
        let has_key = self.sends_key();
        let words = match status {
            StatusCode::UNAUTHORIZED | StatusCode::PROXY_AUTHENTICATION_REQUIRED if !has_key => {
                return (Kind::Key, "the host asks for a key".to_owned());
            }

            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if has_key => {
                return (Kind::Key, "the host did not accept your key".to_owned());
            }

            StatusCode::PAYLOAD_TOO_LARGE => "the file is too large for this host",

            StatusCode::TOO_MANY_REQUESTS => {
                "the host takes no more uploads right now, try again later"
            }

            _ if status.is_redirection() || matches!(status.as_u16(), 404 | 405 | 410) => {
                "the host does not take uploads at this address"
            }

            status if status.is_server_error() => "the host has a problem, try again later",

            // Litterbox says this about whole files too, and ShareR would seem to have sent none.
            StatusCode::PRECONDITION_FAILED
                if self.kind == UploaderKind::Litterbox && answer == "No file!" =>
            {
                "Litterbox did not accept the file, try again later"
            }

            _ if is_sentence(answer) => {
                return (
                    Kind::Other,
                    format!("the host refused the upload: {answer}"),
                );
            }

            _ => "the host refused the upload",
        };

        (Kind::Other, words.to_owned())
    }

    /// The readable part of an answer, without secrets, on one line, and not endless.
    fn readable(&self, answer: &str) -> String {
        let answer = answer.trim();
        let text = if let Ok(mut answer) = serde_json::from_str::<Value>(answer) {
            let Some(deletions) = hide_deletions(&mut answer) else {
                return HIDDEN.to_owned();
            };
            let text = explanation(&answer).unwrap_or_else(|| answer.to_string());

            self.without_keys(&text, &deletions)
        } else {
            // A secret can look like markup.
            without_markup(&self.without_secrets(answer))
        };
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");

        words
            .char_indices()
            .nth(MAX_DETAIL)
            .map_or(words.as_str(), |(end, _)| &words[..end])
            .to_owned()
    }
}

/// Something that a person has written to be read by another one.
fn is_sentence(answer: &str) -> bool {
    !answer.is_empty()
        && answer.chars().count() <= MAX_SENTENCE
        && !answer.contains(['{', '}', '<', '>'])
        && answer.contains(' ')
}

/// The first text in a field that explains something.
fn explanation(answer: &Value) -> Option<String> {
    // The one that is read next lies at the end.
    let mut unread = vec![answer];

    while let Some(value) = unread.pop() {
        match value {
            Value::String(text) if !text.trim().is_empty() => return Some(text.clone()),

            Value::Array(values) => unread.extend(values.iter().rev()),

            Value::Object(fields) => {
                let others = fields.iter().filter(|(name, value)| {
                    value.is_object() && !EXPLANATIONS.contains(&name.as_str())
                });

                unread.extend(others.map(|(_, value)| value));
                unread.extend(
                    EXPLANATIONS
                        .iter()
                        .rev()
                        .filter_map(|name| fields.get(*name)),
                );
            }

            _ => {}
        }
    }

    None
}

/// The text of a web page. Anything else comes back as it is.
fn without_markup(answer: &str) -> String {
    if !answer.starts_with('<') {
        return answer.to_owned();
    }

    let mut text = String::new();
    let mut rest = answer;

    while let Some((before, tag)) = rest.split_once('<') {
        text.push_str(before);
        text.push(' ');
        let name = tag.trim_start().to_ascii_lowercase();
        // Neither of them has anything to read.
        let end = ["script", "style"]
            .into_iter()
            .find(|unread| name.starts_with(unread))
            .and_then(|unread| {
                let end = tag.to_ascii_lowercase().find(&format!("</{unread}"))?;

                tag.get(end..)
            })
            .unwrap_or(tag);

        rest = end.split_once('>').map_or("", |(_, after)| after);
    }

    text.push_str(rest);
    text
}

#[cfg(test)]
mod tests {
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

        for (target, status, words) in [
            (
                &target(),
                StatusCode::UNAUTHORIZED,
                "the host did not accept your key",
            ),
            (
                &target(),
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
}
