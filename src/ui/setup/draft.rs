//! What the setup shows of the controller's draft, in words.
//!
//! It is read anew after every change, and there is only this one copy of it.
//! The controller empties its draft as soon as the setup is finished.
//! The last copy stays then, so that the last step does not change while it leaves the window.

use gpui_kit::SharedString;
use sharer::{config::AppConfig, storage, upload::UploaderKind};

use crate::{
    app::{
        desktop::Desktop,
        state::{ShortcutSlot, Tone, WizardStep},
    },
    ui::{
        changes::{self, Change},
        hosts::{HostDraft, HostField, Problem},
        lifetime::Promise,
        voice::News,
        words::{self, COMPUTER},
    },
};

pub(super) const NOT_PUBLIC: &str = "Not public";

/// Why the setup is open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Occasion {
    /// Nothing was ever configured. There is nothing to go back to.
    FirstRun,
    /// "Run setup again" in the settings.
    Restart,
    /// "Reset settings" in the settings.
    Reset,
}

/// What the program does by itself, apart from uploads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Habits {
    pub plays_sound: bool,
    pub starts_at_login: bool,
}

/// Everything about the draft that both halves of the setup show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    pub occasion: Occasion,
    pub step: WizardStep,
    /// The host that was chosen, even while nothing is uploaded by itself.
    pub host: Option<UploaderKind>,
    /// The host behind the button "Upload" as soon as the setup is finished.
    pub button: UploaderKind,
    /// What pressing "Upload" does then, while nothing is uploaded by itself.
    pub on_request: SharedString,
    /// The name of the host, or the address of the own server.
    pub host_name: SharedString,
    pub promise: Promise,
    /// Every new capture is uploaded without being asked for.
    pub uploads: bool,
    /// New captures are kept on this computer.
    pub saves: bool,
    pub habits: Habits,
    /// What starting at login leads to.
    pub login: SharedString,
    pub copies_link: bool,
    pub folder: Folder,
    /// The keys that start a capture, if they do.
    pub shortcut: Option<SharedString>,
    /// Why the saved keys do nothing.
    pub dead_shortcut: Option<SharedString>,
    /// How a capture starts without keys.
    pub keyless: &'static str,
    /// Said above the buttons, because it belongs to nothing that is seen in the step.
    pub note: Option<Note>,
    /// The field that keeps the setup from going on. It says so itself.
    pub incomplete: Option<HostField>,
    /// What finishing a setup that was opened again changes.
    pub changes: Vec<Change>,
}

/// Where new captures are saved.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Folder {
    pub path: SharedString,
    /// The path without the way to the home folder.
    pub name: SharedString,
    /// Why nothing can be saved there.
    pub error: Option<SharedString>,
}

/// Something about the setup as a whole.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Note {
    pub tone: Tone,
    pub words: SharedString,
}

impl Draft {
    /// Read the draft of the controller.
    ///
    /// `suggested` is the host that uploads would go to if none was chosen yet.
    pub(super) fn of(desktop: &Desktop, suggested: UploaderKind) -> Self {
        let state = &desktop.state;
        let wizard = &state.wizard;
        let saved = desktop.config();
        let defaults = AppConfig::default();
        // Whatever the setup does not ask for is what finishing it leaves behind.
        let others = if wizard.reset { &defaults } else { saved };
        let connection = HostDraft::Setup.connection(desktop);
        let kind = wizard.provider.unwrap_or(suggested);
        let uploads = wizard.provider.is_some() && wizard.draft.behavior.auto_upload_captures;
        let occasion = if wizard.reset {
            Occasion::Reset
        } else if saved.behavior.onboarding_complete {
            Occasion::Restart
        } else {
            Occasion::FirstRun
        };
        let problem = (!wizard.error.is_empty())
            .then(|| connection.problem())
            .flatten();
        // The first setup changes everything, and the review of it names nothing twice.
        let compares = occasion != Occasion::FirstRun && wizard.step == WizardStep::Review;
        let result = desktop.setup_result();
        // The host of uploads that were given up again is not saved, so nobody may promise it.
        let outcome = result.as_ref().unwrap_or(saved);
        // The defaults were not asked for yet.
        let settings = &state.settings;
        let dead_shortcut =
            words::dead_shortcut(settings, saved, ShortcutSlot::Region).filter(|_| !wizard.reset);

        Self {
            occasion,
            step: wizard.step,
            host: wizard.provider,
            button: outcome.uploader_kind,
            on_request: upload_on_request(outcome),
            host_name: words::host_at(kind, &wizard.draft.uploader_url),
            promise: Promise::of_uploader(
                kind,
                wizard.draft.lifetime_seconds,
                wizard.draft.litterbox_retention,
            ),
            uploads,
            saves: wizard.draft.behavior.save_captures || !uploads,
            habits: Habits {
                plays_sound: wizard.draft.behavior.completion_sound,
                starts_at_login: wizard.draft.behavior.start_at_login,
            },
            login: words::start_at_login(state),
            copies_link: others.behavior.copy_link_after_upload,
            folder: folder(&wizard.draft.capture_directory, &wizard.folder_error),
            shortcut: words::saved_shortcut(others, ShortcutSlot::Region)
                .filter(|_| state.abilities.hears_shortcuts && dead_shortcut.is_none()),
            keyless: if state.abilities.hears_shortcuts {
                "Start it from the Capture page, or choose a shortcut in Settings."
            } else {
                "Start it from the Capture page. Settings show how a key can do it."
            },
            dead_shortcut,
            incomplete: problem.as_ref().and_then(|problem| problem.field),
            note: note(&wizard.error, wizard.hint, problem),
            changes: result
                .as_ref()
                .filter(|_| compares)
                .map_or_default(|result| changes::between(saved, result)),
        }
    }

    /// Whether there is something to go back to.
    pub(super) fn can_cancel(&self) -> bool {
        self.occasion != Occasion::FirstRun
    }

    /// What becomes of new captures, for the place where it is chosen.
    ///
    /// The time is a matter of the host. It stands in the list and in the summary.
    /// Without it these words are as long for every host, so that nothing moves below them.
    pub(super) const fn upload_sentence(&self) -> &'static str {
        if self.copies_link {
            "Copies a link that anyone can open."
        } else {
            "Creates a link that anyone can open."
        }
    }

    /// The place of a capture on this computer: its name, and which folder it is.
    pub(super) fn here(&self) -> (SharedString, SharedString) {
        if self.saves {
            (words::on_this_computer(), self.folder.name.clone())
        } else {
            (
                format!("Not on this {COMPUTER}").into(),
                "Only as a link".into(),
            )
        }
    }

    /// Whether a new capture would really get a link.
    pub(super) fn is_public(&self) -> bool {
        self.uploads && self.host.is_some_and(UploaderKind::is_available)
    }

    /// The public place of a capture.
    pub(super) fn public(&self) -> SharedString {
        if self.is_public() {
            self.public_at_the_host()
        } else {
            NOT_PUBLIC.into()
        }
    }

    /// The same if it is uploaded, whether or not this happens by itself.
    pub(super) fn public_at_the_host(&self) -> SharedString {
        match &self.promise {
            // The own server is only asked. Whether it follows is not known.
            Promise::After(time) if self.host != Some(UploaderKind::Custom) => {
                format!("Public for {time}").into()
            }

            _ => "Public".into(),
        }
    }
}

/// What pressing "Upload" does with this configuration.
fn upload_on_request(config: &AppConfig) -> SharedString {
    let host = config.uploader_kind;

    // It is kept until another one is chosen.
    if !host.is_available() {
        return format!("{} no longer works", host.name()).into();
    }

    // Its address may be long, and whether it follows a time is not known.
    if host == UploaderKind::Custom {
        return "Creates a link on your server".into();
    }

    let host = Promise::of(config).host_and_time(host.name());

    format!("Creates a link on {}", words::together(&host)).into()
}

fn folder(directory: &str, error: &str) -> Folder {
    let path = storage::capture_directory_or_default(directory).ok();
    let error = (!error.is_empty()).then(|| {
        // The number of the error helps nobody here.
        let error = error.split(" (os error").next().unwrap_or(error);

        words::reason(error)
    });

    Folder {
        name: path
            .as_deref()
            .map_or_else(|| "Pictures/ShareR".into(), words::from_home),
        path: path.map_or_default(|path| words::safe(&path.to_string_lossy())),
        error,
    }
}

/// What keeps the setup from going on, wherever the page says it.
pub(in crate::ui) fn spoken(desktop: &Desktop) -> News {
    let wizard = &desktop.state.wizard;

    if !wizard.visible {
        return News::Nothing;
    }

    let problem = (!wizard.error.is_empty())
        .then(|| HostDraft::Setup.connection(desktop).problem())
        .flatten();

    if let Some(problem) = problem {
        return News::of(Tone::Failure, [problem.words.as_ref()]);
    }

    for error in [&wizard.error, &wizard.folder_error] {
        if !error.is_empty() {
            return News::of(Tone::Failure, [words::reason(error).as_ref()]);
        }
    }

    News::of(Tone::Neutral, [wizard.hint])
}

/// The words of the host list are the next step. The others come from the core.
fn note(error: &str, hint: &'static str, problem: Option<Problem>) -> Option<Note> {
    let failure = |words| {
        let tone = Tone::Failure;

        Some(Note { tone, words })
    };

    match problem {
        // It is said where it can be solved.
        Some(Problem { field: Some(_), .. }) => None,

        Some(Problem { words, .. }) => failure(words),

        None if !error.is_empty() => failure(words::reason(error)),

        None => (!hint.is_empty()).then(|| Note {
            tone: Tone::Neutral,
            words: hint.into(),
        }),
    }
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use super::*;
    use crate::app::shell::testing::LoneDesktop;

    fn draft(change: impl FnOnce(&mut Desktop)) -> Draft {
        let mut lone = LoneDesktop::new();

        change(lone.desktop());
        Draft::of(lone.desktop(), UploaderKind::Litterbox)
    }

    fn uploading_to(kind: UploaderKind) -> Draft {
        draft(|desktop| {
            desktop.edit_wizard(|wizard| {
                wizard.provider = Some(kind);
                wizard.draft.behavior.auto_upload_captures = true;
            });
        })
    }

    #[test]
    fn a_host_alone_makes_nothing_public() {
        let draft = draft(|desktop| {
            desktop.edit_wizard(|wizard| wizard.provider = Some(UploaderKind::Litterbox));
        });

        assert!(!draft.uploads);
        assert!(draft.saves);
        assert_eq!(draft.public(), "Not public");
    }

    #[test]
    fn a_link_only_has_an_end_that_the_host_promises() {
        assert_eq!(
            uploading_to(UploaderKind::Litterbox).public(),
            "Public for 3 days"
        );
        assert_eq!(uploading_to(UploaderKind::Catbox).public(), "Public");
        assert_eq!(uploading_to(UploaderKind::Sul).public(), "Public");

        let own = draft(|desktop| {
            desktop.edit_wizard(|wizard| {
                wizard.provider = Some(UploaderKind::Custom);
                wizard.draft.behavior.auto_upload_captures = true;
                wizard.draft.lifetime_seconds = 3_600;
            });
            desktop.edit_wizard_endpoint("https://uploads.example/upload".to_owned());
        });

        assert_eq!(own.public(), "Public");
        assert_eq!(own.host_name, "uploads.example");
    }

    #[test]
    fn captures_without_a_link_are_always_kept() {
        let keep_nothing = |uploads| {
            draft(|desktop| {
                desktop.edit_wizard(|wizard| {
                    wizard.draft.behavior.save_captures = false;
                    wizard.provider = uploads;
                    wizard.draft.behavior.auto_upload_captures = true;
                });
            })
        };

        assert!(keep_nothing(None).saves);
        assert!(!keep_nothing(Some(UploaderKind::Litterbox)).saves);
    }

    #[test]
    fn a_host_that_closed_promises_nothing() {
        for closed in [UploaderKind::Vgy, UploaderKind::Uguu] {
            assert_eq!(uploading_to(closed).public(), "Not public");
        }
    }

    #[test]
    fn a_mistake_is_said_once() {
        let attempt = |provider| {
            draft(|desktop| {
                desktop.edit_wizard(|wizard| wizard.provider = Some(provider));
                desktop.continue_setup();
            })
        };
        let missing = attempt(UploaderKind::Custom);
        let closed = attempt(UploaderKind::Vgy);

        assert_eq!(missing.incomplete, Some(HostField::Address));
        assert_eq!(missing.note, None);
        assert_eq!(closed.incomplete, None);
        assert_eq!(closed.note.unwrap().tone, Tone::Failure);
    }

    #[test]
    fn a_folder_that_cannot_be_used_says_why() {
        let folder = folder("captures", "Permission denied (os error 13)");

        assert_eq!(folder.error.as_deref(), Some("Permission denied."));
    }

    #[test]
    fn numbers_stay_beside_their_units() {
        let uploading = uploading_to(UploaderKind::Litterbox);

        assert_eq!(
            uploading.on_request,
            "Creates a link on Litterbox, 3\u{a0}days"
        );
    }
}
