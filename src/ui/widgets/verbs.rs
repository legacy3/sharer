//! Everything that can be done with one capture, each with one name and one icon.
//!
//! Buttons, menus, and keys take the words from here, so a command has one name.
//! [`Subject::offers`] is the only place that decides what is possible.

use std::path::Path;

use gpui_kit::{App, SharedString, Window};
use sharer::clipboard::is_image;

use crate::{
    app::{
        artifact::CaptureTarget,
        desktop::Desktop,
        history::{FILE_GONE, HistoryRow, LocalFileAction, RECORD_IS_SENT, RowToken},
        picture_file::Picture,
        shell,
        state::{Page, SettingsSection, UiState},
    },
    ui::{assets::Lucide, lifetime::LinkState, window, words::by_system},
};

/// What the local file of a capture can be used for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FileKind {
    Missing,
    /// Its pixels can be pasted into other applications.
    Image,
    /// A recording, or anything else that was uploaded.
    Other,
}

impl FileKind {
    fn of(path: &str) -> Self {
        if is_image(Path::new(path)) {
            Self::Image
        } else {
            Self::Other
        }
    }

    pub(crate) const fn exists(self) -> bool {
        !matches!(self, Self::Missing)
    }
}

/// What the public link of a capture is good for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Link {
    Missing,
    Works,
    /// The host has promised that it does not work any more.
    Ended,
}

impl Link {
    const fn of(state: &LinkState) -> Self {
        match state {
            LinkState::Private | LinkState::Unanswered => Self::Missing,
            LinkState::Open { .. } | LinkState::Soon { .. } => Self::Works,
            LinkState::Ended { .. } => Self::Ended,
        }
    }
}

/// Where the history lists a capture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Listing {
    Missing,
    /// Its number leads to a page that is not loaded.
    Elsewhere,
    /// A loaded row was compared with the capture. Whatever deletes needs that.
    Loaded,
}

impl Listing {
    fn of_latest(state: &UiState) -> Self {
        if latest_row(state).is_some() {
            Self::Loaded
        } else if state.latest_is_recorded() {
            Self::Elsewhere
        } else {
            Self::Missing
        }
    }
}

/// A capture together with everything that decides which commands make sense.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Subject {
    pub target: CaptureTarget,
    pub entry_id: i64,
    pub listing: Listing,
    pub link: Link,
    pub file: FileKind,
    /// The clipboard takes only the standard version of the picture.
    pub is_hdr: bool,
    pub has_deletion_link: bool,
}

impl Subject {
    /// The result on the Capture page.
    pub(crate) fn latest(state: &UiState) -> Self {
        let receipt = &state.latest.receipt;
        let link = LinkState::of_receipt(receipt);

        Self {
            target: CaptureTarget::Latest,
            entry_id: receipt.entry_id,
            listing: Listing::of_latest(state),
            link: Link::of(&link),
            file: if receipt.local_path.is_empty() {
                FileKind::Missing
            } else {
                FileKind::of(&receipt.local_path)
            },
            is_hdr: state.latest.preview.picture().is_some_and(Picture::is_hdr),
            has_deletion_link: !receipt.delete_url.is_empty(),
        }
    }

    /// A row of the history. Whether it is HDR is written in its file, see [`Head::is_hdr`].
    pub(crate) fn row(row: &HistoryRow) -> Self {
        let state = LinkState::of_row(row);

        Self {
            target: CaptureTarget::Row(row.token),
            entry_id: row.token.entry_id,
            listing: Listing::Loaded,
            link: Link::of(&state),
            file: if row.has_local_file() {
                FileKind::of(&row.local_path)
            } else {
                FileKind::Missing
            },
            is_hdr: false,
            has_deletion_link: !row.delete_link.is_empty(),
        }
    }

    pub(crate) const fn has_file(&self) -> bool {
        self.file.exists()
    }

    /// Whether a command makes sense for this capture.
    ///
    /// It can still have to wait, see [`refusal`].
    pub(crate) fn offers(&self, verb: Verb) -> bool {
        let has_link = self.link == Link::Works;
        let has_row = self.listing == Listing::Loaded;

        match verb {
            Verb::ShowLarge => true,
            Verb::ShowInHistory => self.listing != Listing::Missing,
            Verb::RemoveFromHistory => has_row,
            Verb::CopyLink | Verb::OpenLink => has_link,
            Verb::CopyImage => self.file == FileKind::Image,
            Verb::CopyFile | Verb::Open | Verb::ShowInFolder => self.has_file(),
            Verb::Upload => self.has_file() && !has_link,
            Verb::CopyPath | Verb::DeleteLocalFile => self.has_file() && has_row,
            Verb::CopyDeletionLink | Verb::OpenDeletionPage => self.has_deletion_link,
        }
    }

    /// What happens, for the tooltip of a button that shows the command's name.
    pub(crate) fn hint(&self, verb: Verb) -> &'static str {
        if verb == Verb::CopyImage && self.is_hdr {
            "Copies the standard version. Copy file keeps HDR."
        } else {
            verb.hint()
        }
    }

    /// What the primary button and the copy key put on the clipboard.
    pub(crate) fn primary_copy(&self) -> Option<Verb> {
        [Verb::CopyLink, Verb::CopyImage, Verb::CopyFile]
            .into_iter()
            .find(|verb| self.offers(*verb))
    }
}

/// One command. An ellipsis says that something is asked before it happens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Verb {
    ShowInHistory,
    ShowLarge,
    CopyLink,
    OpenLink,
    /// The pixels, to paste them into a document or a message.
    CopyImage,
    CopyFile,
    Open,
    ShowInFolder,
    /// Buttons and menus name the host, see [`upload_label`].
    Upload,
    CopyPath,
    CopyDeletionLink,
    OpenDeletionPage,
    RemoveFromHistory,
    DeleteLocalFile,
}

impl Verb {
    /// Name on buttons and in menus.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::ShowInHistory => "Show in History",
            Self::ShowLarge => "Show on Capture page",
            Self::CopyLink => "Copy link",
            Self::OpenLink => "Open link",
            Self::CopyImage => "Copy image",
            Self::CopyFile => "Copy file",
            Self::Open => "Open",
            Self::ShowInFolder => "Show in folder",
            Self::Upload => "Upload",
            Self::CopyPath => "Copy path",
            Self::CopyDeletionLink => "Copy deletion link",
            Self::OpenDeletionPage => "Open deletion page\u{2026}",
            Self::RemoveFromHistory => "Remove from history\u{2026}",
            Self::DeleteLocalFile => "Delete local file\u{2026}",
        }
    }

    /// The trash icon belongs to the file, and the arrow to web pages.
    pub(crate) const fn icon(self) -> Lucide {
        match self {
            Self::ShowInHistory => Lucide::RotateCcwClock,
            Self::ShowLarge => Lucide::Maximize2,
            Self::CopyLink => Lucide::Link,
            Self::OpenLink | Self::OpenDeletionPage => Lucide::ExternalLink,
            Self::CopyImage => Lucide::Copy,
            Self::CopyFile => Lucide::Files,
            // It is text, and not the file.
            Self::CopyPath => Lucide::ClipboardType,
            Self::Open => Lucide::File,
            Self::ShowInFolder => Lucide::FolderOpen,
            Self::Upload => Lucide::Upload,
            Self::CopyDeletionLink => Lucide::Link2Off,
            Self::RemoveFromHistory => Lucide::ListX,
            Self::DeleteLocalFile => Lucide::Trash,
        }
    }

    /// Whether the only sign of success is the clipboard.
    pub(crate) const fn copies(self) -> bool {
        matches!(
            self,
            Self::CopyLink
                | Self::CopyImage
                | Self::CopyFile
                | Self::CopyPath
                | Self::CopyDeletionLink
        )
    }

    /// Do it. Failures and answers arrive as a notice of the controller.
    pub(crate) fn run(self, subject: Subject, window: &mut Window, cx: &mut App) {
        if self == Self::ShowInHistory {
            window::show_in_history(subject.entry_id, window, cx);
        } else {
            shell::act(cx, |desktop| self.act(subject.target, desktop));
        }
    }

    /// The part that needs only the controller.
    pub(crate) fn act(self, target: CaptureTarget, desktop: &mut Desktop) {
        match self {
            Self::ShowInHistory => desktop.show_page(Page::History),

            Self::ShowLarge => match target {
                CaptureTarget::Latest => desktop.show_page(Page::Capture),
                CaptureTarget::Row(token) => desktop.open_recent(token),
            },

            Self::CopyLink => desktop.copy_link(target),

            Self::OpenLink => desktop.open_link(target),

            Self::CopyDeletionLink => desktop.copy_deletion_link(target),

            Self::OpenDeletionPage => desktop.ask_deletion_page(target),

            Self::Open | Self::ShowInFolder | Self::CopyImage | Self::CopyFile => {
                if let Some(action) = self.file_action() {
                    desktop.run_file_action(target, action);
                }
            }

            Self::Upload if needs_host(&desktop.state) => {
                desktop.show_settings(SettingsSection::Upload);
            }

            Self::Upload => desktop.upload(target),

            Self::CopyPath => with_record(target, desktop, |desktop, token| {
                desktop.run_file_action(CaptureTarget::Row(token), LocalFileAction::CopyPath);
            }),

            Self::RemoveFromHistory => {
                with_record(target, desktop, Desktop::ask_remove_history_entry);
            }

            Self::DeleteLocalFile => with_record(target, desktop, Desktop::ask_delete_local_file),
        }
    }

    /// What usually happens, see [`Subject::hint`].
    const fn hint(self) -> &'static str {
        match self {
            Self::ShowInHistory => "Show this entry in History",

            Self::ShowLarge => "Show this entry on the Capture page",

            Self::CopyLink => "Copy the public link to the clipboard",

            Self::OpenLink => "Open the public link in your browser",

            Self::CopyImage => "Copy the image, to paste it into another app",

            Self::CopyFile => "Copy the file, to paste it into a folder or a message",

            Self::Open => "Open the file in its default app",

            Self::ShowInFolder => "Show the file in its folder",

            Self::Upload => "Get a public link for this file",

            Self::CopyPath => "Copy the path of the file to the clipboard",

            Self::CopyDeletionLink => "Anyone with this link can delete the upload",

            Self::OpenDeletionPage => "Delete the upload in your browser",

            Self::RemoveFromHistory => "Remove the entry but keep the file",

            Self::DeleteLocalFile => by_system(
                "Delete the file from this Mac",
                "Delete the file from this PC",
            ),
        }
    }

    const fn file_action(self) -> Option<LocalFileAction> {
        match self {
            Self::Open => Some(LocalFileAction::Open),
            Self::ShowInFolder => Some(LocalFileAction::Reveal),
            Self::CopyImage => Some(LocalFileAction::CopyImage),
            Self::CopyFile => Some(LocalFileAction::CopyFile),
            _ => None,
        }
    }
}

/// Do something with the record of a capture.
///
/// The latest capture has one as soon as the history lists it.
fn with_record(
    target: CaptureTarget,
    desktop: &mut Desktop,
    act: impl FnOnce(&mut Desktop, RowToken),
) {
    let record = match target {
        CaptureTarget::Latest => latest_row(&desktop.state),
        CaptureTarget::Row(token) => Some(token),
    };

    if let Some(token) = record {
        act(desktop, token);
    }
}

/// The row of the history that stands for the result on the Capture page.
fn latest_row(state: &UiState) -> Option<RowToken> {
    let receipt = &state.latest.receipt;
    let history = &state.history;

    history
        .rows
        .iter()
        .chain(&history.recent)
        .find(|row| receipt.is_recorded_in(row))
        .map(|row| row.token)
}

/// Whether an upload has nowhere to go.
const fn needs_host(state: &UiState) -> bool {
    !state.settings.uploader_ready
}

/// Name of the upload command, which depends on what happened to an earlier link.
pub(crate) fn upload_label(subject: Subject, host: &str) -> SharedString {
    if subject.link == Link::Ended {
        "Upload again".into()
    } else {
        format!("Upload to {host}").into()
    }
}

/// Why no capture and no upload can start right now.
///
/// Pass it to `refuse`, so that a button lies flat and tells the reason.
pub(crate) fn job_refusal(state: &UiState) -> Option<SharedString> {
    state.work.refusal().map(Into::into)
}

/// Why something that a capture offers does nothing right now.
///
/// Menus and buttons stay where they are and tell this reason.
pub(crate) fn refusal(verb: Verb, subject: Subject, state: &UiState) -> Option<SharedString> {
    let is_sent = state.uploading_entry() == Some(subject.entry_id);
    let is_gone = !subject.has_file() && subject.link != Link::Works;

    match verb {
        Verb::Upload if state.settings.uploader_ready => job_refusal(state),
        // The upload writes its link into the record, and reads the file until then.
        Verb::RemoveFromHistory | Verb::DeleteLocalFile if is_sent => Some(RECORD_IS_SENT.into()),
        Verb::ShowLarge if is_sent => None,
        Verb::ShowLarge if is_gone => Some(FILE_GONE.into()),
        Verb::ShowLarge => state.work.refusal().map(Into::into),
        _ => None,
    }
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use super::*;
    use crate::app::{
        shell::testing::LoneDesktop,
        state::{UploadWork, Work},
    };

    fn subject(link: Link, has_file: bool) -> Subject {
        Subject {
            target: CaptureTarget::Latest,
            entry_id: 7,
            listing: Listing::Loaded,
            link,
            file: if has_file {
                FileKind::Image
            } else {
                FileKind::Missing
            },
            is_hdr: false,
            has_deletion_link: false,
        }
    }

    #[test]
    fn a_record_with_nothing_left_cannot_be_shown_large() {
        let mut fixture = LoneDesktop::new();
        let state = &fixture.desktop().state;
        let shown = |link, has_file| refusal(Verb::ShowLarge, subject(link, has_file), state);

        assert_eq!(shown(Link::Missing, true), None);
        assert_eq!(shown(Link::Works, false), None);
        assert_eq!(shown(Link::Missing, false), Some(FILE_GONE.into()));
        assert_eq!(shown(Link::Ended, false), Some(FILE_GONE.into()));
    }

    #[test]
    fn while_a_capture_is_sent_its_record_stays() {
        let mut fixture = LoneDesktop::new();
        let state = &mut fixture.desktop().state;

        state.work = Work::Uploading(UploadWork::default());
        state.latest.is_source = true;
        state.latest.receipt.entry_id = 7;

        let sent = |verb| refusal(verb, subject(Link::Missing, true), state);

        assert_eq!(sent(Verb::DeleteLocalFile), Some(RECORD_IS_SENT.into()));
        assert_eq!(sent(Verb::RemoveFromHistory), Some(RECORD_IS_SENT.into()));
        // Its picture is on the Capture page already.
        assert_eq!(sent(Verb::ShowLarge), None);

        let other = Subject {
            entry_id: 8,
            ..subject(Link::Missing, true)
        };

        assert!(refusal(Verb::ShowLarge, other, state).is_some());
        assert_eq!(refusal(Verb::DeleteLocalFile, other, state), None);
    }
}
