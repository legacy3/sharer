//! Names of new captures, and what a host gets to know of them.

use std::{
    io::{self, ErrorKind},
    path::Path,
};

use anyhow::Result;
use sharer::{
    capture::ScreenInUse,
    config::{CaptureNameMode, CaptureNamingConfig},
};

trait Entropy {
    fn fill(&self, bytes: &mut [u8]) -> Result<()>;
}

#[derive(Clone, Copy, Debug)]
struct SystemEntropy;

impl Entropy for SystemEntropy {
    fn fill(&self, bytes: &mut [u8]) -> Result<()> {
        getrandom::fill(bytes).map_err(|error| {
            anyhow::anyhow!("failed to generate a private screenshot name: {error}")
        })
    }
}

/// What a capture is called that shows no window in particular.
const NEUTRAL: &str = "screenshot";
const RECORDING: &str = "recording";
/// What a capture gets behind its name if it holds more light than usual.
const HDR: &str = "hdr";

const ADJECTIVES: [&str; 32] = [
    "amber", "brave", "bright", "calm", "clever", "cosmic", "crisp", "daring", "dusky", "eager",
    "fancy", "gentle", "golden", "happy", "hidden", "jolly", "kind", "lively", "lucky", "mellow",
    "mighty", "nimble", "quiet", "rapid", "royal", "silver", "solar", "swift", "tidy", "vivid",
    "warm", "wild",
];
const ANIMALS: [&str; 32] = [
    "badger", "bear", "beaver", "bison", "cat", "crane", "deer", "dolphin", "eagle", "falcon",
    "fox", "gecko", "hare", "heron", "ibis", "koala", "lynx", "marten", "moose", "otter", "owl",
    "panda", "puma", "raven", "seal", "shark", "tiger", "toucan", "turtle", "whale", "wolf", "yak",
];

/// The name of a picture of a whole display.
///
/// The windows of `ShareR` have to be away by now.
pub(super) fn display_stem(config: &CaptureNamingConfig, screen: ScreenInUse) -> Result<String> {
    if config.mode == CaptureNameMode::ActiveWindow
        && let Some(title) = screen.window_title()
    {
        return Ok(sanitize_stem(&title));
    }

    screenshot_stem(config)
}

/// The name of a capture of which nobody knows yet what it shows.
pub(super) fn screenshot_stem(config: &CaptureNamingConfig) -> Result<String> {
    match config.mode {
        CaptureNameMode::ActiveWindow => Ok(NEUTRAL.to_owned()),
        CaptureNameMode::Random => random_stem(&SystemEntropy),
        CaptureNameMode::Friendly => friendly_stem(&SystemEntropy),
        CaptureNameMode::Custom => Ok(sanitize_stem(&config.custom_name)),
    }
}

/// What a recording is called that would have had this name as a picture.
pub(super) fn recording_stem(picture: &str) -> String {
    if picture == NEUTRAL {
        RECORDING.to_owned()
    } else {
        format!("{picture}-{RECORDING}")
    }
}

fn random_stem(entropy: &impl Entropy) -> Result<String> {
    let mut bytes = [0_u8; 16];

    entropy.fill(&mut bytes)?;
    Ok(hex::encode(bytes))
}

fn friendly_stem(entropy: &impl Entropy) -> Result<String> {
    let mut bytes = [0_u8; 4];

    entropy.fill(&mut bytes)?;
    let adjective = ADJECTIVES[usize::from(bytes[0]) % ADJECTIVES.len()];
    let animal = ANIMALS[usize::from(bytes[1]) % ANIMALS.len()];
    let number = u16::from_le_bytes([bytes[2], bytes[3]]) % 10_000;

    Ok(format!("{adjective}-{animal}-{number:04}"))
}

fn sanitize_stem(value: &str) -> String {
    const MAX_STEM_BYTES: usize = 80;
    const DASHES: [char; 3] = ['-', '\u{2013}', '\u{2014}'];

    let without_extension = value
        .strip_suffix(".png")
        .or_else(|| value.strip_suffix(".PNG"))
        .unwrap_or(value);
    let mut sanitized = String::with_capacity(without_extension.len().min(MAX_STEM_BYTES));
    let mut previous_was_separator = false;

    for character in without_extension.chars().filter(|&it| !is_unseen(it)) {
        let forbidden = character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            );

        let replacement = forbidden || character.is_whitespace();
        let required_bytes = if replacement { 1 } else { character.len_utf8() };

        if sanitized.len().saturating_add(required_bytes) > MAX_STEM_BYTES {
            break;
        }

        // "Untitled - Notepad" has one gap between its parts, not three.
        if previous_was_separator && DASHES.contains(&character) {
            continue;
        }

        if replacement {
            if !previous_was_separator && !sanitized.is_empty() && !sanitized.ends_with(DASHES) {
                sanitized.push('-');
            }

            previous_was_separator = true;
        } else {
            sanitized.push(character);
            previous_was_separator = false;
        }
    }

    let sanitized = sanitized.trim_matches([' ', '.', '-']);

    if sanitized.is_empty() || is_windows_reserved_stem(sanitized) {
        NEUTRAL.to_owned()
    } else {
        sanitized.to_owned()
    }
}

/// Whether nobody can see this character, although it is in the name.
///
/// Edge has one in its title, and a direction mark can make an ending look like another one.
/// The joiners U+200C and U+200D stay, because Persian and some emoji need them.
const fn is_unseen(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
    )
}

pub(super) fn window_title_stem(title: &str) -> String {
    sanitize_stem(title)
}

/// Whether a capture with this name has more light than an ordinary display can show.
///
/// Only names that were given here say so. A file from elsewhere has to be read.
pub(crate) fn is_hdr(filename: &str) -> bool {
    filename.ends_with("-hdr.jpg")
}

/// What a host gets as the name of a capture.
///
/// Everybody with the link can read it, and titles hold addresses, subjects, and names.
pub(super) fn name_for_host(filename: &str, config: &CaptureNamingConfig) -> String {
    if config.send_window_title {
        filename.to_owned()
    } else {
        given_name(filename, config).unwrap_or_else(|| neutral_name(filename))
    }
}

/// The name of a capture that surely has no window title for one.
///
/// Nothing keeps where the name of an older one is from, and the settings may have been others.
/// So only a name counts that the present settings could have given.
/// A second file with it has a number, which stays here: a title can end in one as well.
/// A title can look exactly like a random or friendly name, and then it goes out too.
/// It tells nothing about anybody then.
/// A neutral name for every older capture would be worse: some hosts make the link from it.
fn given_name(filename: &str, config: &CaptureNamingConfig) -> Option<String> {
    let is_given = |name: &str| match config.mode {
        CaptureNameMode::ActiveWindow => false,
        CaptureNameMode::Random => is_random(name),
        CaptureNameMode::Friendly => is_friendly(name),
        CaptureNameMode::Custom => name == sanitize_stem(&config.custom_name),
    };
    let (stem, extension) = filename.rsplit_once('.')?;
    let kind = match extension {
        "jpg" => Some(HDR),
        "webp" | "mp4" => Some(RECORDING),
        _ => None,
    };
    let stem = [Some(stem), without_number(stem)]
        .into_iter()
        .flatten()
        .find(|stem| {
            is_given(stem)
                || stem
                    .rsplit_once('-')
                    .is_some_and(|(name, end)| Some(end) == kind && is_given(name))
        })?;

    Some(format!("{stem}.{extension}"))
}

/// A name without the number that a second file with it gets.
fn without_number(stem: &str) -> Option<&str> {
    let (name, number) = stem.rsplit_once('-')?;

    (is_number(number) && number.len() <= 4 && !number.starts_with('0')).then_some(name)
}

/// Whether [`random_stem`] could have made it.
fn is_random(name: &str) -> bool {
    name.len() == 32
        && name
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether [`friendly_stem`] could have made it.
fn is_friendly(name: &str) -> bool {
    let parts = name.split('-').collect::<Vec<_>>();

    matches!(
        parts[..],
        [adjective, animal, number]
            if ADJECTIVES.contains(&adjective)
                && ANIMALS.contains(&animal)
                && number.len() == 4
                && is_number(number)
    )
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The name of a capture that may have a window title for one.
fn neutral_name(filename: &str) -> String {
    let extension = Path::new(filename)
        .extension()
        .and_then(|extension| extension.to_str());

    match extension {
        Some(extension) if sharer::clipboard::is_image(Path::new(filename)) => {
            let light = if is_hdr(filename) { "-hdr" } else { "" };

            format!("{NEUTRAL}{light}.{extension}")
        }

        Some(extension) => format!("recording.{extension}"),

        None => NEUTRAL.to_owned(),
    }
}

/// Another name for a capture whose own one was refused by the drive.
///
/// A Mac takes no character that is newer than its system, such as a new emoji in a title.
pub(crate) fn instead_of_refused(filename: &str, error: &anyhow::Error) -> Option<String> {
    let is_refused = error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .any(|error| {
            #[cfg(unix)]
            if rustix::io::Errno::from_io_error(error) == Some(rustix::io::Errno::ILSEQ) {
                return true;
            }

            error.kind() == ErrorKind::InvalidFilename
        });

    is_refused.then(|| neutral_name(filename))
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let stem = stem.split('.').next().unwrap_or(stem);
    let stem = stem.to_ascii_uppercase();

    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "COM¹"
            | "COM²"
            | "COM³"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "LPT¹"
            | "LPT²"
            | "LPT³"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct FixedEntropy;

    impl Entropy for FixedEntropy {
        fn fill(&self, bytes: &mut [u8]) -> Result<()> {
            let pattern = [0x01, 0x23, 0x45, 0x67, 0x89];

            for (index, byte) in bytes.iter_mut().enumerate() {
                *byte = pattern[index % pattern.len()];
            }

            Ok(())
        }
    }

    #[test]
    fn only_a_refused_name_is_replaced() {
        let instead = |error: io::Error| {
            // Whoever saves something says what it was.
            let error = anyhow::Error::from(error).context("failed to create local capture");

            instead_of_refused("Inbox-(3)-Mail.mp4", &error)
        };

        assert_eq!(
            instead(ErrorKind::InvalidFilename.into()).as_deref(),
            Some("recording.mp4")
        );
        #[cfg(unix)]
        assert_eq!(
            instead(rustix::io::Errno::ILSEQ.into()).as_deref(),
            Some("recording.mp4")
        );

        for other in [
            ErrorKind::StorageFull,
            ErrorKind::PermissionDenied,
            ErrorKind::NotFound,
        ] {
            assert_eq!(instead(other.into()), None);
        }
    }

    #[test]
    fn a_host_learns_the_kind_of_a_capture_and_not_its_title() {
        for (name, expected) in [
            ("Inbox-(3)-Mail.png", "screenshot.png"),
            ("Film-hdr.jpg", "screenshot-hdr.jpg"),
            ("Bank.de.mp4", "recording.mp4"),
            ("Inbox-2.webp", "recording.webp"),
            ("Inbox", "screenshot"),
        ] {
            assert_eq!(neutral_name(name), expected);
        }
    }

    #[test]
    fn a_host_gets_only_names_that_cannot_be_a_title() {
        let random = random_stem(&FixedEntropy).unwrap();
        let friendly = friendly_stem(&FixedEntropy).unwrap();
        let config = |mode| CaptureNamingConfig {
            mode,
            custom_name: "Project: 7".to_owned(),
            send_window_title: false,
        };

        for (mode, given) in [
            (CaptureNameMode::Random, random.as_str()),
            (CaptureNameMode::Friendly, &friendly),
            (CaptureNameMode::Custom, "Project-7"),
        ] {
            let config = config(mode);

            for (name, told) in [
                (".png", ".png"),
                ("-1.png", ".png"),
                ("-9999.png", ".png"),
                ("-hdr.jpg", "-hdr.jpg"),
                ("-hdr-2.jpg", "-hdr.jpg"),
                ("-recording.webp", "-recording.webp"),
                ("-recording-1.mp4", "-recording.mp4"),
            ] {
                assert_eq!(
                    name_for_host(&format!("{given}{name}"), &config),
                    format!("{given}{told}")
                );
            }

            // Titles of windows, or names that nobody gives any more.
            for name in [
                "Inbox-Mail.png",
                "Inbox-2.png",
                "Project-8.png",
                "wild-cat-videos.png",
                &format!("{given}-Mail.png"),
                &format!("Mail-{given}.png"),
                // Nobody gives such a number, and none to a number.
                &format!("{given}-10000.png"),
                &format!("{given}-012.png"),
                &format!("{given}-2026-12.png"),
                &format!("{given}-2026-987654321.png"),
                &format!("{given}-hdr.png"),
                &format!("{given}-1-recording.png"),
            ] {
                assert_eq!(name_for_host(name, &config), "screenshot.png", "{name}");
            }
        }

        let titles = config(CaptureNameMode::ActiveWindow);

        assert_eq!(
            name_for_host("Project-7.png", &titles),
            "screenshot.png",
            "a window can have this title"
        );
        assert_eq!(
            name_for_host(
                "Inbox-Mail.png",
                &CaptureNamingConfig {
                    send_window_title: true,
                    ..titles
                }
            ),
            "Inbox-Mail.png"
        );
    }

    #[test]
    fn a_recording_is_not_called_a_screenshot() {
        assert_eq!(recording_stem("screenshot"), "recording");
        assert_eq!(recording_stem("Release-notes"), "Release-notes-recording");
    }

    #[test]
    fn names_are_safe_on_all_supported_platforms() {
        assert_eq!(sanitize_stem("Report: Q3 / final?.PNG"), "Report-Q3-final");
        assert_eq!(sanitize_stem("Untitled - Notepad"), "Untitled-Notepad");
        assert_eq!(
            sanitize_stem("Inbox \u{2013} Mail \u{2014} Work"),
            "Inbox-Mail-Work"
        );
        assert_eq!(sanitize_stem("a -- b --help"), "a-b-help");
        assert_eq!(sanitize_stem("Chapter 1- Notes"), "Chapter-1-Notes");
        assert_eq!(sanitize_stem("snake--case"), "snake--case");
        assert_eq!(sanitize_stem("Untitled-Notepad"), "Untitled-Notepad");
        assert_eq!(sanitize_stem("A well-known page"), "A-well-known-page");
        assert_eq!(sanitize_stem("- 1 -"), "1");
        assert_eq!(sanitize_stem("..."), "screenshot");
        assert_eq!(sanitize_stem("CON"), "screenshot");
        assert_eq!(sanitize_stem("lpt9.txt"), "screenshot");

        // Windows counts these digits as 1, 2 and 3, and no others.
        for reserved in [
            "COM¹",
            "com².txt",
            "Com³",
            "LPT¹.tar.gz",
            "lpt²",
            "lPt³.txt",
        ] {
            assert_eq!(sanitize_stem(reserved), "screenshot", "{reserved}");
        }

        for allowed in ["COM⁴", "COM10", "COM¹0", "m³", "COMPUTER"] {
            assert_eq!(sanitize_stem(allowed), allowed);
        }

        assert!(sanitize_stem(&"\u{1f980}".repeat(80)).len() <= 80);
    }

    #[test]
    fn nothing_unseen_gets_into_a_name() {
        assert_eq!(
            sanitize_stem("News - Microsoft\u{200b} Edge"),
            "News-Microsoft-Edge"
        );
        assert_eq!(sanitize_stem("invoice\u{202e}gnp"), "invoicegnp");
        assert_eq!(sanitize_stem("\u{feff}\u{200e}"), "screenshot");

        for joined in [
            "\u{645}\u{6cc}\u{200c}\u{62e}",
            "\u{1f469}\u{200d}\u{1f4bb}",
        ] {
            assert_eq!(sanitize_stem(joined), joined);
        }
    }

    #[test]
    fn random_names_use_a_full_128_bits_of_entropy() {
        assert_eq!(
            random_stem(&FixedEntropy).unwrap(),
            "01234567890123456789012345678901"
        );
    }

    #[test]
    fn friendly_names_are_readable_and_include_a_numeric_suffix() {
        assert_eq!(friendly_stem(&FixedEntropy).unwrap(), "brave-bison-6437");
    }
}
