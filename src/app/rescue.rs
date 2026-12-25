//! What happens when `ShareR` cannot start, or has no window to say what is wrong.
//!
//! Nobody reads the terminal of a program that was started from a menu or at login.
//! Failures therefore appear in a small dialog of the system.
//! It needs neither a graphics driver nor the interface, and offers to repair a damaged profile.

use std::{
    io::IsTerminal as _,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context as _, Result};
use sharer::{
    config::{self, AppConfig},
    presentation::{by_system, safe_text},
    storage::{self, PlatformStorage},
};

use super::native;

/// The window is what most people start the program for, so its failure gets advice.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("failed to open the application window")]
pub(super) struct WindowFailure;

/// What helps when no window has ever opened.
const NO_GRAPHICS: &str = if cfg!(target_os = "linux") {
    "ShareR found no graphics driver that works. Install the package mesa-vulkan-drivers, or the \
     driver of your graphics card. Then start ShareR again."
} else {
    by_system(
        "ShareR could not use the graphics of this Mac. Restart the Mac, and start ShareR again.",
        "ShareR could not use the graphics of this PC. Update the graphics driver, and start \
         ShareR again.",
    )
};
/// The program goes on in the tray, and the window may open the next time.
const STILL_RUNNING: &str = by_system(
    "ShareR keeps running. Use its icon in the menu bar to try again. If that does not help, quit \
     ShareR there and start it again.",
    "ShareR keeps running. Use its icon in the tray to try again. If that does not help, quit \
     ShareR there and start it again.",
);
/// The capture would be gone with the program, so that does not end by itself.
const HOLDS_CAPTURE: &str = "A capture is not saved yet, because no folder has taken it. ShareR keeps running until it \
     is saved. Free up space on the drive, then open ShareR again.";
const HOLDS_CAPTURES: &str = "Some captures are not saved yet, because no folder has taken them. ShareR keeps running \
     until they are saved. Free up space on the drive, then open ShareR again.";
const NO_WINDOW: &str = "The ShareR window cannot open";

/// The text of a dialog of the system.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Message {
    pub title: String,
    pub text: String,
    /// The button that repairs something. The text ends with the question that it answers.
    pub remedy: Option<&'static str>,
}

/// Show a message and wait for the answer. Nothing if there was no way to show it.
///
/// The answer is whether the user wants the remedy.
type Ask<'a> = &'a mut dyn FnMut(&Message) -> Option<bool>;

/// Settings and history, ready to be used.
#[derive(Debug)]
pub(super) struct Profile {
    pub storage: PlatformStorage,
    pub config: AppConfig,
}

/// Damage that a new start with something empty repairs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Damage {
    Database,
    Settings,
}

impl Damage {
    fn behind(error: &anyhow::Error) -> Option<Self> {
        if storage::is_damaged(error.as_ref()) {
            Some(Self::Database)
        } else if config::is_undecodable(error.as_ref()) {
            Some(Self::Settings)
        } else {
            None
        }
    }

    fn question(self, directory: &Path) -> Message {
        let directory = directory.display();
        let text = match self {
            Self::Database => format!(
                "The file with your settings and your history is damaged. ShareR can start with \
                 default settings and an empty history. Your captures stay where they are, and \
                 the damaged file is kept in {directory}.\n\nStart with default settings?"
            ),

            Self::Settings => "Your saved settings are damaged. ShareR can start with default \
                               settings. Your history and your captures stay as they are.\n\n\
                               Start with default settings?"
                .to_owned(),
        };

        Message {
            title: "ShareR cannot read its settings".to_owned(),
            text,
            remedy: Some("Start with default settings"),
        }
    }

    fn repair(self, directory: &Path) -> Result<()> {
        match self {
            Self::Database => storage::set_aside(directory).map(drop),
            Self::Settings => config::set_aside(&PlatformStorage::open_in(directory)?),
        }
    }
}

/// Open the settings and the history, and offer to repair them if they are damaged.
///
/// Returns nothing if the user has read what is wrong, and wants it to stay as it is.
pub(super) fn open_profile(directory: &Path, ask: Ask<'_>) -> Result<Option<Profile>> {
    loop {
        let opened = PlatformStorage::open_in(directory).and_then(|storage| {
            let config = AppConfig::load(&storage)?;

            Ok(Profile { storage, config })
        });
        let error = match opened {
            Ok(profile) => return Ok(Some(profile)),
            Err(error) => error,
        };
        let answer = Damage::behind(&error)
            .and_then(|damage| Some((damage, ask(&damage.question(directory))?)));

        match answer {
            Some((damage, true)) => damage
                .repair(directory)
                .context("failed to put the damaged settings aside")?,

            Some((_, false)) => return Ok(None),

            None => {
                return Err(error.context(format!(
                    "failed to open the settings and the history in {}",
                    directory.display()
                )));
            }
        }
    }
}

/// Say why the program ends, unless a terminal shows it.
pub(super) fn explain(error: &anyhow::Error) {
    crate::prepare_windows_console(true);

    if !std::io::stderr().is_terminal() {
        native::show_message(&obituary(error));
    }
}

/// Tells about failures while the program goes on.
#[derive(Debug, Default)]
pub(super) struct Reporter {
    /// One message is enough, however often somebody clicks the icon in the meantime.
    is_shown: Arc<AtomicBool>,
}

impl Reporter {
    /// Say that the window did not open this time, while `held` captures have no file.
    pub(super) fn window_failed(&self, error: &anyhow::Error, held: usize) {
        let _ = crate::write_error(&mut std::io::stderr().lock(), error);

        if self.is_shown.swap(true, Ordering::AcqRel) {
            return;
        }

        let is_shown = Arc::clone(&self.is_shown);
        let message = sign_of_life(error, held);
        let spawned = std::thread::Builder::new()
            .name("sharer-message".to_owned())
            .spawn(move || {
                native::show_message(&message);
                is_shown.store(false, Ordering::Release);
            });

        if spawned.is_err() {
            self.is_shown.store(false, Ordering::Release);
        }
    }
}

/// What a program without a window says while it goes on.
fn sign_of_life(error: &anyhow::Error, held: usize) -> Message {
    let advice = match held {
        0 => STILL_RUNNING,
        1 => HOLDS_CAPTURE,
        _ => HOLDS_CAPTURES,
    };

    Message {
        title: NO_WINDOW.to_owned(),
        text: format!("{advice}\n\n{}", sentence(error)),
        remedy: None,
    }
}

/// The last words of a program that ends.
fn obituary(error: &anyhow::Error) -> Message {
    let is_window = error.is::<WindowFailure>();
    let reason = sentence(error);

    Message {
        title: if is_window {
            NO_WINDOW
        } else {
            "ShareR cannot start"
        }
        .to_owned(),
        text: if is_window {
            format!("{NO_GRAPHICS}\n\n{reason}")
        } else {
            reason
        },
        remedy: None,
    }
}

/// The reason with everything behind it, written like a sentence.
fn sentence(error: &anyhow::Error) -> String {
    let reason = format!("{error:#}");
    let reason = safe_text(reason.trim_end_matches('.'));
    let mut letters = reason.chars();

    letters
        .next()
        .map_or_default(|first| format!("{}{}.", first.to_uppercase(), letters.as_str()))
}

#[cfg(test)]
mod tests {
    use sharer::{history::HistoryEntry, storage::Storage as _};

    use super::*;

    /// Open the profile and answer every question in the same way.
    fn open(directory: &Path, answer: Option<bool>) -> (Result<Option<Profile>>, Vec<Message>) {
        let mut asked = Vec::new();
        let opened = open_profile(directory, &mut |message| {
            asked.push(message.clone());

            answer
        });

        (opened, asked)
    }

    fn damage_database(directory: &Path) {
        std::fs::write(directory.join("sharer.sqlite3"), b"This is no database.").unwrap();
    }

    #[test]
    fn a_healthy_profile_opens_without_a_question() {
        let directory = tempfile::tempdir().unwrap();
        let (profile, asked) = open(directory.path(), Some(true));

        assert!(profile.unwrap().is_some());
        assert!(asked.is_empty(), "{asked:?}");
    }

    #[test]
    fn a_damaged_database_is_replaced_only_if_the_user_agrees() {
        let directory = tempfile::tempdir().unwrap();

        damage_database(directory.path());

        let (profile, asked) = open(directory.path(), Some(false));

        assert!(profile.unwrap().is_none());
        assert_eq!(asked.len(), 1);
        assert!(asked[0].text.contains("history is damaged"));
        assert!(asked[0].text.ends_with('?'));
        assert_eq!(
            std::fs::read(directory.path().join("sharer.sqlite3")).unwrap(),
            b"This is no database."
        );

        let (profile, asked) = open(directory.path(), Some(true));
        let profile = profile.unwrap().unwrap();

        assert_eq!(asked.len(), 1);
        assert!(!profile.config.behavior.onboarding_complete);
        assert_eq!(
            std::fs::read(directory.path().join("sharer-damaged-1.sqlite3")).unwrap(),
            b"This is no database."
        );
    }

    #[test]
    fn damaged_settings_do_not_cost_the_history() {
        let directory = tempfile::tempdir().unwrap();
        let storage = PlatformStorage::open_in(directory.path()).unwrap();
        let entry = HistoryEntry::local("capture.png".to_owned(), 7, Path::new("/capture.png"));

        storage.write("application", b"{").unwrap();
        storage.insert_history(&entry).unwrap();
        drop(storage);

        let (profile, asked) = open(directory.path(), Some(true));
        let profile = profile.unwrap().unwrap();

        assert_eq!(asked.len(), 1);
        assert!(asked[0].text.contains("history and your captures stay"));
        assert!(
            !profile.config.behavior.onboarding_complete,
            "nothing goes out before somebody has seen the setup"
        );
        assert_eq!(profile.storage.history_page(0, 10).unwrap().len(), 1);
    }

    #[test]
    fn a_question_that_nobody_sees_changes_nothing() {
        let directory = tempfile::tempdir().unwrap();

        damage_database(directory.path());
        let (profile, asked) = open(directory.path(), None);
        let text = sentence(&profile.unwrap_err());

        assert_eq!(asked.len(), 1);
        assert!(text.starts_with("Failed to open the settings and the history in "));
        assert!(text.contains("file is not a database"), "{text}");
        assert!(!directory.path().join("sharer-damaged-1.sqlite3").exists());
    }

    #[test]
    fn a_profile_that_cannot_exist_is_named_without_a_question() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("file");

        std::fs::write(&file, b"no folder").unwrap();
        let (profile, asked) = open(&file, Some(true));
        let message = obituary(&profile.unwrap_err());

        assert!(asked.is_empty(), "{asked:?}");
        assert_eq!(message.title, "ShareR cannot start");
        assert!(message.text.contains(&*file.to_string_lossy()));
        assert_eq!(message.remedy, None);
    }

    #[test]
    fn a_window_that_cannot_open_gets_advice_about_the_graphics() {
        let error = anyhow::anyhow!("no adapter").context(WindowFailure);
        let message = obituary(&error);

        assert_eq!(message.title, NO_WINDOW);
        assert_eq!(
            message.text,
            format!("{NO_GRAPHICS}\n\nFailed to open the application window: no adapter.")
        );
    }

    #[test]
    fn a_program_that_keeps_a_capture_in_memory_says_how_to_save_it() {
        let error = anyhow::anyhow!("no adapter").context(WindowFailure);

        for (held, advice) in [(0, STILL_RUNNING), (1, HOLDS_CAPTURE), (2, HOLDS_CAPTURES)] {
            assert_eq!(
                sign_of_life(&error, held).text,
                format!("{advice}\n\nFailed to open the application window: no adapter.")
            );
        }
    }
}
