//! Words that more than one page uses, so that they stay the same.

use std::{fmt::Display, path::Path};

use directories::BaseDirs;
use gpui_kit::SharedString;
use sharer::{
    config::AppConfig,
    presentation::{self, format_size},
    upload::{UploadTarget, UploaderKind},
};

use super::number::{clock, percent, percentage};
use crate::app::{
    desktop::Desktop,
    state::{DeadShortcut, RecordingWork, SettingsState, ShortcutSlot, UiState, UploadWork},
};

pub(crate) use sharer::presentation::{COMPUTER, ENTER, TRAY, by_system};

/// Said for a moment by whatever has just put something into the clipboard.
pub(crate) const COPIED: &str = "Copied";
/// No folder has taken the only capture that waits.
pub(crate) const NOT_SAVED: &str = "The capture is not saved yet";
/// The history has no record of an upload, and only this session can delete it.
pub(crate) const DELETION_LINK_AT_RISK: &str = "Copy the deletion link now";
pub(crate) const DELETION_LINK_IS_NOWHERE: &str = "This upload is not in your history, so the \
     deletion link is not saved anywhere else.";

/// "On this PC", the place of a file without a public link.
pub(crate) fn on_this_computer() -> SharedString {
    format!("On this {COMPUTER}").into()
}

/// Text from outside, made safe to display: names, links, paths, and error messages.
///
/// Copy and open the original instead, never this.
pub(crate) fn safe(text: &str) -> SharedString {
    presentation::safe_text(text).into_owned().into()
}

/// An error or a detail as a sentence.
///
/// Libraries begin theirs with a small letter and leave out the period.
pub(crate) fn reason(error: &str) -> SharedString {
    let sentence = headline(error);

    if sentence.is_empty() || sentence.ends_with(['.', '!', '?', '\u{2026}']) {
        sentence
    } else {
        format!("{sentence}.").into()
    }
}

/// The same as a headline, which has no period.
pub(crate) fn headline(error: &str) -> SharedString {
    let safe = presentation::safe_text(error);
    let mut letters = safe.trim().trim_end_matches('.').chars();

    letters.next().map_or_else(SharedString::default, |first| {
        first
            .to_uppercase()
            .chain(letters)
            .collect::<String>()
            .into()
    })
}

/// The text of a failed action as a headline and its reason.
///
/// The controller writes `What did not work: why` or `What did not work. What helps.`
/// Without that form, all of it is the reason.
pub(crate) fn failure(text: &str) -> (SharedString, SharedString) {
    let end = [": ", ". "]
        .into_iter()
        .filter_map(|separator| text.find(separator))
        .min();

    end.and_then(|end| text.split_at_checked(end)).map_or_else(
        || ("Something went wrong".into(), reason(text)),
        |(what, rest)| {
            (
                headline(what),
                reason(rest.trim_start_matches([':', '.', ' '])),
            )
        },
    )
}

/// Say one thing after the other, for a screen reader.
pub(crate) fn sentences<'a>(parts: impl IntoIterator<Item = &'a str>) -> SharedString {
    let mut all = String::new();

    for part in parts.into_iter().filter(|part| !part.is_empty()) {
        if !all.is_empty() {
            all.push_str(if all.ends_with(['.', '!', '?', '\u{2026}']) {
                " "
            } else {
                ". "
            });
        }

        all.push_str(part);
    }

    all.into()
}

/// How far an upload has come, where there is room for a few words.
pub(crate) fn uploading(upload: UploadWork) -> String {
    if upload.cancelling {
        "Canceling".to_owned()
    } else if upload.transferred.is_some() {
        "Finishing upload".to_owned()
    } else {
        format!("Uploading {}", percentage(upload.progress))
    }
}

/// The keys that start something right now, or nothing when there are none.
///
/// Keys that belong to another app are not named as a way to do it.
pub(crate) fn shortcut(desktop: &Desktop, slot: ShortcutSlot) -> Option<SharedString> {
    let state = &desktop.state;
    let works =
        state.abilities.hears_shortcuts && !state.settings.dead_shortcuts.contains_key(&slot);

    saved_shortcut(desktop.config(), slot).filter(|_| works)
}

/// What ends a recording that nobody sees in the window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Ending {
    Keys(SharedString),
    /// No keys do it. This says where to go, without a period.
    Elsewhere(&'static str),
}

pub(crate) fn ending(desktop: &Desktop) -> Ending {
    const IN_TRAY: &str = by_system(
        "Stop it in ShareR or from the menu bar",
        "Stop it in ShareR or from the tray",
    );

    shortcut(desktop, ShortcutSlot::Recording).map_or(
        Ending::Elsewhere(if desktop.state.tray_available {
            IN_TRAY
        } else {
            "Stop it in ShareR"
        }),
        Ending::Keys,
    )
}

/// How the running recording ends, as a sentence.
pub(crate) fn recording_ends(desktop: &Desktop) -> SharedString {
    match ending(desktop) {
        Ending::Keys(keys) => format!("{keys} stops it."),
        Ending::Elsewhere(place) => format!("{place}."),
    }
    .into()
}

/// Said when a recording has begun, for whoever does not see it.
pub(crate) fn recording_runs(desktop: &Desktop) -> SharedString {
    format!("Recording. {}", recording_ends(desktop)).into()
}

/// How long the running recording can become, as a sentence.
pub(crate) fn recording_limit(work: RecordingWork) -> SharedString {
    format!("Stops automatically at {}.", clock(work.limit.as_secs())).into()
}

/// Why the saved keys do nothing, without a period. Keys that work have no reason.
pub(crate) fn dead_shortcut(
    settings: &SettingsState,
    saved: &AppConfig,
    slot: ShortcutSlot,
) -> Option<SharedString> {
    let why = settings.dead_shortcuts.get(&slot)?;

    Some(why_dead(*why, &saved_shortcut(saved, slot)?))
}

/// The same for the keys of the draft, which were tried when they were pressed.
pub(crate) fn refused_shortcut(
    settings: &SettingsState,
    slot: ShortcutSlot,
) -> Option<SharedString> {
    let why = settings
        .refused_shortcuts
        .get(slot.get(&settings.draft.shortcuts))?;

    Some(why_dead(*why, &saved_shortcut(&settings.draft, slot)?))
}

fn why_dead(why: DeadShortcut, keys: &str) -> SharedString {
    match why {
        DeadShortcut::Taken => format!("{keys} is used by another app"),

        DeadShortcut::TakenByWindows => format!("{keys} is used by Windows or another app"),

        DeadShortcut::Repeated => format!("{keys} already starts something else"),

        DeadShortcut::Unusable => {
            format!("{keys} does not work as a shortcut on this {COMPUTER}")
        }
    }
    .into()
}

/// What helps against keys that do nothing.
pub(crate) fn way_to_keys(
    settings: &SettingsState,
    slot: ShortcutSlot,
    action: &str,
) -> SharedString {
    if settings.dead_shortcuts.get(&slot) == Some(&DeadShortcut::TakenByWindows) {
        format!("Choose other keys for {action}, or free this one in Windows.")
    } else {
        format!("{action} needs other keys.")
    }
    .into()
}

/// The combination of a global shortcut, or nothing when it is switched off.
pub(crate) fn saved_shortcut(config: &AppConfig, slot: ShortcutSlot) -> Option<SharedString> {
    let combination = slot.get(&config.shortcuts);

    (!combination.trim().is_empty()).then(|| presentation::display_shortcut(combination).into())
}

/// What starting at login leads to on this desktop.
pub(crate) fn start_at_login(state: &UiState) -> SharedString {
    if let Some(program) = &state.other_copy_at_login {
        let folder = program.parent().map_or_default(from_home);

        return format!(
            "Another copy of ShareR in {folder} starts at login. Turn this on to start this one \
             instead."
        )
        .into();
    }

    if state.tray_available && state.abilities.hears_shortcuts {
        "Starts hidden, shortcuts work."
    } else if state.tray_available {
        "Starts hidden in the tray."
    } else {
        by_system(
            "Opens the window, because this desktop has no menu bar.",
            "Opens the window, because this desktop has no tray.",
        )
    }
    .into()
}

/// The own server while nobody has entered its address, as it reads within a sentence.
pub(crate) const OWN_SERVER: &str = "your server";

/// Where a configuration uploads to: the provider, or the address of the own server.
pub(crate) fn host(config: &AppConfig) -> SharedString {
    host_at(config.uploader_kind, &config.uploader_url)
}

/// The same for an upload that was prepared before.
pub(crate) fn host_of(target: &UploadTarget) -> SharedString {
    host_at(target.kind, &target.custom_url)
}

/// The same for a host that is only being chosen.
pub(crate) fn host_at(kind: UploaderKind, address: &str) -> SharedString {
    if kind != UploaderKind::Custom {
        return kind.name().into();
    }

    url::Url::parse(address.trim())
        .ok()
        .as_ref()
        .and_then(url::Url::host_str)
        .map_or(OWN_SERVER.into(), safe)
}

/// The folder of a file, without repeating its name.
pub(crate) fn folder(path: &str) -> SharedString {
    Path::new(path)
        .parent()
        .map_or_default(|folder| safe(&folder.to_string_lossy()))
}

/// The same as people say it, for example "Pictures/ShareR". Show [`folder`] in the tooltip.
pub(crate) fn short_folder(path: &str) -> SharedString {
    Path::new(path).parent().map_or_default(from_home)
}

/// A folder without the way to the home folder.
pub(crate) fn from_home(folder: &Path) -> SharedString {
    let directories = BaseDirs::new();

    without_home(directories.as_ref().map(BaseDirs::home_dir), folder)
}

fn without_home(home: Option<&Path>, folder: &Path) -> SharedString {
    let below_home = home
        .and_then(|home| folder.strip_prefix(home).ok())
        .filter(|folder| !folder.as_os_str().is_empty());

    safe(&below_home.unwrap_or(folder).to_string_lossy())
}

/// Keep every number on one line with its unit.
pub(crate) fn together(words: &str) -> String {
    let mut before = ' ';

    words
        .chars()
        .map(|letter| {
            let is_unit = letter == ' ' && before.is_ascii_digit();

            before = letter;

            if is_unit { '\u{a0}' } else { letter }
        })
        .collect()
}

/// A link without its scheme. It is easier to recognize and to compare.
pub(crate) fn short_link(link: &str) -> SharedString {
    let short = link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))
        .unwrap_or(link);

    safe(short.trim_end_matches('/'))
}

/// "2.4 MB of 6.0 MB" while a file travels.
pub(crate) fn progress(share: f32, total: u64) -> SharedString {
    // Whole percentages keep the arithmetic in whole numbers.
    let percent = u64::try_from(percent(share)).unwrap_or_default();
    let sent = total / 100 * percent + total % 100 * percent / 100;

    format!("{} of {}", format_size(sent), format_size(total)).into()
}

/// The size of a picture or a display, for example "1920 \u{d7} 1080".
pub(crate) fn pixels(width: impl Display, height: impl Display) -> String {
    format!("{width} \u{d7} {height}")
}

/// The type of a file as it is written on its tile, for example "PDF".
///
/// A picture has the name that its decoder gives it, so that nothing changes when it is read.
pub(crate) fn extension(name: &str) -> Option<String> {
    let extension = Path::new(name).extension()?.to_str()?;
    let is_type = extension.len() <= 5
        && extension
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric());

    is_type.then(|| match extension.to_ascii_uppercase().as_str() {
        "JPG" => "JPEG".to_owned(),
        "WEBP" => "WebP".to_owned(),
        extension => extension.to_owned(),
    })
}

/// How many lines of so many letters these words need. Tests have no fonts that could tell.
#[cfg(test)]
pub(super) fn lines(words: &str, letters: usize) -> usize {
    let mut lines = 1;
    let mut end = 0;

    for word in words.split(' ').map(|word| word.chars().count()) {
        if end > 0 && end + 1 + word > letters {
            lines += 1;
            end = word;
        } else {
            end += word + usize::from(end > 0);
        }
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_shown_without_its_scheme() {
        assert_eq!(
            short_link("https://files.example/ab12/"),
            "files.example/ab12"
        );
        assert_eq!(short_link("ftp://files.example"), "ftp://files.example");
    }

    #[test]
    fn the_own_server_is_called_by_its_address_once_it_has_one() {
        let mut config = AppConfig {
            uploader_kind: UploaderKind::Custom,
            ..AppConfig::default()
        };

        "https://files.example/upload".clone_into(&mut config.uploader_url);
        assert_eq!(host(&config), "files.example");

        config.uploader_url.clear();
        assert_eq!(host(&config), OWN_SERVER);
    }

    #[test]
    fn direction_overrides_never_reach_the_screen() {
        assert!(!safe("invoice\u{202e}gnp.exe").contains('\u{202e}'));
    }

    #[test]
    fn reasons_read_like_sentences() {
        assert_eq!(reason("upload request failed"), "Upload request failed.");
        assert_eq!(reason("Try again later."), "Try again later.");
        assert_eq!(reason(""), "");
        assert_eq!(headline("no space left."), "No space left");
    }

    #[test]
    fn sentences_are_told_apart() {
        assert_eq!(
            sentences(["Saved", "", "a.png", "Image copied"]),
            "Saved. a.png. Image copied"
        );
        assert_eq!(sentences(["Try again.", "Now"]), "Try again. Now");
        assert_eq!(sentences([""]), "");
    }

    #[test]
    fn a_failure_says_what_and_why() {
        let words = |text| {
            let (what, why) = failure(text);

            format!("{what} | {why}")
        };

        assert_eq!(
            words("Could not open the file: it no longer exists"),
            "Could not open the file | It no longer exists."
        );
        assert_eq!(
            words("Folders cannot be uploaded. Drop a single file instead."),
            "Folders cannot be uploaded | Drop a single file instead."
        );
        assert_eq!(
            words("history changed; select the file again"),
            "Something went wrong | History changed; select the file again."
        );
    }

    #[test]
    fn progress_has_the_units_of_a_file_manager() {
        let thousand = if cfg!(windows) { 1024 } else { 1000 };

        assert_eq!(progress(0.25, 8 * thousand * thousand), "2.0 MB of 8.0 MB");
    }

    #[test]
    fn a_folder_is_named_from_home() {
        let home = Some(Path::new("/home/someone"));
        let short = |folder| without_home(home, Path::new(folder));

        assert_eq!(short("/home/someone/Pictures"), "Pictures");
        assert_eq!(short("/home/someone"), "/home/someone");
        assert_eq!(short("/mnt/captures"), "/mnt/captures");
    }

    #[test]
    fn numbers_stay_beside_their_units() {
        assert_eq!(together("Litterbox, 3 days"), "Litterbox, 3\u{a0}days");
        assert_eq!(together("for 1 min 30 s"), "for 1\u{a0}min 30\u{a0}s");
    }

    #[test]
    fn unusual_extensions_are_not_treated_as_a_type() {
        assert_eq!(extension("report.pdf").as_deref(), Some("PDF"));
        assert_eq!(extension("photo.JPG").as_deref(), Some("JPEG"));
        assert_eq!(extension("recording.webp").as_deref(), Some("WebP"));
        assert_eq!(extension("archive.tar.gz").as_deref(), Some("GZ"));
        assert_eq!(extension("notes.backup-of-monday"), None);
        assert_eq!(extension("README"), None);
    }
}
