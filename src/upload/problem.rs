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
    /// The host wants another key or login, or one at all.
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

impl Details {
    /// An answer in its readable form.
    fn of(status: StatusCode, answer: &str) -> Self {
        let code = status.as_u16();
        let answer = if answer.is_empty() {
            status.canonical_reason().unwrap_or("no reason given")
        } else {
            answer
        };

        Self(format!("HTTP {code}: {answer}"))
    }
}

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

/// Return whether the host has refused the key or login, or asks for one.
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
        let answer = self.readable(answer);
        let (kind, words) = self.words_for(status, &answer);

        UploadProblem {
            kind,
            words,
            details: Some(Details::of(status, &answer)),
        }
        .into()
    }

    /// Such an answer alone, without words about what helps.
    pub(super) fn answered(&self, status: StatusCode, answer: &[u8]) -> Details {
        Details::of(status, &self.readable(answer))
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

    /// What to say if only another key or login helps.
    fn words_for_key(&self, status: StatusCode) -> Option<&'static str> {
        if !matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return None;
        }

        let sends_login = self.kind == UploaderKind::Custom && self.has_login();

        match (sends_login, self.sends_key()) {
            // The host does not say which of them it was.
            (true, true) => Some("the host did not accept your login or key"),

            (true, false) => Some("the host did not accept your login"),

            (false, true) => Some("the host did not accept your key"),

            (false, false) => {
                (status == StatusCode::UNAUTHORIZED).then_some("the host asks for a key")
            }
        }
    }

    fn words_for(&self, status: StatusCode, answer: &str) -> (Kind, String) {
        if let Some(words) = self.words_for_key(status) {
            return (Kind::Key, words.to_owned());
        }

        let words = match status {
            // A proxy on the way says this, and no key for the host helps.
            // With HTTPS it already ends the connection.
            StatusCode::PROXY_AUTHENTICATION_REQUIRED => "the proxy asks for a login",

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
    fn readable(&self, answer: &[u8]) -> String {
        let answer = String::from_utf8_lossy(answer);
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
#[path = "problem_tests.rs"]
mod tests;
