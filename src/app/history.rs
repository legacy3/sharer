//! Paginated history: loading, searching, and row actions with stable identities.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use cap_std::{ambient_authority, fs::Dir};
use gpui_kit::SharedString;
use sharer::{
    history::{HistoryEntry, HistoryFilter, HistorySort, HistorySortColumn, SortDirection},
    presentation::{format_size, safe_text},
    storage::{LocalFile, PlatformStorage, look_for_local_file},
};

use super::{
    desktop::{Desktop, LOCK_WAIT},
    launch::Opening,
    picture_file::Stamp,
    state::{
        Confirmation, ConfirmedAction, HistoryLoad, HistorySelection, NoticeArea, Page, UNNAMED,
        WindowPresence, link_has_ended,
    },
};

mod worker;
use worker::{HistoryLoader, HistoryPage, Reply};

pub(crate) const PAGE_SIZE: usize = 25;
/// How many of the newest records the capture page offers.
const RECENT_ENTRIES: usize = 8;
pub(super) const HISTORY_CHANGED: &str = "Your history has changed. Choose the entry again.";
/// The one sentence for a record whose file somebody has moved or deleted.
pub(crate) const FILE_GONE: &str = "The file no longer exists";
/// The one sentence for a file that is out of reach and may come back.
pub(crate) const FOLDER_AWAY: &str = "This folder cannot be reached right now";
/// The same as a message of its own, which has a headline and a reason.
pub(crate) const FILE_NOT_FOUND: &str = "The file no longer exists: it was moved or deleted";
/// Its file is being read, and its record is about to receive the link.
pub(crate) const RECORD_IS_SENT: &str = "Wait until the upload is finished, or cancel it first";

/// How long another program may write before a deleted file keeps its records.
///
/// Another click could not make up for that, because the file is gone.
const CLEANUP_WAIT: Duration = Duration::from_secs(5);

/// Identity of a row on screen. It expires as soon as another page is requested.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) struct RowToken {
    pub generation: u64,
    pub entry_id: i64,
}

/// One row, formatted once for display next to the values its actions use.
#[derive(Clone, Default, Eq, PartialEq)]
pub(crate) struct HistoryRow {
    pub token: RowToken,
    pub created_at: i64,
    pub filename: SharedString,
    /// The size of the file as it is now. Only without a file it is that of the record.
    pub size_bytes: u64,
    /// The size in the record, whatever has become of the file.
    pub recorded_bytes: u64,
    pub size: SharedString,
    pub expires: SharedString,
    /// Unix seconds, if the host has promised an end.
    pub link_ends_at: Option<i64>,
    pub link: String,
    pub delete_link: String,
    pub local_path: String,
    /// The host may have the file, but has sent no link.
    pub is_unanswered: bool,
    /// What was found at this path when the page was loaded. The archive does not know it.
    pub file: LocalFile,
}

impl HistoryRow {
    pub(crate) const fn is_uploaded(&self) -> bool {
        !self.link.is_empty()
    }

    /// Whether something can be done with its file.
    ///
    /// A folder that is away can be back at any moment, so its files are offered as well.
    pub(crate) const fn has_local_file(&self) -> bool {
        !self.local_path.is_empty() && !matches!(self.file, LocalFile::Missing)
    }

    /// Whether the file cannot be used until its folder is back.
    pub(crate) const fn is_out_of_reach(&self) -> bool {
        !self.local_path.is_empty() && matches!(self.file, LocalFile::Unreachable)
    }
}

/// Leaves out the deletion link, which lets anybody remove the upload.
///
/// The token is no secret, it only names the row.
impl std::fmt::Debug for HistoryRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HistoryRow")
            .field("token", &self.token)
            .field("filename", &self.filename)
            .field("size", &self.size)
            .field("expires", &self.expires)
            .field("link", &self.link)
            .field("local_path", &self.local_path)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

/// Things a row offers for its local file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LocalFileAction {
    Open,
    Reveal,
    CopyImage,
    CopyFile,
    CopyPath,
}

impl LocalFileAction {
    /// What the user reads when it has worked.
    pub(super) const fn success(self) -> &'static str {
        match self {
            Self::Open => "File opened",
            Self::Reveal => "Folder opened",
            Self::CopyImage => "Image copied to clipboard",
            Self::CopyFile => "File copied to clipboard",
            Self::CopyPath => "File path copied to clipboard",
        }
    }

    /// What did not work, in front of the reason.
    pub(super) const fn failure(self) -> &'static str {
        match self {
            Self::Open => "Could not open the file",
            Self::Reveal => "Could not show the file",
            Self::CopyImage => "Could not copy the image",
            Self::CopyFile => "Could not copy the file",
            Self::CopyPath => "Could not copy the path",
        }
    }
}

/// The background connection and the request whose answer is still wanted.
pub(super) struct HistoryController {
    loader: HistoryLoader,
    generation: u64,
    /// The state names this page as soon as its rows are there.
    requested_page: usize,
    suspended: bool,
}

impl HistoryController {
    pub(super) fn new(storage: &PlatformStorage) -> Result<Self> {
        Ok(Self {
            loader: HistoryLoader::new(storage)?,
            generation: 0,
            requested_page: 0,
            suspended: true,
        })
    }
}

struct Selection {
    page: usize,
    sort: HistorySort,
    query: String,
    filter: HistoryFilter,
}

impl Desktop {
    /// Whether somebody can currently look at the history.
    pub(super) fn history_is_active(&self) -> bool {
        !self.history.suspended && self.state.window != WindowPresence::Closed
    }

    /// Load the visible page again.
    pub(crate) fn refresh_history(&mut self) -> Result<()> {
        self.load_history(self.history_selection())
    }

    /// Load the visible page again because the user asked for it.
    pub(crate) fn retry_history(&mut self) {
        let result = self.refresh_history();

        self.report_history_error("Could not load history", result);
    }

    /// Forget the rows while nobody can see them.
    pub(super) fn suspend_history(&mut self) {
        if let Ok(generation) = self.history.loader.cancel() {
            self.history.generation = generation;
        }

        self.history.suspended = true;
        self.history.requested_page = 0;
        self.suspend_thumbnails();
        self.state.history = super::state::HistoryState::default();
    }

    /// Show an empty history after it could not be opened.
    pub(super) fn clear_history(&mut self, error: &anyhow::Error) {
        self.suspend_history();
        self.history_failed(error);
    }

    pub(crate) fn sort_history(&mut self, column: HistorySortColumn) {
        let result = self.load_history(Selection {
            page: 0,
            sort: next_sort(self.state.history.sort, column),
            ..self.history_selection()
        });

        self.report_history_error("Could not sort history", result);
    }

    pub(crate) fn search_history(&mut self, query: String, filter: HistoryFilter) {
        let history = &self.state.history;

        // Leaving and reopening an unchanged search keeps its page.
        if history.query == query
            && history.filter == filter
            && (history.is_loaded() || history.is_checking())
        {
            return;
        }

        let result = self.load_history(Selection {
            page: 0,
            query,
            filter,
            ..self.history_selection()
        });

        self.report_history_error("Could not search history", result);
    }

    pub(crate) fn previous_history_page(&mut self) {
        if self.state.history.has_previous() {
            self.show_history_page(self.history.requested_page.saturating_sub(1));
        }
    }

    pub(crate) fn next_history_page(&mut self) {
        if self.state.history.has_next() {
            let last = self.state.history.page_count().saturating_sub(1);

            self.show_history_page(self.history.requested_page.saturating_add(1).min(last));
        }
    }

    /// Show the page with this record in the whole archive, newest first.
    ///
    /// Search and filter are given up, because they could hide it.
    pub(crate) fn show_history_entry(&mut self, entry_id: i64) {
        let result = self
            .storage
            .history_position(entry_id)
            .and_then(|position| {
                let position = usize::try_from(position.unwrap_or_default())?;

                self.load_history(Selection {
                    page: position / PAGE_SIZE,
                    sort: HistorySort::default(),
                    query: String::new(),
                    filter: HistoryFilter::All,
                })
            });

        self.report_history_error("Could not find the entry", result);
    }

    pub(crate) fn cancel_history_check(&mut self) {
        match self.history.loader.cancel() {
            Ok(generation) => {
                self.history.generation = generation;
                self.state.history.rows.clear();
                self.state.history.load = HistoryLoad::Cancelled;
                // The newest records stay on screen, and what they offer still works.
                self.renew_tokens();
            }

            Err(error) => {
                self.report_history_error("Could not cancel history search", Err(error));
            }
        }
    }

    /// Apply what the history worker has finished. Returns whether anything arrived.
    pub(super) fn poll_history(&mut self) -> bool {
        let reply = self.history.loader.poll();
        let has_arrived = reply.is_some();

        if let Some(reply) = reply {
            self.apply_history_reply(reply);
        }

        has_arrived
    }

    /// Whether the worker may still have something to say.
    pub(super) fn history_is_pending(&self) -> bool {
        self.history.loader.is_active()
    }

    /// The row behind a token, unless the page changed in the meantime.
    ///
    /// The newest records count as well, whatever the page shows.
    pub(crate) fn history_row(&self, token: RowToken) -> Option<&HistoryRow> {
        self.state.history.row(token)
    }

    /// Show a record on the capture page, with everything it offers.
    ///
    /// It can be one of the newest records or a row of the history page.
    /// Without a file and without a link there is nothing to show, so the page stays.
    pub(crate) fn open_recent(&mut self, token: RowToken) {
        // The capture page already shows the file that is being sent.
        if self.state.uploading_entry() == Some(token.entry_id) {
            self.show_page(Page::Capture);

            return;
        }

        if self.ask_to_wait(NoticeArea::History, "") {
            return;
        }

        let Some(row) = self.expect_row(token) else {
            return;
        };
        let has_link = row.is_uploaded() && !link_has_ended(row.link_ends_at);

        let path = PathBuf::from(&row.local_path);
        let page = self.state.page;

        self.ask_drive(NoticeArea::History, move || {
            let file = look_for_local_file(&path);

            move |desktop: &mut Self| {
                if file == LocalFile::Missing && !has_link {
                    desktop.tell_missing(&path);
                } else if desktop.state.page == page && !desktop.state.work.is_busy() {
                    // Whoever has gone elsewhere meanwhile stays there.
                    desktop.show_row(&row, file);
                }
            }
        });
    }

    /// Copy what the archive said when it could not be read, for a report.
    pub(crate) fn copy_history_failure(&mut self) {
        let failure = self.state.history.failure.clone();

        self.copy_text(NoticeArea::History, "Details", &failure);
    }

    pub(crate) fn ask_remove_history_entry(&mut self, token: RowToken) {
        if self.is_being_sent(token.entry_id) {
            return;
        }

        self.ask_about_row(token, |selection| {
            let entry = &selection.entry;
            let description = if !entry.delete_url.is_empty() {
                "This removes the entry and its links from your history, including the deletion \
                 link. Local and uploaded files are not deleted. Copy the deletion link first if \
                 you may need it later."
            } else if entry.knows_an_upload() {
                "This removes the entry and its link from your history. Local and uploaded files \
                 are not deleted."
            } else {
                "This removes the entry from your history. The file itself is not deleted."
            };

            Some(Confirmation {
                title: "Remove history entry?",
                description: description.into(),
                target: selection.row.filename.to_string(),
                action_label: "Remove from history",
                action: ConfirmedAction::RemoveHistoryEntry(selection),
            })
        });
    }

    pub(crate) fn ask_delete_local_file(&mut self, token: RowToken) {
        if self.is_being_sent(token.entry_id) {
            return;
        }

        self.ask_about_row(token, |selection| {
            let is_public =
                selection.row.is_uploaded() && !link_has_ended(selection.row.link_ends_at);
            let description = if is_public {
                "The file is deleted right away and cannot be restored. The public link keeps \
                 working, and the history entry is kept."
            } else if selection.entry.knows_an_upload() {
                "The file is deleted right away and cannot be restored. The history entry is kept."
            } else {
                "The file and its history entry are deleted right away and cannot be restored."
            };

            (!selection.entry.local_path.is_empty()).then(|| Confirmation {
                title: "Delete local file permanently?",
                description: description.into(),
                target: selection.entry.local_path.clone(),
                action_label: "Delete permanently",
                action: ConfirmedAction::DeleteLocalFile(selection),
            })
        });
    }

    pub(super) fn open_history_deletion_page(&mut self, selection: &HistorySelection) {
        if let Err(error) = self.confirm_unchanged(selection) {
            self.notify_result(NoticeArea::History, Err(error));

            return;
        }

        self.open_page(
            &selection.entry.delete_url,
            Opening::DeletionPage {
                area: NoticeArea::History,
                link: selection.entry.link.clone(),
            },
        );
    }

    pub(super) fn remove_history_entry(&mut self, selection: &HistorySelection) {
        if self.is_being_sent(selection.entry.id) {
            return;
        }

        let result = self.confirm_unchanged(selection).and_then(|()| {
            self.storage
                .remove_history(selection.entry.id)
                .context("Could not remove the entry")?;
            self.history_entry_removed(selection.entry.id);
            self.refresh_history()
                .context("The entry is removed, but the history could not be loaded again")
        });

        self.notify_result(
            NoticeArea::History,
            result.map(|()| "History entry removed".to_owned()),
        );
    }

    pub(super) fn delete_local_file(&mut self, selection: &HistorySelection) {
        if self.is_being_sent(selection.entry.id) {
            return;
        }

        if let Err(error) = self.confirm_unchanged(selection) {
            self.notify_result(NoticeArea::History, Err(error));

            return;
        }

        let path = PathBuf::from(&selection.row.local_path);

        self.work_on_drive(NoticeArea::History, move || {
            let removed = match look_for_local_file(&path) {
                LocalFile::Missing => None,
                LocalFile::Present | LocalFile::Unreachable => Some(remove_local_file(&path)),
            };

            move |desktop: &mut Self| match removed {
                Some(Ok(())) => desktop.local_file_deleted(&path),

                Some(Err(error)) => {
                    let error = error.context("Could not delete the file");

                    desktop.answer_file_action(NoticeArea::History, &path, Err(error));
                }

                // Somebody else was faster. The record must not claim the file any longer.
                None => desktop.tell_missing(&path),
            }
        });
    }

    /// This record was stored. The rows tell that before the page is loaded again.
    ///
    /// Otherwise they would offer for a moment what has just been done.
    /// `original` is what was known about the file before.
    /// The first record of a capture takes the path from older ones, as in the storage.
    pub(super) fn renew_rows(&mut self, entry: &HistoryEntry, original: Option<&HistoryEntry>) {
        let path = Path::new(&entry.local_path);

        match original {
            None => self.forget_path(path, i64::MAX),
            // It comes late, so another record of the same capture can have the path as well.
            Some(original) if original.id == 0 => self.forget_path(path, entry.created_at),
            Some(_) => {}
        }

        let history = &mut self.state.history;
        let stamp = history.stamps.get(&entry.id);
        let rows = history.rows.iter_mut().chain(&mut history.recent);

        for row in rows.filter(|row| row.token.entry_id == entry.id) {
            *row = HistoryRow {
                file: row.file,
                ..row_from_entry(entry, stamp, row.token.generation)
            };
        }
    }

    /// The file is gone. Nothing may offer it any more, whatever the database says.
    ///
    /// Its record keeps the path unless `ShareR` itself has deleted the file.
    pub(super) fn withdraw_file(&mut self, path: &Path) {
        let history = &mut self.state.history;
        let rows = history.rows.iter_mut().chain(&mut history.recent);

        // The same file can belong to several records.
        for row in rows.filter(|row| Path::new(&row.local_path) == path) {
            row.file = LocalFile::Missing;
        }

        self.local_file_removed(path);
    }

    /// The row behind a token. The user hears about it when it is not there any more.
    pub(super) fn expect_row(&mut self, token: RowToken) -> Option<HistoryRow> {
        let row = self.history_row(token).cloned();

        if row.is_none() {
            self.notify(NoticeArea::History, HISTORY_CHANGED, true);
        }

        row
    }

    /// Show the record of a row on the capture page. `file` is what is left of its file.
    pub(super) fn show_row(&mut self, row: &HistoryRow, file: LocalFile) {
        match self.stored_entry(row) {
            Ok(entry) => self.show_entry(entry, file),
            Err(error) => self.notify_result(NoticeArea::History, Err(error)),
        }
    }

    /// The file of a row is certainly gone.
    ///
    /// The row and the latest result do not offer it any longer, and the user is told once.
    pub(super) fn tell_missing(&mut self, path: &Path) {
        if !path.as_os_str().is_empty() {
            self.withdraw_missing_file(path);
        }

        self.notify(NoticeArea::History, FILE_NOT_FOUND, true);
    }

    pub(super) fn ask_about_row(
        &mut self,
        token: RowToken,
        question: impl FnOnce(Box<HistorySelection>) -> Option<Confirmation>,
    ) {
        let Some(row) = self.expect_row(token) else {
            return;
        };

        match self.confirmation_entry(&row) {
            Ok(entry) => {
                if let Some(confirmation) = question(Box::new(HistorySelection { row, entry })) {
                    self.ask(confirmation);
                }
            }

            Err(error) => self.notify_result(NoticeArea::History, Err(error)),
        }
    }

    /// Somebody else removed the file. The list looks for all of its files again.
    pub(super) fn withdraw_missing_file(&mut self, path: &Path) {
        self.withdraw_file(path);
        // Without this the next look at the list finds the same.
        let _ = self.follow_history();
    }

    /// Take a file out of the rows from before `end`, as in the storage.
    fn forget_path(&mut self, path: &Path, end: i64) {
        let history = &mut self.state.history;
        let rows = history.rows.iter_mut().chain(&mut history.recent);

        for row in rows.filter(|row| row.created_at < end && Path::new(&row.local_path) == path) {
            row.local_path.clear();
            row.file = LocalFile::default();
        }
    }

    /// The file is deleted, as the user wanted. Its records must not claim it any longer.
    ///
    /// The list shows at once what is left of them.
    /// Nothing may say in between that a file cannot be found, because it was never lost.
    fn local_file_deleted(&mut self, path: &Path) {
        let _ = self.storage.set_lock_wait_timeout(CLEANUP_WAIT);
        let cleanup = self.storage.forget_deleted_file(&path.to_string_lossy());
        let _ = self.storage.set_lock_wait_timeout(LOCK_WAIT);

        if let Ok(removed) = &cleanup {
            for id in removed {
                self.history_entry_removed(*id);
            }

            self.forget_path(path, i64::MAX);
        }

        self.withdraw_file(path);
        self.finish_local_deletion(cleanup.map(drop));
    }

    /// The request that is shown, or the one that is still on its way.
    fn history_selection(&self) -> Selection {
        let history = &self.state.history;

        Selection {
            page: self.history.requested_page,
            sort: history.sort,
            query: history.query.clone(),
            filter: history.filter,
        }
    }

    fn load_history(&mut self, selection: Selection) -> Result<()> {
        let Selection {
            page,
            sort,
            query,
            filter,
        } = selection;

        self.history.generation = self
            .history
            .loader
            .submit(page, sort, query.clone(), filter)?;
        self.history.requested_page = page;
        self.history.suspended = false;
        let history = &mut self.state.history;

        history.sort = sort;
        history.query = query;
        history.filter = filter;
        history.load = HistoryLoad::Checking;
        history.failure.clear();
        self.renew_tokens();

        Ok(())
    }

    /// Drop every old action token immediately, before any asynchronous result arrives.
    ///
    /// The rows stay on screen meanwhile, and what they offer works with their new tokens.
    /// Every action still compares the row with its stored record.
    fn renew_tokens(&mut self) {
        let generation = self.history.generation;
        let history = &mut self.state.history;

        for row in history.rows.iter_mut().chain(&mut history.recent) {
            row.token.generation = generation;
        }
    }

    fn report_history_error(&mut self, context: &str, result: Result<()>) {
        if let Err(error) = result {
            self.notify(NoticeArea::History, format!("{context}: {error:#}"), true);
        }
    }

    /// The page explains it in plain words. The technical ones are for a report.
    fn history_failed(&mut self, error: &anyhow::Error) {
        let history = &mut self.state.history;

        history.rows.clear();
        history.load = HistoryLoad::Failed;
        history.failure = format!("{error:#}");
    }

    fn show_history_page(&mut self, page: usize) {
        let result = self.load_history(Selection {
            page,
            ..self.history_selection()
        });

        self.report_history_error("Could not load history", result);
    }

    fn apply_history_reply(&mut self, Reply { generation, page }: Reply) {
        let is_wanted = generation == self.history.generation
            && self.state.history.is_checking()
            && !self.history.suspended;

        if !is_wanted {
            return;
        }

        match page {
            Ok(page) => self.show_loaded_page(page),
            Err(error) => self.history_failed(&error),
        }
    }

    fn show_loaded_page(&mut self, page: HistoryPage) {
        let generation = self.history.generation;
        let history = &mut self.state.history;

        // A picture that is still awaited was not seen, but the one before it was.
        for (id, stamp) in std::mem::take(&mut history.stamps) {
            if !history.awaited.contains(&id) {
                history.seen.insert(id, stamp);
            }
        }

        history.seen.retain(|id, _| page.stamps.contains_key(id));
        history.rows = rows_from_entries(&page.entries, &page, generation);
        history.recent = rows_from_entries(&page.recent, &page, generation);
        history.page = page.page;
        history.total = page.total;
        history.counts = page.counts;
        history.load = HistoryLoad::Loaded;
        // The shape of a picture is part of the page, so nothing has to move later.
        history.heads = page.heads;
        history.stamps = page.stamps;
        self.history.requested_page = page.page;
        self.follow_thumbnails();
        self.check_latest_file();
    }

    /// The Capture page may show a file that somebody has removed meanwhile.
    fn check_latest_file(&mut self) {
        let history = &self.state.history;
        let latest = &self.state.latest.receipt.local_path;
        let is_gone = history.rows.iter().chain(&history.recent).any(|row| {
            row.file == LocalFile::Missing && !latest.is_empty() && row.local_path == *latest
        });

        if is_gone {
            let path = PathBuf::from(latest);

            self.local_file_removed(&path);
        }
    }

    /// Whether an upload still needs this record and its file. The user hears about it.
    ///
    /// The worker writes the link into the unchanged record. A changed one would stay without it.
    fn is_being_sent(&mut self, entry_id: i64) -> bool {
        let is_sent = self.state.uploading_entry() == Some(entry_id);

        if is_sent {
            self.ask_to_wait(NoticeArea::History, "or cancel it first");
        }

        is_sent
    }

    /// The stored record of a row that is still on screen.
    fn confirmation_entry(&self, expected: &HistoryRow) -> Result<HistoryEntry> {
        self.history_row(expected.token).context(HISTORY_CHANGED)?;

        self.stored_entry(expected)
    }

    /// The stored record of a row, if both still describe the same thing.
    fn stored_entry(&self, expected: &HistoryRow) -> Result<HistoryEntry> {
        let entry = self
            .storage
            .history_entry(expected.token.entry_id)?
            .context(HISTORY_CHANGED)?;

        anyhow::ensure!(
            entry.local_path == expected.local_path
                && entry.link == expected.link
                && entry.delete_url == expected.delete_link
                && display_name(&entry.filename) == expected.filename,
            HISTORY_CHANGED
        );

        Ok(entry)
    }

    /// The question belongs to the lists of that moment, also to the newest records.
    ///
    /// Every new list gives its rows new tokens, so an old one finds none of them.
    fn confirm_unchanged(&self, selection: &HistorySelection) -> Result<()> {
        anyhow::ensure!(
            self.confirmation_entry(&selection.row)? == selection.entry,
            HISTORY_CHANGED
        );

        Ok(())
    }

    fn finish_local_deletion(&mut self, cleanup: Result<()>) {
        let result =
            match cleanup {
                Ok(()) => self
                    .refresh_history()
                    .map(|()| "File deleted".to_owned())
                    .context("The file is deleted, but the history could not be loaded again"),

                Err(error) => Err(error
                    .context("The file is deleted, but its history entry could not be updated")),
            };

        self.notify_result(NoticeArea::History, result);
    }
}

/// Say why nothing can be done with a file whose folder cannot be opened.
pub(super) fn folder_is_away(failure: &anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!("{failure}: its folder cannot be reached right now")
}

fn next_sort(current: HistorySort, column: HistorySortColumn) -> HistorySort {
    let direction = if current.column == column {
        match current.direction {
            SortDirection::Ascending => SortDirection::Descending,
            SortDirection::Descending => SortDirection::Ascending,
        }
    } else {
        // Newest and largest are what people look for, a name begins with A.
        // A link that ends soon is more urgent than one that stays.
        match column {
            HistorySortColumn::CreatedAt | HistorySortColumn::Size => SortDirection::Descending,
            HistorySortColumn::Filename | HistorySortColumn::ExpiresAt => SortDirection::Ascending,
        }
    };

    HistorySort { column, direction }
}

pub(crate) fn page_count(total: u64) -> usize {
    let total = usize::try_from(total).unwrap_or(usize::MAX);

    total.max(1).div_ceil(PAGE_SIZE)
}

fn rows_from_entries(
    entries: &[HistoryEntry],
    page: &HistoryPage,
    generation: u64,
) -> Vec<HistoryRow> {
    entries
        .iter()
        .map(|entry| HistoryRow {
            file: page.files.get(&entry.id).copied().unwrap_or_default(),
            ..row_from_entry(entry, page.stamps.get(&entry.id), generation)
        })
        .collect()
}

/// `stamp` tells what its file is like. Another program can have changed it since it was recorded.
fn row_from_entry(entry: &HistoryEntry, stamp: Option<&Stamp>, generation: u64) -> HistoryRow {
    let size_bytes = stamp
        .and_then(|stamp| stamp.file_bytes)
        .unwrap_or(entry.size_bytes);

    HistoryRow {
        token: RowToken {
            generation,
            entry_id: entry.id,
        },
        created_at: entry.created_at,
        filename: display_name(&entry.filename),
        size_bytes,
        recorded_bytes: entry.size_bytes,
        size: format_size(size_bytes).into(),
        expires: if entry.expires_at.is_empty() {
            if entry.link.is_empty() {
                "—".into()
            } else {
                "Set by the host".into()
            }
        } else {
            display_text(&entry.expires_at)
        },
        link_ends_at: entry.link_ends_at(),
        is_unanswered: entry.is_unanswered(),
        link: entry.link.clone(),
        delete_link: entry.delete_url.clone(),
        local_path: entry.local_path.clone(),
        file: LocalFile::default(),
    }
}

/// Older versions have recorded files from the clipboard without a name.
pub(super) fn display_name(filename: &str) -> SharedString {
    if filename.trim().is_empty() {
        UNNAMED.into()
    } else {
        display_text(filename)
    }
}

fn display_text(value: &str) -> SharedString {
    safe_text(value).into_owned().into()
}

fn remove_local_file(path: &Path) -> Result<()> {
    let parent = path.parent().context("its folder is not known")?;
    let filename = path.file_name().context("it has no name")?;
    let directory = Dir::open_ambient_dir(parent, ambient_authority())
        .context("its folder could not be opened")?;

    Ok(directory.remove_file(filename)?)
}

#[cfg(test)]
impl Desktop {
    /// Drive the background worker until the current request is answered.
    pub(super) fn wait_for_history(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);

        while self.state.history.is_checking() {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());

            assert!(!remaining.is_zero(), "history did not complete");
            let reply = self
                .history
                .loader
                .wait_for_reply(remaining)
                .expect("history worker must complete the test request");

            self.apply_history_reply(reply);
        }
    }
}

#[cfg(test)]
mod tests;
