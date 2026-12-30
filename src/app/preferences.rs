//! Saving settings as one transaction with native shortcut and startup rollback.

use std::io::ErrorKind;

use anyhow::{Context as _, Error, Result};
use global_hotkey::hotkey::{Code, Modifiers};
use sharer::config::{AppConfig, HistoryView, SettingsMode, ShortcutConfig};

use super::{
    desktop::Desktop,
    settings,
    state::{
        NoticeArea, RefusedFolder, SettingsRefusal, ShortcutConflict, ShortcutSlot, Status,
        StatusKind, Tone, append_sentence,
    },
};
use crate::hotkeys::{
    Hotkeys, captured_shortcut, harmful_shortcut, is_same_shortcut, price_of_shortcut, remedy,
    validate_shortcuts,
};

impl Desktop {
    /// Validate the draft and make it the saved configuration.
    ///
    /// The reason stands in the state if that is not possible, and the draft stays as it is.
    pub(crate) fn save_settings(&mut self) {
        self.save_settings_and(|_| ());
    }

    /// Save the draft, and go on with `then` if that was possible.
    pub(super) fn save_settings_and(&mut self, then: impl FnOnce(&mut Self) + Send + 'static) {
        if self.state.work.is_busy() {
            return;
        }

        self.finish_shortcut_recording();

        let draft = self.state.settings.draft.clone();
        let saved = self.config.clone();

        self.ask_drive(NoticeArea::Application, move || {
            let refused = settings::refused_folder(&draft, &saved);

            move |desktop: &mut Self| {
                // A draft that has changed meanwhile has another button to save it.
                if draft != desktop.state.settings.draft {
                    return;
                }

                // Something else was begun before the drive has answered.
                if let Some(wait) = desktop.state.work.refusal() {
                    if desktop.state.settings.dirty {
                        desktop.show_settings_error(&anyhow::anyhow!("{wait}, then save again"));
                    }

                    return;
                }

                desktop.save_checked_settings(refused);

                if !desktop.state.settings.dirty {
                    then(desktop);
                }
            }
        });
    }

    /// Drop the draft and show the saved configuration again.
    pub(crate) fn discard_settings(&mut self) {
        if self.state.work.is_busy() {
            return;
        }

        self.finish_shortcut_recording();
        self.reset_settings_draft();
        self.tell(
            Status::new(Tone::Neutral, "Changes discarded", settings::SAVED_DETAIL)
                .of_kind(StatusKind::ChangesDiscarded),
        );
    }

    /// Switch between the simple and the advanced settings, and remember the choice.
    pub(crate) fn set_settings_mode(&mut self, mode: SettingsMode) {
        if mode == self.config.settings_mode {
            return;
        }

        match self.config.save_settings_mode(&self.storage, mode) {
            Ok(()) => self.state.settings.draft.settings_mode = mode,

            Err(error) => {
                let reason = why_not_stored(&error);

                self.show_settings_error(
                    &error.context(format!("Could not remember the settings view: {reason}")),
                );
            }
        }
    }

    /// Remember whether the history shows a list or pictures.
    pub(crate) fn set_history_view(&mut self, view: HistoryView) {
        if view == self.config.history_view {
            return;
        }

        match self.config.save_history_view(&self.storage, view) {
            Ok(()) => self.state.settings.draft.history_view = view,

            Err(error) => self.notify(
                NoticeArea::History,
                format!("Could not remember this view: {error}"),
                true,
            ),
        }
    }

    /// Copy every technical cause of the last failure, for whoever has to look for it.
    pub(crate) fn copy_settings_error(&mut self) {
        let error = self.state.settings.error.as_ref();
        let chain = error.map_or_else(String::new, |error| error.chain.clone());

        self.copy_text(NoticeArea::Application, "Details", &chain);
    }

    /// Say why the draft was not saved.
    ///
    /// While a job runs, the status belongs to the job, and only the settings page has the reason.
    pub(super) fn show_settings_error(&mut self, error: &Error) {
        let from_storage = error.downcast_ref::<StorageRefused>();
        let error = SettingsRefusal {
            reason: from_storage.map_or_else(|| error.to_string(), |refused| refused.0.clone()),
            is_from_storage: from_storage.is_some(),
            chain: format!("{error:#}"),
        };

        if !self.state.work.is_busy() {
            self.tell(
                Status::new(Tone::Failure, "Settings not saved", error.to_string())
                    .of_kind(StatusKind::SettingsRefused),
            );
        }

        self.state.settings.error = Some(error);
    }

    /// Make `next` the saved configuration, or leave everything as it was.
    ///
    /// The native registrations change first, because only the system knows if they succeed.
    /// Every failure restores what was active before.
    pub(super) fn apply_settings(&mut self, next: AppConfig) -> Result<()> {
        let known = self.config.clone();

        self.apply_answers(next, &known)
    }

    /// The same, but whatever is different from `known` counts as an answer of the user.
    ///
    /// An answer is stored even if another process has stored something else meanwhile.
    pub(super) fn apply_answers(&mut self, next: AppConfig, known: &AppConfig) -> Result<()> {
        let previous = self.config.clone();
        let startup_changed = next.behavior.start_at_login != previous.behavior.start_at_login;
        let shortcuts_changed = next.shortcuts != previous.shortcuts;

        if shortcuts_changed {
            validate_shortcuts(&next.shortcuts)?;
        }

        if startup_changed {
            crate::autostart::set_enabled(next.behavior.start_at_login)?;
            // There is only one entry, whoever has written it.
            self.state.other_copy_at_login = None;
        }

        if shortcuts_changed {
            self.register_shortcuts(&next.shortcuts);
        }

        if let Err(error) = next.save_changes(known, &self.storage) {
            let mut reason = why_not_stored(&error);

            if shortcuts_changed {
                self.register_shortcuts(&previous.shortcuts);
            }

            if startup_changed
                && let Err(error) = crate::autostart::set_enabled(previous.behavior.start_at_login)
            {
                add_consequence(&mut reason, &error);
            }

            return Err(error.context(StorageRefused(reason)));
        }

        let goes_elsewhere = next.upload_target() != previous.upload_target()
            || next.privacy.require_tor != previous.privacy.require_tor;

        self.config = next;

        if goes_elsewhere {
            self.forget_refusals();
        }

        self.reset_settings_draft();
        self.tell(Status::settings_saved());

        Ok(())
    }

    /// Save one choice that was made outside the settings page.
    ///
    /// Whatever else is unsaved there stays as it is.
    pub(super) fn apply_beside_draft(&mut self, choose: impl Fn(&mut AppConfig)) -> Result<()> {
        let settings = &self.state.settings;
        let draft = settings.dirty.then(|| settings.draft.clone());
        let mut next = self.config.clone();

        choose(&mut next);
        self.apply_settings(next)?;

        if let Some(mut draft) = draft {
            choose(&mut draft);
            self.edit_settings(|current| *current = draft);
        }

        Ok(())
    }

    /// Listen for a new shortcut. The registered ones must not fire meanwhile.
    pub(crate) fn start_shortcut_recording(&mut self, slot: ShortcutSlot) {
        if self.state.work.is_busy() {
            return;
        }

        self.hotkeys = None;
        self.state.settings.recording = Some(slot);
        self.state.settings.recorded = Some(slot);
        self.state.settings.recording_hint.clear();
        self.state.settings.conflict = None;
        self.show_shortcuts();
    }

    /// Stop listening without changing anything.
    pub(crate) fn finish_shortcut_recording(&mut self) {
        if self.state.settings.recording.take().is_some() {
            self.state.settings.recording_hint.clear();
            self.register_shortcuts(&self.config.shortcuts.clone());
        }
    }

    /// A key was pressed while a shortcut field was listening.
    ///
    /// `code` is `None` for keys without a physical identity.
    /// Escape and Backspace answer the field, but only without a modifier.
    /// A key that cannot be used leaves the field listening, so that the next one can be tried.
    pub(crate) fn record_shortcut_key(&mut self, modifiers: Modifiers, code: Option<Code>) {
        let Some(slot) = self.state.settings.recording else {
            return;
        };

        match code {
            Some(Code::Escape) if modifiers.is_empty() => self.finish_shortcut_recording(),

            Some(Code::Backspace | Code::Delete) if modifiers.is_empty() => {
                self.remove_shortcut(slot);
            }

            _ => match usable_shortcut(modifiers, code) {
                Ok(Some(shortcut)) => {
                    self.finish_shortcut_recording();
                    self.offer_shortcut(slot, shortcut);
                }

                // A modifier alone: wait for the key that completes the shortcut.
                Ok(None) => {}

                Err(reason) => self.state.settings.recording_hint = reason.to_string(),
            },
        }
    }

    /// Switch one shortcut off in the draft.
    pub(crate) fn remove_shortcut(&mut self, slot: ShortcutSlot) {
        self.finish_shortcut_recording();
        self.state.settings.recording_hint.clear();
        self.draft_shortcut(slot, String::new());
    }

    /// Give the recorded combination to the field it was recorded for.
    ///
    /// The action that used it before has no shortcut then.
    pub(crate) fn take_shortcut_over(&mut self) {
        let settings = &mut self.state.settings;

        if let Some(conflict) = settings.conflict.take()
            && let Some(slot) = settings.recorded
        {
            self.edit_settings(|draft| conflict.owner.get_mut(&mut draft.shortcuts).clear());
            self.offer_shortcut(slot, conflict.shortcut);
        }
    }

    /// Ask again for the shortcuts that another app had when they were asked for.
    pub(super) fn retry_shortcuts(&mut self) {
        if self.hotkeys.as_mut().is_some_and(Hotkeys::retry) {
            self.show_shortcuts();
        }
    }

    /// Say which of the shortcuts work.
    pub(super) fn show_shortcuts(&mut self) {
        let settings = &mut self.state.settings;

        settings.hotkeys = match &self.hotkeys {
            None => Status::new(Tone::Neutral, "Shortcuts paused while recording", ""),

            Some(hotkeys) => {
                settings.dead_shortcuts.clone_from(hotkeys.dead());

                if !hotkeys.dead().is_empty() {
                    Status::new(
                        Tone::Caution,
                        "Not all shortcuts work",
                        remedy(hotkeys.dead()),
                    )
                } else if hotkeys.are_active() {
                    Status::new(Tone::Success, "Shortcuts active", "")
                } else {
                    Status::new(Tone::Neutral, "Shortcuts disabled", "")
                }
            }
        };
    }

    /// The drive has told whether the chosen folder takes captures.
    fn save_checked_settings(&mut self, refused: Option<RefusedFolder>) {
        let is_refused = refused.is_some();

        self.state.settings.refused_folder = refused;

        if is_refused {
            return;
        }

        match settings::validated(&self.state.settings.draft, &self.config) {
            Ok(next) => {
                if let Err(error) = self.apply_settings(next) {
                    self.show_settings_error(&error);
                }
            }

            Err(error) => self.show_settings_error(&error),
        }
    }

    /// Replace the shortcuts that the system knows, and say what became of them.
    fn register_shortcuts(&mut self, shortcuts: &ShortcutConfig) {
        // The old registrations have to go first, or a swap would conflict with itself.
        self.hotkeys = None;
        self.hotkeys = Some(if self.state.abilities.hears_shortcuts {
            Hotkeys::register(shortcuts)
        } else {
            Hotkeys::none()
        });
        self.show_shortcuts();
    }

    /// Draft a combination, or ask first when another action uses it.
    fn offer_shortcut(&mut self, slot: ShortcutSlot, shortcut: String) {
        let settings = &mut self.state.settings;
        let owner = ShortcutSlot::ALL
            .into_iter()
            .filter(|other| *other != slot)
            .find(|other| is_same_shortcut(other.get(&settings.draft.shortcuts), &shortcut));

        if let Some(owner) = owner {
            settings.conflict = Some(ShortcutConflict { owner, shortcut });

            return;
        }

        let refusal = self
            .hotkeys
            .as_mut()
            .and_then(|hotkeys| hotkeys.trial(&shortcut));

        // The field shows the new keys. Only what they cost is worth a word.
        settings.recording_hint = price_of_shortcut(&shortcut)
            .filter(|_| refusal.is_none())
            .unwrap_or_default();

        // They can be saved all the same, because the other app may end.
        match refusal {
            Some(why) => settings.refused_shortcuts.insert(shortcut.clone(), why),
            None => settings.refused_shortcuts.remove(&shortcut),
        };

        self.draft_shortcut(slot, shortcut);
    }

    fn draft_shortcut(&mut self, slot: ShortcutSlot, shortcut: String) {
        self.state.settings.recorded = Some(slot);
        self.edit_settings(|draft| *slot.get_mut(&mut draft.shortcuts) = shortcut);
    }
}

/// The saved spelling of a pressed key, or why it is refused.
///
/// A modifier alone is neither: it waits for the key that completes the shortcut.
fn usable_shortcut(modifiers: Modifiers, code: Option<Code>) -> Result<Option<String>> {
    let code = code.context("This key cannot be used as a global shortcut")?;

    match harmful_shortcut(modifiers, code) {
        Some(reason) => Err(Error::msg(reason)),
        None => captured_shortcut(modifiers, code),
    }
}

/// The obstacle, in words that tell what to do about it.
fn why_not_stored(error: &Error) -> String {
    match settings::io_kind(error) {
        Some(ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) => {
            "ShareR cannot write to its settings file".to_owned()
        }

        Some(ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => "the disk is full".to_owned(),

        Some(ErrorKind::ResourceBusy) => "another program is using the ShareR database".to_owned(),

        // The technical causes stand next to it, see `SettingsRefusal::chain`.
        _ => error.to_string(),
    }
}

/// Say that login startup did not come back either, after what has failed first.
fn add_consequence(reason: &mut String, error: &Error) {
    append_sentence(
        reason,
        &format!("Start at login could not be restored: {error}"),
    );
}

/// The settings are valid, and the storage has not taken them for this reason.
#[derive(Debug)]
struct StorageRefused(String);

impl std::fmt::Display for StorageRefused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Could not save settings: {}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_restoration_does_not_hide_what_failed_first() {
        let mut reason = "the disk is full".to_owned();

        add_consequence(&mut reason, &Error::msg("no session"));

        assert_eq!(
            reason,
            "the disk is full. Start at login could not be restored: no session"
        );
    }
}
