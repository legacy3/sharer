//! Keys for the selected capture, the same on Capture and in History.
//!
//! The main window receives them wherever the focus is and asks the page that is shown.
//! They rest while a text field, a menu, or a dialog has the focus.
//! Enter belongs to the list of records alone, because it presses buttons everywhere else.
//! Menus and tooltips show the key of a verb: use [`key_of`], [`explained`], and [`verb_icon`].

use gpui_kit::{
    Action, App, KeyBinding, Window, actions,
    component::{Placement, button::Button, menu::ShowContextMenu},
};

use super::{
    actions::quiet_icon,
    picker, popup,
    verbs::{Subject, Verb},
};
use crate::app::artifact::CaptureTarget;

/// Key context of the main window.
pub(crate) const WINDOW: &str = "ShareR";

/// Key context of the list of records, inside of [`WINDOW`].
pub(crate) const RECORDS: &str = "Records";

/// Text fields and menus have their own use for the same keys.
const UNLESS_TYPING: &str = "ShareR && !Input && !PopupMenu";

actions!(
    sharer,
    [
        /// Copy the public link of the selected capture, or else its image or its file.
        CopyCapture,
        /// Upload the selected capture.
        UploadCapture,
        /// Open the file of the selected capture.
        OpenCapture,
        /// Show the file of the selected capture in its folder.
        ShowCaptureInFolder,
        /// Ask whether to delete the file of the selected capture.
        DeleteCapture,
        /// Show the selected record on the Capture page.
        ShowLarge,
    ]
);

/// What a key asks for. The selected capture decides which verb that is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Command {
    Copy,
    Upload,
    Open,
    ShowInFolder,
    Delete,
}

impl Command {
    /// What it does with this capture, or nothing if the capture does not offer it.
    ///
    /// Run the verb as the menu of the page does, so that a button can answer "Copied".
    pub(crate) fn verb(self, subject: Subject) -> Option<Verb> {
        let verb = match self {
            Self::Copy => subject.primary_copy()?,
            Self::Upload => Verb::Upload,
            Self::Open => Verb::Open,
            Self::ShowInFolder => Verb::ShowInFolder,
            Self::Delete => Verb::DeleteLocalFile,
        };

        subject.offers(verb).then_some(verb)
    }
}

/// Register the keys. The last one of an action is the one that menus show.
pub(crate) fn bind_keys(cx: &mut App) {
    let when = Some(UNLESS_TYPING);
    let [copy, upload, open, folder] = if cfg!(target_os = "macos") {
        ["cmd-c", "cmd-u", "cmd-o", "cmd-e"]
    } else {
        ["ctrl-c", "ctrl-u", "ctrl-o", "ctrl-e"]
    };

    cx.bind_keys([
        KeyBinding::new(copy, CopyCapture, when),
        KeyBinding::new(upload, UploadCapture, when),
        KeyBinding::new(open, OpenCapture, when),
        KeyBinding::new(folder, ShowCaptureInFolder, when),
        KeyBinding::new("delete", DeleteCapture, when),
        KeyBinding::new("space", ShowLarge, Some(RECORDS)),
        KeyBinding::new("enter", ShowLarge, Some(RECORDS)),
        // The kit knows only Shift+F10, and most keyboards have a key for it.
        KeyBinding::new("menu", ShowContextMenu, None),
    ]);

    picker::bind_keys(cx);
    popup::bind_keys(cx);

    // The key named "delete" on a Mac keyboard is the backspace of others.
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("cmd-backspace", DeleteCapture, when)]);
    }
}

/// Whether the focus is where the arrow keys and their neighbors have another use.
///
/// A menu opens inside of the element that it belongs to, which sees every key as well.
pub(crate) fn are_arrows_taken(window: &Window) -> bool {
    const TAKERS: [&str; 3] = ["Input", "NumberInput", popup::CONTEXT];

    window
        .context_stack()
        .iter()
        .any(|context| TAKERS.iter().any(|taker| context.contains(taker)))
}

/// The action whose key does the same as this verb.
pub(crate) fn key_of(verb: Verb, subject: Subject) -> Option<Box<dyn Action>> {
    match verb {
        Verb::CopyLink | Verb::CopyImage | Verb::CopyFile
            if subject.primary_copy() == Some(verb) =>
        {
            Some(Box::new(CopyCapture))
        }

        Verb::Upload => Some(Box::new(UploadCapture)),

        Verb::Open => Some(Box::new(OpenCapture)),

        Verb::ShowInFolder => Some(Box::new(ShowCaptureInFolder)),

        Verb::DeleteLocalFile => Some(Box::new(DeleteCapture)),

        Verb::ShowLarge if matches!(subject.target, CaptureTarget::Row(_)) => {
            Some(Box::new(ShowLarge))
        }

        _ => None,
    }
}

/// Give a button with a label a tooltip that says what happens, with its key.
///
/// It opens below, because the words that explain the button stand above it.
pub(crate) fn explained(button: Button, verb: Verb, subject: Subject) -> Button {
    with_key(button, subject.hint(verb), verb, subject).tooltip_placement(Placement::Bottom)
}

/// An icon without a surface for one verb. The tooltip shows its name and its key.
pub(crate) fn verb_icon(id: &'static str, verb: Verb, subject: Subject) -> Button {
    let button = quiet_icon(id, verb.icon(), verb.label());

    with_key(button, verb.label(), verb, subject)
}

fn with_key(button: Button, words: &'static str, verb: Verb, subject: Subject) -> Button {
    match key_of(verb, subject) {
        Some(action) => button.tooltip_with_action(words, action.as_ref(), Some(WINDOW)),
        None => button.tooltip(words),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::verbs::{FileKind, Link, Listing};

    fn subject(link: Link, file: FileKind) -> Subject {
        Subject {
            target: CaptureTarget::Latest,
            entry_id: 1,
            listing: Listing::Loaded,
            link,
            file,
            is_hdr: false,
            has_deletion_link: false,
        }
    }

    #[test]
    fn the_copy_key_does_what_the_primary_button_does() {
        let copy = |link, file| Command::Copy.verb(subject(link, file));

        assert_eq!(copy(Link::Works, FileKind::Image), Some(Verb::CopyLink));
        assert_eq!(copy(Link::Ended, FileKind::Image), Some(Verb::CopyImage));
        assert_eq!(copy(Link::Ended, FileKind::Other), Some(Verb::CopyFile));
        assert_eq!(copy(Link::Ended, FileKind::Missing), None);
    }

    #[test]
    fn only_the_primary_copy_shows_the_key() {
        let shared = subject(Link::Works, FileKind::Image);

        assert!(key_of(Verb::CopyLink, shared).is_some());
        assert!(key_of(Verb::CopyFile, shared).is_none());
    }

    #[test]
    fn a_key_does_nothing_that_the_menu_does_not_offer() {
        let shared = subject(Link::Works, FileKind::Image);
        let link_only = subject(Link::Works, FileKind::Missing);

        assert_eq!(Command::Upload.verb(shared), None);
        assert_eq!(Command::Delete.verb(link_only), None);
    }
}
