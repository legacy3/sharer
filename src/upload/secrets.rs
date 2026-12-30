//! Takes out of a text what only the user may know: keys, and deletion links.
//!
//! A host can send everything back that it was sent, and an encoder writes it in another way.
//! So a text is also read without the escapes of JSON, of addresses, and of web pages.

use std::ops::Range;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use reqwest::Url;
use serde_json::Value;

use super::UploadTarget;

/// Stands for what was taken out.
pub(super) const HIDDEN: &str = "(hidden)";
/// Shorter parts of an address or an answer are only words that occur everywhere.
const SHORTEST_PART: usize = 6;
/// A sentence can tell a key that is as short as a PIN. Shorter numbers are days and limits.
const SHORTEST_KEY: usize = 4;
/// An answer can have been written into another one, like JSON into JSON.
const ENCODINGS: usize = 2;
/// Each one is looked for in the whole answer, and thousands would take seconds.
const MOST_DELETIONS: usize = 64;
/// What can stand behind a link in a text without being a part of it.
const AFTER_LINK: [char; 11] = ['.', ',', ';', ':', '!', '?', ')', ']', '}', '/', '`'];
/// The same in front of a word.
const BEFORE_WORD: [char; 4] = ['(', '[', '{', '`'];
/// Words that are no key where a field speaks of deletion.
///
/// Hosts tell there how it went, or what is wrong with a setting.
/// Every other word can be a key, because some hosts make keys that sound like a word.
/// A word that is missing here only leaves a gap in what a host explains.
const PLAIN_WORDS: &str = "\
    a accepted access account active after all allowed already an and anonymous any are at \
    auto automatic automatically available be because been before between by can canceled \
    cancelled cannot code completed contact could date day days delete deleted deletes \
    deletion denied destroy did disabled do does doesn done enabled equal error exist exists \
    expiration expired expires fail failed failure false field file files following for \
    forbidden format found from greater guest guests has hash have header host hour hours id \
    if ignored image images in inactive incorrect integer invalid is it its keep key larger \
    later least less lifetime limit link long longer manual manually maximum may minimum \
    minutes missing month months more most must negative never no non none not now null number \
    numeric of okay on one only open opened optional or owner parameter password pending \
    permanent permanently permission please positive provided queued ready rejected removal \
    remove removed request required s scheduled seconds selected server set setting short \
    should smaller soon string success successful successfully support supported t take than \
    that the them then there they this time to today token too true try unauthorized \
    unavailable unknown unless unsupported until upload uploaded uploads url use user valid \
    value was week weeks were when which will with within without wrong year years you your";
/// The letters that a web page writes with a name.
const ENTITIES: [(&str, char); 5] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
];

impl UploadTarget {
    /// Take out of a text what only the user may know.
    pub(super) fn without_secrets(&self, text: &str) -> String {
        let Some(deletions) = deletions_in(text) else {
            return HIDDEN.to_owned();
        };
        let secrets = [self.secrets(), deletions].concat();

        without(
            text,
            [deletion_links(text), places_of(&secrets, text)].concat(),
        )
    }

    /// Take out of an answer only the keys, and the `deletions` that [`hide_deletions`] has found.
    pub(super) fn without_keys(&self, text: &str, deletions: &[String]) -> String {
        without_all(text, &[self.secrets().as_slice(), deletions].concat())
    }

    /// Everything that identifies the user, in every form in which it is sent.
    fn secrets(&self) -> Vec<String> {
        let headers = self.kind.headers(self).unwrap_or_default();
        let headers = headers
            .values()
            .filter(|value| value.is_sensitive())
            .filter_map(|value| value.to_str().ok());
        let address = Url::parse(self.custom_url.trim()).ok();
        let password = address.as_ref().and_then(Url::password);
        let login = address.as_ref().map_or_default(login);
        let parameters = address
            .iter()
            .flat_map(Url::query_pairs)
            // A key can also stand in the address without a name.
            .map(|(name, value)| if value.is_empty() { name } else { value }.into_owned())
            .chain(
                address
                    .as_ref()
                    .map(|address| address.username().to_owned()),
            )
            .filter(|value| value.len() >= SHORTEST_PART);

        headers
            .chain([self.credential.as_str(), self.header_value.as_str()])
            // "Bearer" and "Basic" are no secrets, and the host may repeat only what follows them.
            .flat_map(|value| [value, value.rsplit(' ').next().unwrap_or_default()])
            .chain(password)
            .chain([login.as_str()])
            .map(str::trim)
            .map(ToOwned::to_owned)
            .chain(parameters)
            .filter(|secret| !secret.is_empty())
            .collect()
    }
}

/// Write the address of a server without what can be a key.
///
/// That is the name and the password in front of the host, and the query.
/// An ordinary address stays as it was typed.
#[must_use]
pub fn address_without_secrets(address: &str) -> String {
    let address = address.trim();

    if !address.contains(['@', '?', '#']) {
        return address.to_owned();
    }

    // In an address that is not complete, nobody knows where a key begins.
    let Some(mut address) = Url::parse(address).ok().filter(Url::has_host) else {
        return HIDDEN.to_owned();
    };

    // Both only fail without a host.
    let _ = address.set_username("");
    let _ = address.set_password(None);

    address.set_query(None);
    address.set_fragment(None);
    address.into()
}

/// Hide everything in an answer that deletes something, and tell what that was.
///
/// The name of a field tells it, or the words around a link.
/// The host can repeat the same in any other place, where nothing tells it.
/// Returns nothing if that is too much to look for. Nobody may read such an answer.
pub(super) fn hide_deletions(answer: &mut Value) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut unread = vec![(answer, false)];

    while let Some((value, deletes)) = unread.pop() {
        match value {
            Value::Array(values) => {
                unread.extend(values.iter_mut().map(|value| (value, deletes)));
            }

            Value::Object(fields) => {
                unread.extend(
                    fields
                        .iter_mut()
                        .map(|(name, value)| (value, deletes || speaks_of_deletion(name))),
                );
            }

            Value::String(text) if deletes => {
                add(&mut found, keys_in(text))?;
                *value = HIDDEN.into();
            }

            Value::Number(number) if deletes => {
                add(&mut found, keys_in(&number.to_string()))?;
                *value = HIDDEN.into();
            }

            // It can be another answer, or a sentence.
            Value::String(text) => {
                add(&mut found, deletions_in(text)?)?;
                *text = without(text, deletion_links(text));
            }

            _ => {}
        }
    }

    Some(found)
}

/// Everything in an answer that deletes something.
///
/// Returns nothing if that is too much, like [`hide_deletions`].
pub(super) fn deletions_in(answer: &str) -> Option<Vec<String>> {
    if let Ok(mut answer) = serde_json::from_str(answer) {
        return hide_deletions(&mut answer);
    }

    let mut found = Vec::new();
    let mut rest = answer;

    for link in deletion_links(answer) {
        add(&mut found, repeated(&answer[link]))?;
    }

    // A server can write a warning before its answer.
    while let Some(start) = rest.find('{') {
        let mut values = serde_json::Deserializer::from_str(&rest[start..]).into_iter();
        let length = if let Some(Ok(mut value)) = values.next() {
            add(&mut found, hide_deletions(&mut value)?)?;
            values.byte_offset()
        } else {
            1
        };

        rest = &rest[start + length..];
    }

    Some(found)
}

/// Add what is not there yet. Returns nothing if that makes too many.
fn add(found: &mut Vec<String>, deletions: Vec<String>) -> Option<()> {
    for deletion in deletions {
        if !found.contains(&deletion) {
            found.push(deletion);
        }

        if found.len() > MOST_DELETIONS {
            return None;
        }
    }

    Some(())
}

/// What to look for if a host repeats a link that maybe deletes something.
///
/// Only a word near it speaks of deletion, so it can be an ordinary link.
/// That is why only its longer parts count.
fn repeated(link: &str) -> Vec<String> {
    forms_of(link)
        .filter(|form| form.len() >= SHORTEST_PART)
        .map(ToOwned::to_owned)
        .collect()
}

/// What to look for if a host repeats what surely deletes something.
///
/// It is a key, or a link that has the key in any of its folders.
/// The host can repeat that key alone, or in another link.
fn parts_of(deletion: &str) -> impl Iterator<Item = &str> {
    // Many hosts sort their files by year, and a date has to stay readable.
    let is_year =
        |part: &str| part.len() == 4 && part.parse::<u16>().is_ok_and(|year| year / 100 == 20);
    let folders = request_of(deletion)
        .and_then(|request| request.split(['?', '#']).next())
        .unwrap_or_default()
        .split('/')
        .filter(move |part| !is_year(part) && !is_plain(part));

    forms_of(deletion)
        .chain(folders)
        .filter(|part| part.len() >= SHORTEST_KEY)
}

/// The ways to write something that deletes.
///
/// The host can write the first part of a link in another way, or leave it out.
/// It can also add a slash, or change the order of the parameters.
/// So the path counts on its own, and so does the value of each parameter.
fn forms_of(deletion: &str) -> impl Iterator<Item = &str> {
    let request = request_of(deletion);
    let mut parts = request.unwrap_or_default().split(['?', '&', '#']);
    let path = parts.next().map(|path| path.trim_end_matches('/'));
    let values = parts
        .map(|parameter| match parameter.split_once('=') {
            // A key without a name can end like this.
            Some((_, value)) if !value.trim_matches('=').is_empty() => value,
            _ => parameter,
        })
        .filter(|value| !is_plain(value));

    [Some(without_end(deletion)), request, path]
        .into_iter()
        .flatten()
        .chain(values)
}

/// What a link asks the host for: everything behind the name of the host.
fn request_of(link: &str) -> Option<&str> {
    let link = without_end(link);
    let link = link.split_once("://").map_or(link, |(_, link)| link);

    Some(&link[link.find(['/', '?', '#'])?..])
}

/// A link without what only ends the sentence around it.
fn without_end(link: &str) -> &str {
    link.trim().trim_end_matches(AFTER_LINK)
}

/// What to look for if a host repeats a field that speaks of deletion.
///
/// Such a field can also have a date or a message.
/// Nobody could read an explanation without the words of these.
/// So dates and [`PLAIN_WORDS`] are not looked for, and everything else is.
/// How a word looks does not matter, because a key can look like any other word.
/// What a sentence calls it does not matter either: that can be in any language.
pub(super) fn keys_in(value: &str) -> Vec<String> {
    let value = value.trim();

    if !value.contains(char::is_whitespace) {
        return if is_plain(without_end(value)) {
            Vec::new()
        } else {
            parts_of(value).map(ToOwned::to_owned).collect()
        };
    }

    let lowercase = value.to_ascii_lowercase();
    let words = words_in(value)
        .filter_map(|place| {
            let word = value[place.clone()].trim_start_matches(BEFORE_WORD);
            let start = place.end - word.len();
            let word = word.trim_end_matches(AFTER_LINK);

            (!word.is_empty()).then(|| start..start + word.len())
        })
        .collect::<Vec<_>>();
    let is_plain = |word: &Range<usize>| is_plain(&value[word.clone()]);
    let plain = words.iter().filter(|word| is_plain(word)).count();
    // A key with spaces has hardly any plain word, but half of "30 days" is one.
    let whole = (plain * 2 < words.len()).then_some(0..value.len());
    // Such a key can also stand in a sentence, and each group of it can be too short.
    let together = words
        .split(is_plain)
        .filter_map(|unknown| Some(unknown.first()?.start..unknown.last()?.end));
    let keys = whole
        .into_iter()
        .chain(together)
        .map(|place| without_end(&value[place]))
        .filter(|key| key.len() >= SHORTEST_KEY);
    let unknown = words.iter().filter(|word| !is_plain(word));
    let links = unknown.clone().filter_map(|word| link_in(&lowercase, word));

    keys.chain(
        unknown
            .cloned()
            .chain(links)
            .flat_map(|place| parts_of(&value[place])),
    )
    .map(ToOwned::to_owned)
    .collect()
}

/// Whether whoever opens the public link opens the deletion link, however a host writes them.
pub(super) fn is_same_link(public: &str, deletion: &str) -> bool {
    let (Ok(public), Ok(deletion)) = (Url::parse(public), Url::parse(deletion)) else {
        return false;
    };
    let place = |link: &Url| {
        let read = |part: &str| Reading::of(part).decoded().bytes;
        let mut parameters = link
            .query()
            .unwrap_or_default()
            .split('&')
            .filter(|parameter| !parameter.is_empty())
            .map(read)
            .collect::<Vec<_>>();

        // Their order hardly ever matters to a host.
        parameters.sort();

        (
            link.host_str().map(ToOwned::to_owned),
            link.port(),
            read(link.path().trim_end_matches('/')),
            parameters,
        )
    };
    // It never leaves the browser, so it can be all that a page needs to delete the file.
    let secret = deletion.fragment().filter(|secret| !secret.is_empty());

    place(&public) == place(&deletion) && (secret.is_none() || secret == public.fragment())
}

/// What the client makes of the name and the password in front of the host.
fn login(address: &Url) -> String {
    let password = address.password().unwrap_or_default();

    if address.username().is_empty() && password.is_empty() {
        return String::new();
    }

    // Only in a query does a plus stand for a space.
    let written = format!("{}:{password}", address.username()).replace('+', "%2B");

    STANDARD.encode(Reading::of(&written).decoded().bytes)
}

/// Hosts call it `deleteLink`, `deletion_url`, `deletehash`, `del_url`, `destroy`, or similar.
fn speaks_of_deletion(name: &str) -> bool {
    let name = name.to_ascii_lowercase();

    name.contains("delet")
        || name.contains("remov")
        || name.contains("destroy")
        || name.starts_with("del_")
}

/// The places of all links in a text that speaks of deleting.
///
/// The words can stand beside the link or in it, and nobody can tell which one is meant.
fn deletion_links(text: &str) -> Vec<Range<usize>> {
    let lowercase = text.to_ascii_lowercase();

    if !lowercase
        .split(|letter: char| !letter.is_alphanumeric() && letter != '_')
        .any(speaks_of_deletion)
    {
        return Vec::new();
    }

    words_in(text)
        .filter_map(|word| link_in(&lowercase, &word))
        .collect()
}

/// The place of the link in a word. Something else can stand in front of it.
fn link_in(lowercase: &str, word: &Range<usize>) -> Option<Range<usize>> {
    let start = lowercase[word.clone()].find("http")?;

    Some(word.start + start..word.end)
}

/// The places of the words in a text.
fn words_in(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut end = 0;

    text.split_inclusive(ends_link).map(move |word| {
        let start = end;

        end += word.len();
        start..start + word.trim_end_matches(ends_link).len()
    })
}

fn ends_link(letter: char) -> bool {
    letter.is_whitespace() || "\"'<>".contains(letter)
}

/// Whether a word is known to be neither a link nor a key.
fn is_plain(word: &str) -> bool {
    let is_moment = NaiveDate::parse_from_str(word, "%Y-%m-%d").is_ok()
        || NaiveTime::parse_from_str(word, "%H:%M:%S").is_ok()
        || NaiveDateTime::parse_from_str(word, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
        || DateTime::parse_from_rfc3339(word).is_ok();

    // A setting can have a name like "delete_after", and a word an apostrophe.
    is_moment
        || word.split(['_', '-', '\u{2019}']).all(|part| {
            PLAIN_WORDS
                .split(' ')
                .any(|known| known.eq_ignore_ascii_case(part))
        })
}

/// The places of all these secrets in a text, however they are written there.
fn places_of(secrets: &[String], text: &str) -> Vec<Range<usize>> {
    let mut secrets = secrets
        .iter()
        .map(|secret| Reading::of(secret))
        .collect::<Vec<_>>();
    let mut reading = Reading::of(text);
    let mut places = Vec::new();

    for encoding in 0..=ENCODINGS {
        if encoding > 0 {
            reading = reading.decoded();
            // A part of the secret itself can look like an escape.
            secrets.extend(secrets.iter().map(Reading::decoded).collect::<Vec<_>>());
            // Most have no escape at all.
            secrets.sort_by(|one, other| one.bytes.cmp(&other.bytes));
            secrets.dedup_by(|one, other| one.bytes == other.bytes);
        }

        places.extend(secrets.iter().flat_map(|secret| reading.places_of(secret)));
    }

    places
}

/// The text without any of these secrets.
pub(super) fn without_all(text: &str, secrets: &[String]) -> String {
    without(text, places_of(secrets, text))
}

/// The text with a few words in every place that is hidden.
fn without(text: &str, mut hidden: Vec<Range<usize>>) -> String {
    let text = text.as_bytes();
    let mut shown = Vec::with_capacity(text.len());
    let mut end = 0;

    hidden.sort_by_key(|place| place.start);

    for place in hidden {
        // A part of a secret lies within the place of the whole one.
        if place.start >= end {
            shown.extend_from_slice(&text[end..place.start]);
            shown.extend_from_slice(HIDDEN.as_bytes());
        }

        end = end.max(place.end);
    }

    shown.extend_from_slice(&text[end..]);
    String::from_utf8_lossy(&shown).into_owned()
}

/// One way to read a text, and where each byte of it was written.
#[derive(Default)]
struct Reading {
    bytes: Vec<u8>,
    places: Vec<Range<usize>>,
}

impl Reading {
    fn of(text: &str) -> Self {
        Self {
            bytes: text.as_bytes().to_vec(),
            places: (0..text.len()).map(|place| place..place + 1).collect(),
        }
    }

    /// Replace every escape by what it stands for.
    fn decoded(&self) -> Self {
        let mut decoded = Self::default();
        let mut start = 0;

        while let Some(byte) = self.bytes.get(start) {
            let (plain, length) =
                unescaped(&self.bytes[start..]).unwrap_or_else(|| (vec![*byte], 1));
            let end = start + length;
            let place = self.places[start].start..self.places[end - 1].end;

            decoded
                .places
                .resize(decoded.bytes.len() + plain.len(), place);
            decoded.bytes.extend(plain);
            start = end;
        }

        decoded
    }

    /// Where another text occurs in this one.
    fn places_of(&self, other: &Self) -> Vec<Range<usize>> {
        self.bytes
            .windows(other.bytes.len())
            .zip(self.places.windows(other.bytes.len()))
            .filter(|(bytes, _)| *bytes == other.bytes)
            .filter_map(|(_, places)| Some(places.first()?.start..places.last()?.end))
            .collect()
    }
}

/// What the escape at the start stands for, and how long it is.
fn unescaped(text: &[u8]) -> Option<(Vec<u8>, usize)> {
    let hex = |digits: Option<&[u8]>| {
        digits?.iter().try_fold(0, |number, digit| {
            Some(number * 16 + char::from(*digit).to_digit(16)?)
        })
    };
    let (letter, length) = match text {
        [b'%', digits @ ..] => return Some((vec![u8::try_from(hex(digits.get(..2))?).ok()?], 3)),
        [b'\\', b'u', digits @ ..] => (char::from_u32(hex(digits.get(..4))?)?, 6),
        [b'\\', letter @ (b'"' | b'\\' | b'/'), ..] => (char::from(*letter), 2),
        [b'&', ..] => entity(text)?,
        [b'+', ..] => (' ', 1),
        _ => return None,
    };

    Some((letter.to_string().into_bytes(), length))
}

/// The letter that a web page writes with a name or a number.
fn entity(text: &[u8]) -> Option<(char, usize)> {
    const LONGEST: usize = 10;

    let end = text.iter().take(LONGEST).position(|byte| *byte == b';')?;
    let name = str::from_utf8(&text[1..end]).ok()?;
    let letter = if let Some(number) = name.strip_prefix('#') {
        let number = number.strip_prefix(['x', 'X']).map_or_else(
            || number.parse().ok(),
            |digits| u32::from_str_radix(digits, 16).ok(),
        );

        char::from_u32(number?)?
    } else {
        ENTITIES.iter().find(|(known, _)| *known == name)?.1
    };

    Some((letter, end + 1))
}

#[cfg(test)]
#[path = "secrets_tests.rs"]
mod tests;
