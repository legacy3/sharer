//! Actions for one finished capture: its file, its links, and an upload.
//!
//! The latest one and the records of the history have the same actions.
//! They only differ in where their values are found, and in what can have changed meanwhile.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use sharer::{
    clipboard,
    history::HistoryEntry,
    storage::{LocalFile, look_for_local_file},
    upload::UploadTarget,
};

use super::{
    capture::{HOST_CHANGED, upload_options},
    desktop::Desktop,
    disk::Found,
    history::{FILE_GONE, HISTORY_CHANGED, HistoryRow, LocalFileAction, RowToken, folder_is_away},
    job::JobSource,
    launch::Opening,
    picture_file::Stamp,
    state::{Confirmation, ConfirmedAction, NoticeArea, Receipt, link_has_ended},
};

/// What did not work, in front of the reason.
const UPLOAD_FAILED: &str = "Could not upload the file";
const NO_LOCAL_FILE: &str = "there is no local file";
const NO_LONGER_THERE: &str = "it no longer exists";

/// The capture that an action is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CaptureTarget {
    /// The result on the Capture page.
    Latest,
    /// A row of the history, also one of the newest records.
    Row(RowToken),
}

impl CaptureTarget {
    /// Where the answer to an action belongs.
    const fn area(self) -> NoticeArea {
        match self {
            Self::Latest => NoticeArea::Latest,
            Self::Row(_) => NoticeArea::History,
        }
    }
}

/// Which of the two links an action is about.
#[derive(Clone, Copy)]
enum LinkKind {
    Public,
    Deletion,
}

impl Desktop {
    pub(crate) fn open_link(&mut self, target: CaptureTarget) {
        if let Some(link) = self.link(target, LinkKind::Public) {
            let opening = Opening::Link {
                area: target.area(),
                link: link.clone(),
            };

            self.open_page(&link, opening);
        }
    }

    pub(crate) fn copy_link(&mut self, target: CaptureTarget) {
        if let Some(link) = self.link(target, LinkKind::Public) {
            self.copy_web_link(target.area(), "Public link", &link);
        }
    }

    pub(crate) fn copy_deletion_link(&mut self, target: CaptureTarget) {
        if let Some(link) = self.link(target, LinkKind::Deletion) {
            self.copy_web_link(target.area(), "Deletion link", &link);
        }
    }

    /// Ask before the page of the host is opened that deletes the upload.
    pub(crate) fn ask_deletion_page(&mut self, target: CaptureTarget) {
        match target {
            CaptureTarget::Latest => {
                let receipt = &self.state.latest.receipt;

                if !receipt.delete_url.is_empty() {
                    let name = receipt.display_name();
                    let receipt = Box::new(receipt.clone());

                    self.ask(deletion_question(
                        name.clone(),
                        ConfirmedAction::OpenLatestDeletionPage { name, receipt },
                    ));
                }
            }

            CaptureTarget::Row(token) => self.ask_about_row(token, |selection| {
                (!selection.entry.delete_url.is_empty()).then(|| {
                    deletion_question(
                        selection.row.filename.to_string(),
                        ConfirmedAction::OpenHistoryDeletionPage(selection),
                    )
                })
            }),
        }
    }

    pub(super) fn open_latest_deletion_page(&mut self, name: &str, confirmed: &Receipt) {
        let current = &self.state.latest.receipt;

        if current.delete_url != confirmed.delete_url
            || current.link != confirmed.link
            || current.local_path != confirmed.local_path
            || current.display_name() != name
        {
            self.notify(
                NoticeArea::Latest,
                "The latest capture has changed. Choose the action again.",
                true,
            );

            return;
        }

        let opening = Opening::DeletionPage {
            area: NoticeArea::Latest,
            link: current.link.clone(),
        };

        self.open_page(&confirmed.delete_url, opening);
    }

    /// Copy the file of a capture or its path, or hand it to the system.
    pub(crate) fn run_file_action(&mut self, target: CaptureTarget, action: LocalFileAction) {
        let path = match target {
            CaptureTarget::Latest => self.state.latest.receipt.local_path.clone(),

            CaptureTarget::Row(token) => {
                let Some(row) = self.expect_row(token) else {
                    return;
                };

                row.local_path
            }
        };

        if path.is_empty() {
            return;
        }

        let path = PathBuf::from(path);

        if action == LocalFileAction::CopyFile {
            // The clipboard asks the drive as well.
            return self.copy_from_drive(target.area(), move |wish| {
                let found = Found::at(&path);
                let copied = if found.size.is_some() {
                    clipboard::copy_file(&path, || wish.strong_count() > 0)
                } else {
                    Ok(())
                };

                move |desktop: &mut Self| {
                    desktop.act_on_file(target, &path, action, (found, copied));
                }
            });
        }

        self.ask_drive(target.area(), move || {
            let found = Found::at(&path);

            move |desktop: &mut Self| desktop.act_on_file(target, &path, action, (found, Ok(())))
        });
    }

    /// Tell how an action on a local file ended.
    pub(super) fn answer_file_action(
        &mut self,
        area: NoticeArea,
        path: &Path,
        result: Result<String>,
    ) {
        let error = match result {
            Ok(text) => return self.notify(area, text, false),
            Err(error) => error,
        };
        let path = path.to_owned();

        self.work_on_drive(area, move || {
            let file = look_for_local_file(&path);

            move |desktop: &mut Self| desktop.file_action_failed(area, &path, error, file)
        });
    }

    /// Upload a capture that has no link, or one that has ended.
    pub(crate) fn upload(&mut self, target: CaptureTarget) {
        if !self.can_start_job() {
            return;
        }

        let row = match target {
            CaptureTarget::Latest => None,

            CaptureTarget::Row(token) => {
                let Some(row) = self.expect_row(token) else {
                    return;
                };

                Some(row)
            }
        };
        let path = PathBuf::from(row.as_ref().map_or_else(
            || self.state.latest.receipt.local_path.clone(),
            |row| row.local_path.clone(),
        ));
        // The button has named it, and the drive may leave time to choose another one.
        let host = self.config.upload_target();
        let shown = self.shown_stamp(row.as_ref(), &path);

        self.ask_drive(target.area(), move || {
            let found = Found::at(&path);

            move |desktop: &mut Self| {
                // Something else may have begun meanwhile.
                if desktop.can_start_job() {
                    desktop.upload_found(row.as_ref(), &path, (found, shown), &host);
                }
            }
        });
    }

    pub(super) fn latest_upload_source(&self, path: &Path, found: Found) -> Result<JobSource> {
        let receipt = &self.state.latest.receipt;
        let has_ended = link_has_ended(receipt.link_ends_at);

        anyhow::ensure!(
            receipt.link.is_empty() || has_ended,
            "it already has a public link"
        );
        anyhow::ensure!(!receipt.local_path.is_empty(), NO_LOCAL_FILE);
        anyhow::ensure!(
            Path::new(&receipt.local_path) == path,
            "another capture has taken its place"
        );
        anyhow::ensure!(
            found.size.is_some(),
            "it no longer exists or cannot be read"
        );

        // Reuse the history record, so the upload completes it instead of adding another one.
        // Without that record the path can lead to another capture by now.
        if receipt.history_saved && receipt.entry_id != 0 {
            let entry = self
                .storage
                .history_entry(receipt.entry_id)?
                .context(HISTORY_CHANGED)?;

            // The next record can get the number of a removed one, and the path as well.
            anyhow::ensure!(
                entry.link == receipt.link
                    && Path::new(&entry.local_path) == path
                    && entry.created_at == receipt.created_at
                    && entry.filename == receipt.filename
                    && entry.size_bytes == receipt.size_bytes,
                HISTORY_CHANGED
            );

            return Ok(JobSource::History(entry));
        }

        Ok(JobSource::ExistingLocal(HistoryEntry {
            // It tells which of two captures with the same name is the newer one.
            created_at: receipt.created_at,
            ..HistoryEntry::local(
                path.file_name()
                    .context("it has no name")?
                    .to_string_lossy()
                    .into_owned(),
                receipt.size_bytes,
                path,
            )
        }))
    }

    pub(super) fn row_upload_source(&self, row: &HistoryRow, found: Found) -> Result<JobSource> {
        anyhow::ensure!(
            row.link.is_empty() || link_has_ended(row.link_ends_at),
            "it already has a public link"
        );
        anyhow::ensure!(!row.local_path.is_empty(), NO_LOCAL_FILE);
        let entry = self
            .storage
            .history_entry(row.token.entry_id)?
            .context(HISTORY_CHANGED)?;

        anyhow::ensure!(
            entry.link == row.link
                && entry.local_path == row.local_path
                && entry.created_at == row.created_at,
            HISTORY_CHANGED
        );
        anyhow::ensure!(found.size.is_some(), "this is not a file that can be read");

        Ok(JobSource::History(entry))
    }

    /// Forget the latest result.
    pub(super) fn clear_receipt(&mut self) {
        self.state.notice = None;
        let previous = std::mem::take(&mut self.state.latest);

        self.retire(previous.preview.picture().cloned());
        self.forget_landing();
        self.refresh_preview();
    }

    /// A new attempt starts. The previous result stays until the attempt succeeds.
    pub(super) fn begin_attempt(&mut self) {
        self.state.notice = None;
        self.state.job_file = None;
        self.state.latest.is_source = false;
        self.state.latest.is_held = false;
        self.state.latest.ended = None;
        self.state.latest.unsent = None;
        self.state.refused_next = false;
        self.pending.recorded = None;
        self.forget_origin_of_landing();
    }

    /// The drive has told what is left of a file. Do what was asked for, or say why not.
    fn act_on_file(
        &mut self,
        target: CaptureTarget,
        path: &Path,
        action: LocalFileAction,
        (found, copied): (Found, Result<()>),
    ) {
        let area = target.area();

        // The list may be older than what has happened to the file.
        if found.file == LocalFile::Missing && matches!(target, CaptureTarget::Row(_)) {
            return self.tell_missing(path);
        }

        let opening = Opening::File {
            area,
            path: path.to_owned(),
            action,
        };
        let result = match action {
            LocalFileAction::CopyPath => {
                self.withdraw_copies();

                clipboard::copy_text(path.to_string_lossy().as_ref())
            }

            _ if found.size.is_none() => {
                let error = anyhow::anyhow!(NO_LONGER_THERE).context(action.failure());

                return self.file_action_failed(area, path, error, found.file);
            }

            LocalFileAction::Open => return self.open_outside(path, opening),

            LocalFileAction::Reveal => return self.reveal_outside(path, opening),

            LocalFileAction::CopyImage => return self.copy_image(area, path),

            LocalFileAction::CopyFile => copied,
        };

        self.answer_file_action(
            area,
            path,
            result
                .map(|()| action.success().to_owned())
                .context(action.failure()),
        );
    }

    /// Say why an action on a local file has failed.
    ///
    /// A file that is certainly gone is not offered any longer.
    fn file_action_failed(
        &mut self,
        area: NoticeArea,
        path: &Path,
        error: anyhow::Error,
        file: LocalFile,
    ) {
        let error = match file {
            LocalFile::Present => error,

            LocalFile::Missing => {
                self.withdraw_missing_file(path);

                if area == NoticeArea::Latest && self.state.latest.has_lost_its_file() {
                    // The result stays because of its link, and says the same.
                    return self.notify(area, FILE_GONE, true);
                }

                // The result may leave with its file. Then this is the only place for the name.
                file_is_gone(error, path)
            }

            // The system names the file, although nothing is wrong with it.
            LocalFile::Unreachable => folder_is_away(&error),
        };

        self.notify(area, format!("{error:#}"), true);
    }

    /// What the file was like whose picture has led to an upload.
    ///
    /// Nothing if nobody has seen it. A link has no picture either.
    fn shown_stamp(&self, row: Option<&HistoryRow>, path: &Path) -> Option<Stamp> {
        match row {
            Some(row) => self.state.history.shown(row.token.entry_id),
            // Until a new picture is there, somebody can only have seen the one before.
            None => self.previewer.shown(path),
        }
        .filter(|stamp| stamp.file_bytes.is_some())
    }

    /// The drive has told what is left of a file. Upload it, or say why not.
    fn upload_found(
        &mut self,
        row: Option<&HistoryRow>,
        path: &Path,
        (found, shown): (Found, Option<Stamp>),
        host: &UploadTarget,
    ) {
        if found.file == LocalFile::Missing && row.is_some_and(HistoryRow::has_local_file) {
            return self.tell_missing(path);
        }

        let source = row.map_or_else(
            || self.latest_upload_source(path, found),
            |row| self.row_upload_source(row, found),
        );
        let request = source.and_then(|source| {
            let options = upload_options(&self.config)?;

            anyhow::ensure!(self.config.upload_target().is_same_host(host), HOST_CHANGED);

            Ok((source, options))
        });

        match request {
            Ok((source, options)) => {
                // The capture page shows the file while it travels, as after its own upload.
                if let Some(row) = row {
                    self.show_row(row, found.file);

                    // It has the link now that only the page had, and needs no second one.
                    if self.state.latest.receipt.link != row.link {
                        return;
                    }
                }

                self.send_upload(source, options, shown);
                self.state.latest.is_source = self.state.work.is_uploading();
                // The user has to see what is on its way, whatever was shown until now.
                self.glance_at_files();
            }

            Err(error) => {
                let area = row.map_or(NoticeArea::Latest, |_| NoticeArea::History);

                self.file_action_failed(area, path, error.context(UPLOAD_FAILED), found.file);
            }
        }
    }

    /// A link of a capture, if it has one. The user hears about a row that is not there any more.
    fn link(&mut self, target: CaptureTarget, kind: LinkKind) -> Option<String> {
        let link = match target {
            CaptureTarget::Latest => {
                let receipt = &self.state.latest.receipt;

                match kind {
                    LinkKind::Public => receipt.link.clone(),
                    LinkKind::Deletion => receipt.delete_url.clone(),
                }
            }

            CaptureTarget::Row(token) => {
                let row = self.expect_row(token)?;

                match kind {
                    LinkKind::Public => row.link,
                    LinkKind::Deletion => row.delete_link,
                }
            }
        };

        (!link.is_empty()).then_some(link)
    }
}

/// The question before a page that deletes an upload as soon as it is open.
fn deletion_question(target: String, action: ConfirmedAction) -> Confirmation {
    Confirmation {
        title: "Open the deletion page?",
        description: "This opens the host's deletion page in your browser. The uploaded file may \
                      be deleted immediately and cannot be restored. The local file and the \
                      history entry are kept."
            .into(),
        target,
        action_label: "Open deletion page",
        action,
    }
}

/// Say which file is gone, after what did not work because of that.
fn file_is_gone(failure: anyhow::Error, path: &Path) -> anyhow::Error {
    let Some(name) = path.file_name() else {
        return failure;
    };

    anyhow::anyhow!(
        "{failure}: \u{201c}{}\u{201d} no longer exists",
        name.to_string_lossy()
    )
}

#[cfg(test)]
mod tests {
    use sharer::{history::HistoryEntry, upload::UploaderKind};

    use super::*;
    use crate::app::tests::support::Fixture;

    fn with_link(expires_at: &str) -> (Fixture, HistoryEntry) {
        let mut fixture = Fixture::with_config(|config| {
            config.uploader_kind = UploaderKind::Litterbox;
        });
        let path = fixture.directory.path().join("invoice.png");

        std::fs::write(&path, [1, 2, 3]).unwrap();
        let entry = HistoryEntry {
            id: 7,
            link: "https://files.example/a".to_owned(),
            uploaded_at: 1,
            expires_at: expires_at.to_owned(),
            ..HistoryEntry::local("invoice.png".to_owned(), 3, &path)
        };

        fixture.desktop.state.latest.receipt = entry.clone().into();

        (fixture, entry)
    }

    #[test]
    fn a_file_can_be_uploaded_again_once_its_link_has_ended() {
        let (mut fixture, entry) = with_link("3 hours (host policy)");

        fixture.desktop.upload(CaptureTarget::Latest);

        let job = fixture.jobs.try_recv().unwrap();

        assert!(matches!(
            job.source,
            JobSource::ExistingLocal(again)
                if again.id == 0 && again.link.is_empty() && again.local_path == entry.local_path
        ));
    }

    #[test]
    fn a_link_without_a_promised_end_is_not_replaced() {
        let (mut fixture, _) = with_link("2 years without access");

        fixture.desktop.upload(CaptureTarget::Latest);

        assert!(fixture.jobs.try_recv().is_err());
        assert!(fixture.desktop.state.notice.unwrap().failed);
    }
}
