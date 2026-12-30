//! Applying worker results to the latest receipt, the status, and the history.

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use num_traits::ToPrimitive as _;
use sharer::{
    history::HistoryEntry, presentation::by_system, storage::LocalFile, upload::UploadPayload,
};

use super::{
    capture::cancelling_detail,
    desktop::{Desktop, Effect},
    history::FILE_GONE,
    job::{FailureStage, JobResult, ProcessedUpload},
    quitting::Quitting,
    state::{
        Copied, Failure, JobFile, Latest, Notice, NoticeArea, Page, Receipt, Status, StatusKind,
        Tone, UploadWork, WindowPresence, Work, append_sentence,
    },
};
use crate::{cli::Task, ui::words::short_folder};

/// Added to the outcome of a result whose file was deleted afterwards.
pub(crate) const LOCAL_FILE_GONE: &str = FILE_GONE;
/// Another program has changed the file whose picture is shown.
pub(crate) const FILE_CHANGED: &str =
    "The file has changed since it was shown. Upload sends it as it is now.";
/// A canceled upload that led to a link all the same.
const CANCELED_TOO_LATE: &str = "The host had the whole file before you canceled";
/// Why a file is here although captures are not saved.
pub(crate) const RESCUED: &str = "Kept because it was not uploaded";
/// The clipboard has the image of a new capture.
const IMAGE_COPIED: &str = "Image copied to clipboard";
/// The headline of a capture without a link.
pub(crate) const SAVED: &str = by_system("Saved on this Mac", "Saved on this PC");

impl Desktop {
    /// Copy the transfer progress of the worker into the running job.
    ///
    /// Returns whether there is anything new to show.
    pub(super) fn update_upload_progress(&mut self, now: Instant) -> bool {
        let before = self.state.work.clone();

        self.copy_upload_progress(now);

        self.state.work != before
    }

    pub(super) fn receive_job_result(&mut self, result: JobResult) {
        // The worker has read the clipboard by now. Another program would find something else
        // there, and could upload it although nobody has asked for that.
        // Every other action is over before its job begins, and the job can be about an older one.
        self.pending.owed.take_if(|task| *task == Task::Clipboard);

        match result {
            JobResult::CaptureComplete { restore_window } => {
                self.recording_stop = None;

                // It reached its limit, or the user has pressed Stop.
                self.finish_recording();

                if restore_window {
                    self.request(Effect::RestoreWindow);
                }
            }

            JobResult::FileReady { file, saved } => {
                self.file_ready(file, saved);
                self.hand_out_sending();
            }

            JobResult::Success(mut upload) => {
                let was_quitting = self.pending.quit.is_some();

                // Without a file for the question there is nothing to upload again either.
                if upload.undecided.is_some()
                    && let Some(failure) = &mut upload.upload_failure
                {
                    self.explain_metadata(failure);
                }

                let question = upload
                    .undecided
                    .take()
                    .zip(upload.upload_failure.clone())
                    .map(|(file, failure)| (failure.reason, file, upload.entry.clone()));
                let unsaved = upload.unsaved.take();

                // The slip leaves with the job, often before anybody could read it.
                self.state.refused_next = self.says_to_wait();
                self.apply_success(*upload);

                if let Some(capture) = unsaved {
                    self.hold_uploaded(*capture);
                }

                if let Some((reason, file, capture)) = question {
                    self.ask_about_metadata(&reason, file, Some(Box::new(capture)));
                }

                if self.goes_on_with_held() {
                    return;
                }

                self.tell_interrupted();
                self.work_settled();

                if !was_quitting {
                    self.hand_out_result();
                }
            }

            JobResult::Error { failure, payload } => self.job_failed(failure, payload),
        }
    }

    /// Show a new record in the open history. Without a window the next one loads it anyway.
    pub(super) fn follow_history(&mut self) -> anyhow::Result<()> {
        if self.history_is_active() {
            self.refresh_history()?;
        }

        Ok(())
    }

    /// Put an earlier result back on the capture page.
    pub(super) fn show_entry(&mut self, entry: HistoryEntry, file: LocalFile) {
        // The links that only the page has can belong to this very entry.
        let recorded = self.record_latest().ok().flatten();
        let entry = recorded
            .filter(|recorded| recorded.id == entry.id)
            .unwrap_or(entry);

        self.clear_receipt();
        let path = PathBuf::from(&entry.local_path);

        self.tell(Status::new(
            Tone::Neutral,
            result_status(!entry.link.is_empty(), None),
            "",
        ));
        self.state.latest.outcome = Status::clone(&self.state.status);
        self.state.latest.receipt = Receipt {
            history_saved: true,
            ..Receipt::from(entry)
        };
        self.show_page(Page::Capture);

        if file == LocalFile::Missing {
            self.local_file_removed(&path);
        }

        self.refresh_preview();
    }

    /// A job could not even start, or failed before the worker saw it.
    pub(super) fn fail(&mut self, stage: FailureStage, error: &str) {
        self.begin_attempt();
        self.apply_failure(Failure::new(stage, error));
    }

    /// The history no longer keeps the latest result.
    pub(super) fn history_entry_removed(&mut self, entry_id: i64) {
        // Another record can get the same number.
        self.state.failed_uploads.remove(&entry_id);
        let receipt = &mut self.state.latest.receipt;

        if entry_id != 0 && receipt.entry_id == entry_id {
            receipt.history_saved = false;
            receipt.entry_id = 0;
        }

        // The page that is loaded next has no such row either.
        let history = &mut self.state.history;

        for rows in [&mut history.rows, &mut history.recent] {
            rows.retain(|row| row.token.entry_id != entry_id);
        }
    }

    /// Keep the link of the latest result, if the history could not do that before.
    ///
    /// Once another result comes, nothing else has it, nor the link to delete the upload.
    /// So this is tried once before it leaves the page, which has told that the link is at risk.
    /// Returns what is stored now, unless there was nothing left to do.
    pub(super) fn record_latest(&mut self) -> anyhow::Result<Option<HistoryEntry>> {
        let Some((mut entry, original)) = self.state.latest.unrecorded.clone() else {
            return Ok(None);
        };

        self.storage
            .complete_history_upload(&original, &mut entry)?;
        self.renew_rows(&entry, Some(&original));
        let latest = &mut self.state.latest;

        latest.receipt.entry_id = entry.id;
        latest.receipt.history_saved = true;
        latest.unrecorded = None;
        // That was the last of them, see [`upload_problems`].
        latest.receipt.problems.pop();

        // Another capture can have the name by now, or the first record is gone.
        // The file itself may still be there, so nothing says that it is not.
        if entry.local_path.is_empty() {
            self.withdraw_latest_file(Path::new(&original.local_path));
        }

        // Without its worker the list says by itself that it could not be loaded.
        let _ = self.follow_history();

        Ok(Some(entry))
    }

    /// A local file was deleted. It may belong to the latest result.
    pub(super) fn local_file_removed(&mut self, path: &Path) {
        if !self.withdraw_latest_file(path) {
            return;
        }

        self.state.latest.file_is_gone = true;
        self.state.latest.outcome.append(LOCAL_FILE_GONE);

        if !self.state.work.is_busy() {
            self.state
                .status
                .amend(|status| status.append(LOCAL_FILE_GONE));
        }
    }

    /// What one host has refused says nothing about the next one, or about another key.
    pub(super) fn forget_refusals(&mut self) {
        let is_over = |failure: &mut Failure| failure.stage.is_about_the_host();
        let latest = &mut self.state.latest;

        self.state
            .failed_uploads
            .retain(|_, failure| !failure.stage.is_about_the_host());

        if latest.receipt.upload_failure.take_if(is_over).is_some() {
            latest.outcome = Status::new(Tone::Neutral, SAVED, "");
        }

        // A file that did not arrive stays on offer, because the new host can still take it.
        if latest.ended.take_if(is_over).is_some() && latest.receipt.is_empty() {
            latest.outcome = Status::default();
        }
    }

    /// Stop offering a file with the latest result. Returns whether it did that until now.
    fn withdraw_latest_file(&mut self, path: &Path) -> bool {
        let receipt = &mut self.state.latest.receipt;

        // Row identifiers can be reused, the path is the identity of the file.
        if receipt.local_path.is_empty() || Path::new(&receipt.local_path) != path {
            return false;
        }

        receipt.local_path.clear();
        self.forget_landing();

        // Answers to actions elsewhere are not about this file.
        if matches!(&self.state.notice, Some(notice) if notice.area == NoticeArea::Latest) {
            self.state.notice = None;
        }

        self.refresh_preview();

        true
    }

    /// The worker has no result, although not always because something went wrong.
    fn job_failed(&mut self, mut failure: Failure, payload: Option<Box<UploadPayload>>) {
        self.explain_metadata(&mut failure);

        match (failure.stage, payload) {
            (FailureStage::Unseen, Some(text)) => {
                self.state.work = Work::Idle;
                self.show_latest_outcome();
                self.work_settled();
                self.ask_about_text(text);
            }

            (FailureStage::Changed, _) => self.file_has_changed(),

            (FailureStage::CaptureCanceled, _) => self.recording_canceled(failure.stage.status()),

            (stage, payload) => {
                self.pending.retries_held = None;
                self.interrupted = None;
                let reason = failure.reason.clone();

                self.apply_failure(failure);

                match payload {
                    Some(photo) if stage == FailureStage::Metadata => {
                        self.ask_about_metadata(&reason, photo, None);
                    }

                    Some(capture) => self.hold(*capture, stage),

                    None => {}
                }

                self.work_settled();
            }
        }
    }

    /// Nothing was sent, because the user has seen another picture than the file has now.
    fn file_has_changed(&mut self) {
        self.state.work = Work::Idle;
        self.state.job_file = None;
        self.show_latest_outcome();
        self.previewer.forget_source();
        self.refresh_preview();
        // Without its worker the list says by itself that it could not be loaded.
        let _ = self.follow_history();

        // Whoever only waits for the upload would never hear that it has not taken place.
        self.pending
            .quit
            .take_if(|quitting| *quitting == Quitting::WhenDone);
        let is_quitting = self.pending.quit.is_some();

        self.work_settled();

        if is_quitting {
            return;
        }

        // A window that comes back would show the page of its last visit.
        if self.state.window != WindowPresence::Shown {
            self.show_page(Page::Capture);
        }

        self.answer(Notice {
            area: NoticeArea::Latest,
            text: FILE_CHANGED.to_owned(),
            failed: true,
            tone: Tone::Neutral,
            wait: None,
        });
    }

    /// Nobody will see anything of the recording, because it was stopped before its first frame.
    fn recording_canceled(&mut self, headline: &'static str) {
        self.abandon_landing();
        self.recording_stop = None;
        self.state.work = Work::Idle;
        self.capture_canceled(headline);

        // There is nothing to look at, so nothing keeps somebody who wants to quit.
        if let Some(quitting) = &mut self.pending.quit {
            *quitting = Quitting::Anyway;
        }

        self.work_settled();
    }

    fn copy_upload_progress(&mut self, now: Instant) {
        if self.progress.is_active() {
            self.start_sending();
        }

        let Work::Uploading(upload) = &mut self.state.work else {
            return;
        };
        let Some((transferred, total)) = self.progress.snapshot() else {
            return;
        };
        let progress = if total == 0 {
            1.0
        } else {
            transferred.to_f32().unwrap_or(f32::MAX) / total.to_f32().unwrap_or(f32::MAX)
        };

        upload.progress = progress.clamp(0.0, 1.0);

        if transferred >= total && upload.transferred.is_none() {
            upload.transferred = Some(now);

            let detail = if upload.cancelling {
                cancelling_detail(*upload)
            } else {
                "Everything was sent. Waiting for the host to respond."
            };

            self.state
                .status
                .amend(|status| detail.clone_into(&mut status.detail));
        }
    }

    /// A capture turns into an upload once its local copy is safe.
    ///
    /// What was copied does so once it is read.
    fn start_sending(&mut self) {
        let detail = match self.state.work {
            Work::Saving | Work::Encoding => "ShareR is sending the capture.",
            Work::ReadingClipboard => "ShareR is sending what you copied.",
            _ => return,
        };

        self.state.work = Work::Uploading(UploadWork::default());
        self.tell(Status::new(Tone::Working, "Uploading…", detail));
    }

    /// The worker knows what it is about to send.
    ///
    /// A new capture is safe by now, so its file can be used while it travels.
    fn file_ready(&mut self, file: JobFile, saved: Option<Box<HistoryEntry>>) {
        // The worker does not tell where the file came from.
        let origin = self.state.job_file.take().and_then(|file| file.origin);

        self.state.job_file = Some(JobFile { origin, ..file });
        self.start_sending();

        let Some(entry) = saved else {
            return;
        };

        if entry.id != 0 {
            self.renew_rows(&entry, None);
        }

        self.replace_latest(Latest {
            receipt: Receipt {
                history_saved: entry.id != 0,
                ..Receipt::from(*entry)
            },
            outcome: Status::new(Tone::Neutral, result_status(false, None), ""),
            is_source: true,
            ..Latest::default()
        });
        self.refresh_preview();
        // A failure is told together with the result, which reads the history again.
        let _ = self.follow_history();
    }

    /// The result of the running job takes the place of the last one.
    ///
    /// The answer to an action in the history is not about either of them.
    fn replace_latest(&mut self, latest: Latest) {
        let answer = self
            .state
            .notice
            .take()
            .filter(|notice| notice.area == NoticeArea::History);
        let landing = self.state.landing.take();

        // Nothing else has the links of the last result.
        // It also tells whether another capture has the file of that result by now.
        let _ = self.record_latest();

        let previous = PathBuf::from(&self.state.latest.receipt.local_path);
        let is_same_file = !previous.as_os_str().is_empty()
            && previous.as_path() == Path::new(&latest.receipt.local_path);
        let playtime = self.pending.recorded.take().or(self
            .state
            .latest
            .playtime
            .filter(|_| is_same_file));
        let file_bytes = self.state.latest.file_bytes.filter(|_| is_same_file);

        self.clear_receipt();
        self.state.notice = answer;
        self.state.latest = Latest {
            playtime,
            file_bytes,
            ..latest
        };
        self.settle_landing(landing, is_same_file);
    }

    /// The held captures are saved, and what has failed before is newer.
    ///
    /// Whoever wants to quit has asked for that after the failure, so it keeps nobody here.
    fn tell_interrupted(&mut self) {
        if let Some(failure) = self.interrupted.take()
            && self.pending.quit.is_none()
        {
            self.apply_failure(failure);
        }
    }

    fn apply_failure(&mut self, failure: Failure) {
        if let Some(entry_id) = self.state.uploading_entry() {
            self.remember_failed_upload(entry_id, Some(failure.clone()));
        }

        let unsent = self.state.job_file.take().and_then(|file| file.origin);

        self.abandon_landing();
        self.recording_stop = None;
        self.state.work = Work::Idle;
        self.tell(failure.status());

        if self.state.latest.receipt.is_empty() {
            self.clear_receipt();
            self.state.latest.outcome = Status::clone(&self.state.status);
        }

        let latest = &mut self.state.latest;

        if latest.is_source {
            // Whoever cancels an upload knows why there is no link.
            latest.receipt.upload_failure =
                Some(failure).filter(|failure| failure.stage != FailureStage::UploadCancelled);
        } else {
            // Another host or a later attempt can still take the file.
            latest.unsent = unsent.filter(|_| failure.stage.is_about_the_host());
            latest.ended = Some(failure);
        }
    }

    fn apply_success(&mut self, upload: ProcessedUpload) {
        // A second link is a new record. What failed before is over for the first one as well.
        if let Some(sent) = self.state.uploading_entry() {
            self.state.failed_uploads.remove(&sent);
        }

        let excerpt = self.state.job_file.take().and_then(|file| file.excerpt);

        self.recording_stop = None;
        self.state.work = Work::Idle;
        let failure = upload.upload_failure.as_ref().map(|failure| failure.stage);
        // After a failed second upload the record still has its first link, which has ended.
        let uploaded = failure.is_none() && !upload.entry.link.is_empty();
        let detail = upload_detail(&upload, uploaded);
        let problems = upload_problems(&upload);
        let is_complete = problems.is_empty() && upload.refused_folder.is_none();
        let mut upload_failure = upload
            .upload_failure
            .clone()
            .filter(|failure| failure.stage != FailureStage::UploadCancelled);
        let is_here = upload.local_copy.is_some();
        // Without its file nothing can try that again, and maybe there is no result to show.
        let ended = upload_failure.take_if(|_| !is_here);
        let history_saved = upload.history_warning.is_none();

        self.remember_failed_upload(
            upload.entry.id,
            upload
                .upload_failure
                .clone()
                // The record itself knows of an upload that nobody has confirmed.
                .filter(|failure| failure.stage != FailureStage::UploadUnanswered),
        );
        let tone = match failure {
            None if is_complete => Tone::Success,
            // The user has asked for this end, so it is neither a success nor a failure.
            Some(FailureStage::UploadCancelled) if is_complete => Tone::Neutral,
            Some(_) | None => Tone::Caution,
        };
        let mut entry = upload.entry;

        // A link does not make the capture newer. The history knows that, if it could take it.
        if let Some(original) = &upload.original {
            entry.created_at = original.created_at;
        }

        if history_saved {
            self.renew_rows(&entry, upload.original.as_ref());
        }

        let unrecorded = (!history_saved && !entry.link.is_empty()).then(|| {
            let original = upload.original.unwrap_or_else(|| entry.clone());

            (entry.clone(), original)
        });
        let copied = upload.copied.map(|copied| self.teller.tell(copied));

        self.replace_latest(Latest {
            receipt: Receipt {
                // A record can go while its file travels, and a refusal does not bring it back.
                history_saved: history_saved && entry.id != 0,
                is_rescued: upload.was_rescued,
                upload_failure,
                refused_folder: upload.refused_folder,
                problems,
                ..Receipt::from(entry)
            },
            unrecorded,
            copied,
            ended,
            excerpt,
            ..Latest::default()
        });
        let headline = match failure {
            // Nobody knows whether it is saved here.
            Some(failure) if !is_here => failure.status(),
            _ => result_status(uploaded, failure),
        };
        let outcome = Status::new(tone, headline, detail);

        self.tell(if failure == Some(FailureStage::UploadCancelled) {
            outcome.of_kind(StatusKind::UploadCancelled)
        } else {
            outcome
        });

        if uploaded && !upload.was_unwanted && self.config.behavior.completion_sound {
            crate::sound::play_completion_async();
        }

        if let Some(path) = upload.lost_copy {
            self.withdraw_file(&path);
        }

        if history_saved && let Err(error) = self.follow_history() {
            let warning = format!("The history view could not be refreshed: {error:#}");

            self.state.status.amend(|status| status.append(&warning));
        }

        self.state.latest.outcome = Status::clone(&self.state.status);
        self.refresh_preview();
    }

    /// The history tells why a record has no link until somebody tries again.
    fn remember_failed_upload(&mut self, entry_id: i64, failure: Option<Failure>) {
        match failure {
            // Whoever cancels an upload knows why there is no link.
            Some(failure) if failure.stage != FailureStage::UploadCancelled && entry_id != 0 => {
                self.state.failed_uploads.insert(entry_id, failure);
            }

            Some(_) | None => {
                self.state.failed_uploads.remove(&entry_id);
            }
        }
    }
}

/// One readable sentence per fact about a finished job.
pub(super) fn upload_detail(upload: &ProcessedUpload, uploaded: bool) -> String {
    let mut detail = String::new();

    if uploaded && upload.was_unwanted {
        append_sentence(&mut detail, CANCELED_TOO_LATE);
    } else if uploaded {
        append_sentence(
            &mut detail,
            if let Some(warning) = &upload.clipboard_warning {
                warning
            } else if upload.copied == Some(Copied::Link) {
                "Link copied to clipboard"
            } else {
                "Link ready to copy"
            },
        );
    }

    if upload.copied == Some(Copied::Image) {
        append_sentence(&mut detail, IMAGE_COPIED);
    }

    // Without a link the headline says this already.
    if uploaded && upload.local_copy.is_some() {
        append_sentence(&mut detail, SAVED);
    }

    if upload.was_rescued {
        append_sentence(&mut detail, RESCUED);
    }

    if let Some(refused) = &upload.refused_folder {
        append_sentence(&mut detail, &refused.to_string());

        if let Some(place) = saved_instead(&upload.entry.local_path) {
            append_sentence(&mut detail, &place);
        }
    }

    for warning in upload
        .capture_warnings
        .iter()
        .chain(&upload.history_warning)
    {
        append_sentence(&mut detail, warning);
    }

    if let Some(failure) = &upload.upload_failure
        && failure.stage != FailureStage::UploadCancelled
    {
        append_sentence(&mut detail, &failure.reason);
    }

    detail
}

/// Where a file is that the chosen folder has not taken.
pub(crate) fn saved_instead(path: &str) -> Option<String> {
    (!path.is_empty()).then(|| format!("Saved in {} instead", short_folder(path)))
}

/// What did not go as asked, apart from the upload itself and from the folder.
fn upload_problems(upload: &ProcessedUpload) -> Vec<String> {
    let mut problems = Vec::new();

    if upload.was_unwanted && upload.upload_failure.is_none() {
        problems.push(CANCELED_TOO_LATE.to_owned());
    }

    let warnings = upload
        .clipboard_warning
        .iter()
        .chain(&upload.capture_warnings)
        .chain(&upload.history_warning);

    problems.extend(warnings.cloned());
    problems
}

pub(super) const fn result_status(
    uploaded: bool,
    upload_failure: Option<FailureStage>,
) -> &'static str {
    if uploaded {
        "Uploaded"
    } else {
        match upload_failure {
            Some(FailureStage::UploadCancelled) => by_system(
                "Saved on this Mac, upload canceled",
                "Saved on this PC, upload canceled",
            ),

            Some(FailureStage::UploadTimedOut) => by_system(
                "Saved on this Mac, upload timed out",
                "Saved on this PC, upload timed out",
            ),

            Some(FailureStage::UploadUnanswered) => by_system(
                "Saved on this Mac, upload not confirmed",
                "Saved on this PC, upload not confirmed",
            ),

            Some(_) => by_system(
                "Saved on this Mac, upload failed",
                "Saved on this PC, upload failed",
            ),

            None => SAVED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::support::{Fixture, UNSAVED, processed};

    #[test]
    fn a_result_says_why_a_part_of_it_did_not_work() {
        const NOT_COPIED: &str = "Link could not be copied: clipboard is busy";

        let mut fixture = Fixture::new();

        fixture.finish_job(ProcessedUpload {
            clipboard_warning: Some(NOT_COPIED.to_owned()),
            history_warning: Some(UNSAVED.to_owned()),
            ..processed(HistoryEntry {
                link: "https://files.example/a.png".to_owned(),
                ..HistoryEntry::default()
            })
        });
        let state = &fixture.desktop.state;

        assert_eq!(state.latest.receipt.problems, [NOT_COPIED, UNSAVED]);
        assert_eq!(state.status.detail, format!("{NOT_COPIED}. {UNSAVED}"));
    }
}
