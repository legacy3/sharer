//! Everything the interface shows, as data without any code that draws it.
//!
//! The desktop controller owns one [`UiState`] for the whole process.
//! Windows only render it, so closing to the tray loses no result.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use sharer::{
    capture::DesktopLayout,
    config::AppConfig,
    history::{HistoryCounts, HistoryEntry, HistoryFilter, HistorySort},
    upload::{UploadPayload, UploaderKind},
};

use super::{
    excerpt::Excerpt,
    history::{HistoryRow, RowToken, display_name},
    job::{FailureStage, UploadOptions},
    landing::Landing,
    picture_file::{Head, Picture, Stamp},
    slip::Slip,
    told::Told,
};
use crate::{cli::Task, ui::words::from_home};

/// The three places the main window can show.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Page {
    #[default]
    Capture,
    History,
    Settings,
}

/// Sections of the settings page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum SettingsSection {
    #[default]
    General,
    Capture,
    Upload,
    Privacy,
}

/// Whether the main window exists and whether the user can see it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum WindowPresence {
    #[default]
    Closed,
    /// The native window is kept, for example for a capture or an unsaved draft.
    Hidden,
    /// It is open, but the user has minimized it and cannot read what it says.
    Minimized,
    /// It is on the screen, but the user works with another program.
    Behind,
    Shown,
}

impl WindowPresence {
    /// The user can bring the window up without the tray icon.
    pub(crate) const fn is_open(self) -> bool {
        matches!(self, Self::Minimized | Self::Behind | Self::Shown)
    }

    /// Some of it can be seen, even if nobody reads it.
    pub(crate) const fn is_on_screen(self) -> bool {
        matches!(self, Self::Behind | Self::Shown)
    }
}

/// How a message has to be read, independent of its wording.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Tone {
    #[default]
    Neutral,
    Working,
    Success,
    /// Something was kept, but not everything that was asked for happened.
    Caution,
    Failure,
}

impl Tone {
    /// A hidden application has to show itself for these outcomes.
    pub(crate) const fn needs_attention(self) -> bool {
        matches!(self, Self::Caution | Self::Failure)
    }
}

/// What a file is called that came without a name.
pub(crate) const UNNAMED: &str = "Unnamed file";

/// What a status is about, for whoever does not treat all of them alike.
///
/// Ask for this and never for the words, which can change.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum StatusKind {
    /// Something has happened or goes on, and the headline says what.
    #[default]
    News,
    /// Nothing is wrong and nothing is running. The detail has the news.
    Ready,
    /// The same, and the saved settings are what the detail is about.
    SettingsApply,
    /// The changes of the settings are gone. What was saved applies.
    ChangesDiscarded,
    /// The draft of the settings is not saved.
    UnsavedSettings,
    /// The settings refuse the draft. They say why themselves.
    SettingsRefused,
    /// Every capture is to be uploaded, and nothing can be yet.
    SetupRequired,
    /// The upload was canceled, and the capture is kept.
    UploadCancelled,
}

/// A headline with its explanation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Status {
    pub tone: Tone,
    pub kind: StatusKind,
    pub headline: String,
    pub detail: String,
}

impl Status {
    pub(crate) fn new(tone: Tone, headline: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            tone,
            kind: StatusKind::News,
            headline: headline.into(),
            detail: detail.into(),
        }
    }

    /// Nothing is wrong and nothing is running.
    pub(crate) fn ready(detail: impl Into<String>) -> Self {
        Self::new(Tone::Neutral, "Ready", detail).of_kind(StatusKind::Ready)
    }

    pub(crate) fn setup_required() -> Self {
        Self::new(
            Tone::Caution,
            "Setup required",
            "Choose a host, or turn off automatic uploads.",
        )
        .of_kind(StatusKind::SetupRequired)
    }

    pub(crate) fn settings_saved() -> Self {
        Self::ready("Settings saved").of_kind(StatusKind::SettingsApply)
    }

    pub(crate) fn of_kind(self, kind: StatusKind) -> Self {
        Self { kind, ..self }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.headline.is_empty()
    }

    /// Append another sentence to the explanation.
    pub(crate) fn append(&mut self, sentence: &str) {
        append_sentence(&mut self.detail, sentence);
    }
}

/// Join two short statements the way they would be read aloud.
pub(crate) fn append_sentence(text: &mut String, sentence: &str) {
    if sentence.is_empty() {
        return;
    }

    if !text.is_empty() {
        text.push_str(if text.ends_with(['.', '!', '?', '…']) {
            " "
        } else {
            ". "
        });
    }

    text.push_str(sentence);
}

/// Where the action was taken that a notice answers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NoticeArea {
    /// The latest result on the capture page.
    Latest,
    History,
    /// The application as a whole, for example a refused quit.
    Application,
}

/// Nothing has failed. The user only came too early.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Wait {
    /// What has to end first, see [`Work::refusal`].
    pub reason: &'static str,
    /// What the user can do instead, or nothing.
    pub instead: &'static str,
    /// A drive has to answer first, and no work has to end. See [`super::disk`].
    pub is_for_drive: bool,
}

/// Short answer to something the user just did.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Notice {
    pub area: NoticeArea,
    /// `What did not work: why`, `What did not work. What helps.`, or what was done.
    pub text: String,
    /// What was asked for has not happened.
    pub failed: bool,
    pub tone: Tone,
    pub wait: Option<Wait>,
}

impl Notice {
    /// It asks to wait for something that is over.
    pub(crate) fn is_over(&self, work: &Work) -> bool {
        self.wait
            .is_some_and(|wait| !wait.is_for_drive && work.refusal() != Some(wait.reason))
    }
}

/// Something that is restricted for the whole session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Warning {
    /// What does not work, unless the reason says that itself.
    pub what: Option<String>,
    pub reason: String,
}

impl Warning {
    pub(crate) fn new(what: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            what: Some(what.into()),
            reason: reason.into(),
        }
    }

    /// A whole sentence that needs no headline of its own.
    pub(crate) fn note(sentence: impl Into<String>) -> Self {
        Self {
            what: None,
            reason: sentence.into(),
        }
    }
}

impl std::fmt::Display for Warning {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(what) = &self.what {
            write!(formatter, "{what}: ")?;
        }

        formatter.write_str(&self.reason)
    }
}

/// What a region selection is used for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SelectionPurpose {
    Screenshot,
    Recording,
}

/// The one thing `ShareR` is doing right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Work {
    #[default]
    Idle,
    Selecting(SelectionPurpose),
    CapturingScreen,
    /// What was copied is not known yet. It takes a moment, so the page stays as it is.
    ReadingClipboard,
    Saving,
    Uploading(UploadWork),
    Recording(RecordingWork),
    /// The recording ended and its file is being written.
    Encoding,
    /// The optional `FFmpeg` download is on screen.
    EncoderSetup,
}

/// Transfer state of the running upload.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct UploadWork {
    /// Between zero and one.
    pub progress: f32,
    /// Since when every byte is sent, while the host has not answered yet.
    pub transferred: Option<Instant>,
    /// The user has canceled it. With the whole file at the host its answer still matters.
    pub cancelling: bool,
    /// Nobody waits for the answer of the host any more.
    pub abandoned: bool,
}

/// The file that the running job saves or uploads.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct JobFile {
    pub name: String,
    /// Zero until the worker has opened the file.
    pub size_bytes: u64,
    /// A new capture that is not saved anywhere. A held recording has a file already.
    pub is_only_copy: bool,
    /// How it begins, if it is a text that was copied.
    pub excerpt: Option<Excerpt>,
    /// Where somebody has chosen or dropped it.
    pub origin: Option<PathBuf>,
}

/// A running region recording, with the options it was started with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RecordingWork {
    pub started: Instant,
    pub limit: Duration,
    /// Width and height of a frame in pixels, where they are known in advance.
    pub size: Option<(u32, u32)>,
    /// Whether the file is uploaded once it is complete.
    pub uploads: bool,
}

impl Work {
    /// Whether this is mostly over before anybody could read what it is.
    pub(crate) const fn is_short(&self) -> bool {
        matches!(self, Self::Saving | Self::Encoding)
    }

    pub(crate) const fn is_busy(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(crate) const fn is_uploading(&self) -> bool {
        matches!(self, Self::Uploading(_))
    }

    pub(crate) const fn is_recording(&self) -> bool {
        matches!(self, Self::Recording(_))
    }

    /// Why nothing else can start now, or nothing while `ShareR` is idle.
    pub(crate) const fn refusal(&self) -> Option<&'static str> {
        match self {
            Self::Idle => None,

            Self::ReadingClipboard | Self::Uploading(_) => {
                Some("Wait until the upload is finished")
            }

            Self::Recording(_) => Some("Stop the recording first"),

            Self::EncoderSetup => Some("Finish the FFmpeg setup first"),

            Self::Selecting(_) | Self::CapturingScreen | Self::Saving | Self::Encoding => {
                Some("Wait until this capture is finished")
            }
        }
    }
}

/// Whether the moment that the host promised as the end of a link has passed.
///
/// Without a promise nothing is known, so nothing is claimed.
pub(crate) fn link_has_ended(link_ends_at: Option<i64>) -> bool {
    link_ends_at.is_some_and(|end| end <= chrono::Utc::now().timestamp())
}

/// An attempt that ended without what was asked for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Failure {
    pub stage: FailureStage,
    /// What happened, for the person who waits.
    pub reason: String,
    /// What a host or a library wrote about it. It only helps to find the cause.
    pub details: Option<String>,
    /// A question has told the reason, so nobody needs another message about it.
    pub is_known: bool,
}

impl Failure {
    pub(crate) fn new(stage: FailureStage, reason: impl Into<String>) -> Self {
        Self {
            stage,
            reason: reason.into(),
            details: None,
            is_known: false,
        }
    }

    /// The same as a message.
    pub(crate) fn status(&self) -> Status {
        Status::new(self.stage.tone(), self.stage.status(), self.reason.clone())
    }
}

/// Files and links that belong to the latest capture or upload.
#[derive(Clone, Default, Eq, PartialEq)]
pub(crate) struct Receipt {
    /// Zero when the history could not keep this result.
    pub entry_id: i64,
    /// Unix seconds.
    pub created_at: i64,
    pub filename: String,
    pub size_bytes: u64,
    pub expires_at: String,
    /// Unix seconds, if the host has promised an end.
    pub link_ends_at: Option<i64>,
    pub link: String,
    pub local_path: String,
    /// Capability URL: anybody who has it can delete the upload.
    pub delete_url: String,
    /// The host may have the file, but has sent no link.
    pub is_unanswered: bool,
    pub history_saved: bool,
    /// The file is only here because it was not uploaded.
    pub is_rescued: bool,
    /// Why the upload that belongs to this result did not lead to a link.
    pub upload_failure: Option<Failure>,
    /// The chosen folder, if another one had to take the file.
    pub refused_folder: Option<RefusedFolder>,
    /// Everything else that did not go as asked, in the user's words.
    pub problems: Vec<String>,
}

impl Receipt {
    pub(crate) const fn is_empty(&self) -> bool {
        self.link.is_empty() && self.local_path.is_empty() && self.delete_url.is_empty()
    }

    /// Whether this row of the history stands for the same result.
    ///
    /// The number is not enough: once a record is gone, the next one can get it in the same second.
    pub(crate) fn is_recorded_in(&self, row: &HistoryRow) -> bool {
        // The history can know a file that this one has lost, and a link that is still on its way.
        let is_same = |own: &str, listed: &str| own.is_empty() || own == listed;

        self.history_saved
            && self.entry_id != 0
            && row.token.entry_id == self.entry_id
            && row.created_at == self.created_at
            && row.filename == display_name(&self.filename)
            && row.recorded_bytes == self.size_bytes
            && is_same(&self.local_path, &row.local_path)
            && is_same(&self.link, &row.link)
    }

    /// Name shown for the result and as the target of a confirmation.
    pub(crate) fn display_name(&self) -> String {
        if !self.local_path.is_empty()
            && let Some(name) = Path::new(&self.local_path).file_name()
        {
            return name.to_string_lossy().into_owned();
        }

        if self.filename.is_empty() {
            UNNAMED.to_owned()
        } else {
            self.filename.clone()
        }
    }
}

impl From<HistoryEntry> for Receipt {
    fn from(entry: HistoryEntry) -> Self {
        Self {
            entry_id: entry.id,
            created_at: entry.created_at,
            link_ends_at: entry.link_ends_at(),
            is_unanswered: entry.is_unanswered(),
            filename: entry.filename,
            size_bytes: entry.size_bytes,
            expires_at: entry.expires_at,
            link: entry.link,
            local_path: entry.local_path,
            delete_url: entry.delete_url,
            ..Self::default()
        }
    }
}

/// Leaves out the deletion link: anybody who reads it can delete the upload.
impl std::fmt::Debug for Receipt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Receipt")
            .field("entry_id", &self.entry_id)
            .field("created_at", &self.created_at)
            .field("filename", &self.filename)
            .field("link", &self.link)
            .field("local_path", &self.local_path)
            .field("history_saved", &self.history_saved)
            .field("upload_failure", &self.upload_failure)
            .field("problems", &self.problems)
            .finish_non_exhaustive()
    }
}

/// Decoded thumbnail of the latest local file.
#[derive(Clone, Default)]
pub(crate) enum Preview {
    #[default]
    Empty,
    Loading,
    Ready(Picture),
    /// No picture, with a word about what can be done with the file.
    Unsupported(String),
    /// The reason why there is none.
    Unavailable(String),
}

impl Preview {
    pub(crate) const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    pub(crate) const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub(crate) const fn picture(&self) -> Option<&Picture> {
        match self {
            Self::Ready(picture) => Some(picture),
            Self::Empty | Self::Loading | Self::Unsupported(_) | Self::Unavailable(_) => None,
        }
    }
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => formatter.write_str("Empty"),

            Self::Loading => formatter.write_str("Loading"),

            Self::Ready(picture) => formatter
                .debug_struct("Ready")
                .field("size", &picture.size)
                .field("natural", &picture.natural)
                .finish(),

            Self::Unsupported(description) => formatter
                .debug_tuple("Unsupported")
                .field(description)
                .finish(),

            Self::Unavailable(description) => formatter
                .debug_tuple("Unavailable")
                .field(description)
                .finish(),
        }
    }
}

/// The result area of the capture page.
#[derive(Clone, Debug, Default)]
pub(crate) struct Latest {
    pub receipt: Receipt,
    /// The entry with its link, if the history could not keep it.
    ///
    /// The second one is what was known about the file before.
    pub unrecorded: Option<(HistoryEntry, HistoryEntry)>,
    /// How the attempt that produced the receipt, or that failed without one, ended.
    pub outcome: Status,
    /// What the clipboard has of it, without being asked by a button.
    pub copied: Option<Told<Copied>>,
    /// The newest attempt, if it has ended without a result or was about something else.
    ///
    /// Later messages, for example of the settings, do not change it.
    pub ended: Option<Failure>,
    /// The chosen or dropped file that this attempt did not upload. Nothing else knows it.
    ///
    /// It outlives `ended` when another host is chosen, so that this one can have it.
    pub unsent: Option<PathBuf>,
    /// The capture of this attempt is only in memory, because no folder has taken it.
    pub is_held: bool,
    /// There was a local file, and somebody has deleted it.
    pub file_is_gone: bool,
    /// The newest attempt uploads the local file of this receipt instead of a new one.
    pub is_source: bool,
    pub preview: Preview,
    /// How long the recording took, if it was made in this session.
    pub playtime: Option<Duration>,
    /// How large the file was when its preview was read.
    ///
    /// Another program can have changed it since the receipt was written.
    pub file_bytes: Option<u64>,
    /// How the text begins that was uploaded from the clipboard. No file has it.
    pub excerpt: Option<Excerpt>,
}

/// What the newest attempt has left behind to try it once more.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Unfinished {
    /// A capture that no folder has taken.
    Capture,
    /// A chosen or dropped file.
    File,
    /// The upload of the latest result.
    Upload,
}

impl Latest {
    /// The size of the file as it is shown. Without a file only the receipt knows it.
    pub(crate) fn size_bytes(&self) -> u64 {
        self.file_bytes
            .filter(|_| !self.receipt.local_path.is_empty())
            .unwrap_or(self.receipt.size_bytes)
    }

    /// What can be tried once more as it is, without another setting.
    pub(crate) fn unfinished(&self) -> Option<Unfinished> {
        if self.ended.is_none() {
            let failure = self.receipt.upload_failure.as_ref()?;
            let is_here = !self.receipt.local_path.is_empty();

            return (is_here && failure.stage.can_pass()).then_some(Unfinished::Upload);
        }

        if self.is_held {
            Some(Unfinished::Capture)
        } else {
            self.unsent.is_some().then_some(Unfinished::File)
        }
    }

    /// Whether this result outlives its local file, which somebody has deleted.
    pub(crate) const fn has_lost_its_file(&self) -> bool {
        !self.receipt.is_empty() && self.file_is_gone
    }

    /// Whether a message is about this result, or about the attempt after it.
    pub(crate) fn is_told_by(&self, status: &Status) -> bool {
        let failures = [&self.ended, &self.receipt.upload_failure];

        self.outcome == *status
            || failures
                .into_iter()
                .flatten()
                .any(|failure| failure.status() == *status)
    }
}

/// What a finished job has put on the clipboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Copied {
    Image,
    Link,
}

/// Global shortcuts that can be recorded.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum ShortcutSlot {
    Region,
    Recording,
    Screen,
    Clipboard,
}

impl ShortcutSlot {
    pub(crate) const ALL: [Self; 4] =
        [Self::Region, Self::Screen, Self::Recording, Self::Clipboard];

    pub(crate) const fn task(self) -> Task {
        match self {
            Self::Region => Task::Region,
            Self::Recording => Task::Recording,
            Self::Screen => Task::Screen,
            Self::Clipboard => Task::Clipboard,
        }
    }

    pub(crate) const fn get(self, shortcuts: &sharer::config::ShortcutConfig) -> &String {
        match self {
            Self::Region => &shortcuts.region,
            Self::Recording => &shortcuts.recording,
            Self::Screen => &shortcuts.screen,
            Self::Clipboard => &shortcuts.clipboard,
        }
    }

    pub(crate) const fn get_mut(
        self,
        shortcuts: &mut sharer::config::ShortcutConfig,
    ) -> &mut String {
        match self {
            Self::Region => &mut shortcuts.region,
            Self::Recording => &mut shortcuts.recording,
            Self::Screen => &mut shortcuts.screen,
            Self::Clipboard => &mut shortcuts.clipboard,
        }
    }
}

/// Why a saved shortcut does nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeadShortcut {
    /// Another app has registered the same keys.
    Taken,
    /// Windows opens its own screenshots with this key, or another app has it.
    TakenByWindows,
    /// The same keys start another action of `ShareR`.
    Repeated,
    /// The system does not know the keys, or refuses them.
    Unusable,
}

/// A recorded combination that another action of the draft uses already.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ShortcutConflict {
    pub owner: ShortcutSlot,
    /// The combination as it would be saved.
    pub shortcut: String,
}

/// A folder that cannot take captures. The draft can name another one by now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RefusedFolder {
    pub path: String,
    /// What is wrong with it, or what helps. It ends a sentence and has no period.
    pub reason: String,
}

impl RefusedFolder {
    /// What has not happened there, without the reason.
    pub(crate) fn headline(&self) -> String {
        format!("Not saved in {}", from_home(Path::new(&self.path)))
    }
}

impl std::fmt::Display for RefusedFolder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.headline(), self.reason)
    }
}

/// Why something about the settings was refused.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct SettingsRefusal {
    pub reason: String,
    /// The storage refused a valid draft. Saving the same draft again can work then.
    pub is_from_storage: bool,
    /// The same with every technical cause, for whoever has to look for it.
    pub chain: String,
}

impl std::fmt::Display for SettingsRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_from_storage {
            formatter.write_str("Could not save settings: ")?;
        }

        formatter.write_str(&self.reason)
    }
}

/// The settings page: a draft next to the saved configuration.
#[derive(Clone, PartialEq)]
pub(crate) struct SettingsState {
    pub draft: AppConfig,
    pub dirty: bool,
    /// The saved uploader is complete enough to be used.
    pub uploader_ready: bool,
    pub section: SettingsSection,
    /// The shortcut field that currently listens to the keyboard.
    pub recording: Option<ShortcutSlot>,
    /// The shortcut field that listened last. Hint and conflict stand next to it.
    pub recorded: Option<ShortcutSlot>,
    /// Feedback next to the listening shortcut field.
    pub recording_hint: String,
    /// Why the recorded combination was not taken over yet.
    pub conflict: Option<ShortcutConflict>,
    pub hotkeys: Status,
    /// Saved shortcuts that do nothing.
    pub dead_shortcuts: BTreeMap<ShortcutSlot, DeadShortcut>,
    /// Combinations that were tried for the draft in vain, as they would be saved.
    pub refused_shortcuts: BTreeMap<String, DeadShortcut>,
    /// Why the last save was refused.
    pub error: Option<SettingsRefusal>,
    /// The folder for which the last save was refused.
    pub refused_folder: Option<RefusedFolder>,
    /// Changes whenever the draft was replaced instead of edited.
    pub revision: u64,
}

impl SettingsState {
    /// The refusal in words, or nothing.
    pub(crate) fn refusal(&self) -> String {
        self.error.as_ref().map_or_default(ToString::to_string)
    }
}

/// Steps of the first-run setup.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum WizardStep {
    #[default]
    Destination,
    Review,
}

/// Draft of the first-run setup. It never touches the saved configuration before it finishes.
#[derive(Clone)]
pub(crate) struct Wizard {
    pub visible: bool,
    /// The setup was opened by "Reset settings" and starts from the defaults.
    pub reset: bool,
    pub step: WizardStep,
    pub error: String,
    /// Why captures cannot be saved in the chosen folder.
    pub folder_error: String,
    /// What has to happen before something else can. Nothing is wrong with the answers.
    pub hint: &'static str,
    /// The folder dialog of the system was opened from the setup.
    pub picks_folder: bool,
    /// `None` keeps captures on this computer.
    ///
    /// The saved host then stays as it is. One that was only looked at does not replace it.
    pub provider: Option<UploaderKind>,
    /// The answers, and what else was filled in. Finishing takes over what belongs to them.
    pub draft: AppConfig,
    /// Changes whenever the wizard was filled instead of edited.
    pub revision: u64,
}

/// A question that has to be answered before something irreversible happens.
#[derive(Debug)]
pub(crate) struct Confirmation {
    pub title: &'static str,
    pub description: Cow<'static, str>,
    /// The object of the action, already safe to display.
    pub target: String,
    pub action_label: &'static str,
    pub action: ConfirmedAction,
}

/// What happens after the user agreed. Carries everything needed to notice a change meanwhile.
#[derive(Debug)]
pub(crate) enum ConfirmedAction {
    DiscardDraftAndQuit,
    QuitDuringUpload,
    StopRecordingAndQuit,
    /// The capture that no folder has taken.
    DiscardCapture,
    DiscardCaptureAndQuit,
    /// The photo or video whose metadata `ShareR` cannot remove.
    UploadAsItIs {
        file: Box<UploadPayload>,
        /// The capture in whose place it was found.
        capture: Option<Box<HistoryEntry>>,
        /// How it goes out. The settings can change while the question is open.
        options: Box<UploadOptions>,
    },
    /// The text that was on the clipboard.
    UploadText {
        text: Box<UploadPayload>,
        options: Box<UploadOptions>,
    },
    OpenLatestDeletionPage {
        name: String,
        receipt: Box<Receipt>,
    },
    OpenHistoryDeletionPage(Box<HistorySelection>),
    RemoveHistoryEntry(Box<HistorySelection>),
    DeleteLocalFile(Box<HistorySelection>),
}

/// The row the user looked at together with the record it stood for.
#[derive(Clone, Debug)]
pub(crate) struct HistorySelection {
    pub row: HistoryRow,
    pub entry: HistoryEntry,
}

/// Dialog that offers the optional MP4 encoder.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EncoderSetup {
    pub message: String,
    pub phase: EncoderPhase,
    pub download_available: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum EncoderPhase {
    #[default]
    Offered,
    /// Between zero and one; `None` when the server did not announce a size.
    Downloading {
        progress: Option<f32>,
    },
    /// The worker removes its temporary files. The bar stays where the download stopped.
    Cancelling {
        progress: Option<f32>,
    },
    Failed,
    /// It is installed, and the recording that asked for it can begin.
    Ready,
}

/// Result of the release check.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum UpdateState {
    /// Nobody has asked for it yet.
    #[default]
    Unknown,
    Checking,
    Available {
        version: String,
        url: String,
    },
    Current,
    /// A proxy is required, and none responds.
    NoProxy,
    Failed,
}

/// What the history page shows instead of rows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum HistoryLoad {
    /// Nothing was requested yet.
    #[default]
    Idle,
    Checking,
    Loaded,
    Cancelled,
    Failed,
}

/// The history page.
#[derive(Clone, Debug, Default)]
pub(crate) struct HistoryState {
    pub rows: Vec<HistoryRow>,
    /// The newest records, whatever the page shows.
    pub recent: Vec<HistoryRow>,
    /// Decoded pictures of the rows and of the newest records, by entry.
    pub thumbnails: BTreeMap<i64, Picture>,
    /// Size and format of the same pictures. They arrive with the records.
    pub heads: BTreeMap<i64, Head>,
    /// What the files of all these records were like when they were looked at.
    pub stamps: BTreeMap<i64, Stamp>,
    /// The same for the pictures that were there before the awaited ones.
    pub seen: BTreeMap<i64, Stamp>,
    /// Records whose picture may still come.
    pub awaited: BTreeSet<i64>,
    pub page: usize,
    pub total: u64,
    /// Matches of the search for every filter, not only the selected one.
    pub counts: HistoryCounts,
    pub sort: HistorySort,
    pub query: String,
    pub filter: HistoryFilter,
    pub load: HistoryLoad,
    /// What the database said when the last request failed. It is written for a bug report.
    pub failure: String,
}

impl HistoryState {
    /// A row of the page or a newest record, while its token is valid.
    pub(crate) fn row(&self, token: RowToken) -> Option<&HistoryRow> {
        self.rows
            .iter()
            .chain(&self.recent)
            .find(|row| row.token == token)
    }

    /// What the file of a record was like when somebody could see its picture last.
    pub(crate) fn shown(&self, entry_id: i64) -> Option<Stamp> {
        let seen = self
            .seen
            .get(&entry_id)
            .filter(|_| self.awaited.contains(&entry_id));

        seen.or_else(|| self.stamps.get(&entry_id)).copied()
    }

    pub(crate) const fn is_checking(&self) -> bool {
        matches!(self.load, HistoryLoad::Checking)
    }

    pub(crate) const fn is_loaded(&self) -> bool {
        matches!(self.load, HistoryLoad::Loaded)
    }

    /// The user did not narrow the list down.
    pub(crate) fn is_unfiltered(&self) -> bool {
        self.query.trim().is_empty() && self.filter == HistoryFilter::All
    }

    pub(crate) fn page_count(&self) -> usize {
        super::history::page_count(self.total)
    }

    pub(crate) fn has_previous(&self) -> bool {
        self.is_loaded() && self.page > 0
    }

    pub(crate) fn has_next(&self) -> bool {
        self.is_loaded() && self.page + 1 < self.page_count()
    }
}

/// Complete interface state.
pub(crate) struct UiState {
    pub page: Page,
    pub window: WindowPresence,
    pub status: Told<Status>,
    pub notice: Option<Told<Notice>>,
    /// What the desktop tells while the main window is away.
    pub slip: Option<Told<Slip>>,
    /// Something was refused just before the latest result, which has to tell it as well.
    pub refused_next: bool,
    /// Lasting restrictions of this session, such as a missing tray, until they are read.
    pub warnings: Vec<Warning>,
    pub work: Work,
    /// Nothing between two jobs, and while a recording or the clipboard has no name yet.
    pub job_file: Option<JobFile>,
    pub latest: Latest,
    /// Captures that no folder has taken, the oldest first.
    pub held: Vec<JobFile>,
    /// The chosen region that has become the latest result, or will.
    pub landing: Option<Landing>,
    pub history: HistoryState,
    /// Why the last upload of a record failed, by entry, until the next attempt.
    pub failed_uploads: BTreeMap<i64, Failure>,
    pub settings: SettingsState,
    pub wizard: Wizard,
    pub encoder: Option<EncoderSetup>,
    pub confirmation: Option<Confirmation>,
    pub update: UpdateState,
    /// How often somebody has asked for the latest version. A start does not count.
    pub update_requests: u64,
    pub tray_available: bool,
    pub abilities: Abilities,
    /// The program of another copy of `ShareR`, which the system starts at login.
    pub other_copy_at_login: Option<PathBuf>,
    /// The displays and windows of this computer, as they were at the last look.
    pub layout: Arc<DesktopLayout>,
}

/// What the desktop lets a program do. It stays the same until `ShareR` ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Abilities {
    /// Keys reach `ShareR` while another program has the keyboard.
    pub hears_shortcuts: bool,
    /// The pictures of a region can follow each other quickly enough.
    pub records: bool,
    /// The desktop tells which windows are open. A click can take one of them.
    pub knows_windows: bool,
}

impl Default for Abilities {
    fn default() -> Self {
        Self {
            hears_shortcuts: true,
            records: true,
            knows_windows: true,
        }
    }
}

impl UiState {
    /// The held captures that are gone once `ShareR` has quit.
    ///
    /// A finished recording has a file, and the next start saves it.
    pub(crate) fn held_in_memory(&self) -> impl Iterator<Item = &JobFile> {
        self.held.iter().filter(|capture| capture.is_only_copy)
    }

    /// Whether the file of the result is being sent right now.
    pub(crate) fn is_uploading_latest(&self) -> bool {
        self.work.is_uploading() && self.latest.is_source
    }

    /// The record whose own file is being sent right now.
    pub(crate) fn uploading_entry(&self) -> Option<i64> {
        let entry_id = self.latest.receipt.entry_id;

        (self.is_uploading_latest() && entry_id != 0).then_some(entry_id)
    }

    /// Whether the latest result has a record, as far as the loaded rows tell.
    ///
    /// Another program can remove it, and the next record gets its number.
    pub(crate) fn latest_is_recorded(&self) -> bool {
        let receipt = &self.latest.receipt;
        let is_another = |row: &HistoryRow| {
            row.token.entry_id == receipt.entry_id && !receipt.is_recorded_in(row)
        };

        receipt.history_saved
            && receipt.entry_id != 0
            && !self
                .history
                .rows
                .iter()
                .chain(&self.history.recent)
                .any(is_another)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_joined_once() {
        let mut text = String::new();

        append_sentence(&mut text, "Link copied");
        append_sentence(&mut text, "");
        append_sentence(&mut text, "Saved on this PC.");
        append_sentence(&mut text, "Try again");

        assert_eq!(text, "Link copied. Saved on this PC. Try again");
    }

    #[test]
    fn receipts_have_a_name_even_without_a_local_file() {
        let link_only = Receipt {
            filename: "notes.pdf".to_owned(),
            link: "https://files.example/abc".to_owned(),
            ..Receipt::default()
        };
        let local = Receipt {
            filename: "original.png".to_owned(),
            local_path: "/captures/2026-10/renamed.png".to_owned(),
            ..Receipt::default()
        };

        assert_eq!(link_only.display_name(), "notes.pdf");
        assert_eq!(local.display_name(), "renamed.png");
        assert_eq!(Receipt::default().display_name(), UNNAMED);
    }
}
