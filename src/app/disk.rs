//! Questions to a drive that may not answer.
//!
//! A network drive that is away keeps everybody waiting for up to a minute.
//! The window must not stand still for that long, so a thread of its own asks.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        mpsc::{self, Receiver, RecvTimeoutError, TryRecvError},
    },
    thread,
    time::Duration,
};

use sharer::storage::{LocalFile, look_for_local_file};

use super::{
    desktop::Desktop,
    fault::FAULT,
    picture_file::Stamp,
    state::{Notice, NoticeArea, Tone, Wait},
};

/// A drive that is there answers within this time, and nobody notices a wait.
pub(super) const PATIENCE: Duration = Duration::from_millis(100);

const WAITING: &str = "Waiting for the folder";
const NO_ANSWER_YET: &str = "its drive does not answer yet";

/// What follows as soon as the drive has answered.
type Next = Box<dyn FnOnce(&mut Desktop) + Send>;

/// A question whose answer is still to come.
#[derive(Debug)]
pub(super) struct Question {
    next: Receiver<Next>,
    area: NoticeArea,
    kind: Kind,
}

#[derive(Debug)]
enum Kind {
    /// It was begun, and its end has to be heard.
    Work,
    /// The user has asked for something that is only worth doing right now.
    Wish,
    /// A wish that changes the clipboard, only for as long as this is there.
    Copy(#[expect(dead_code, reason = "a thread only looks whether it is still there")] Arc<()>),
}

/// What another program has changed since the files on screen were read.
#[derive(Debug, Default)]
pub(super) struct Changed {
    is_latest: bool,
    is_listed: bool,
}

/// What a drive says about the file of a capture.
#[derive(Clone, Copy, Debug)]
pub(super) struct Found {
    pub file: LocalFile,
    /// Nothing if it is no file that can be read.
    pub size: Option<u64>,
}

impl Found {
    pub(super) fn at(path: &Path) -> Self {
        Self {
            file: look_for_local_file(path),
            size: path
                .metadata()
                .ok()
                .filter(std::fs::Metadata::is_file)
                .map(|metadata| metadata.len()),
        }
    }
}

impl Desktop {
    /// Whether an answer of a drive is still to come.
    pub(super) const fn is_asking_a_drive(&self) -> bool {
        !self.questions.is_empty()
    }

    /// Ask a drive for something that the user wants, and do what the question returns.
    ///
    /// A newer wish takes the place of an earlier one that still waits.
    /// Whatever the answer relies on can have changed by the time it is used.
    pub(super) fn ask_drive<A>(
        &mut self,
        area: NoticeArea,
        question: impl FnOnce() -> A + Send + 'static,
    ) where
        A: FnOnce(&mut Self) + Send + 'static,
    {
        self.withdraw_wishes();
        self.send_to_drive(Kind::Wish, area, question);
    }

    /// The same for a file that has to go to the clipboard.
    ///
    /// The question gets what a newer wish takes away. Nothing may reach the clipboard after that.
    pub(super) fn copy_from_drive<A>(
        &mut self,
        area: NoticeArea,
        question: impl FnOnce(&Weak<()>) -> A + Send + 'static,
    ) where
        A: FnOnce(&mut Self) + Send + 'static,
    {
        self.withdraw_wishes();
        self.withdraw_copies();
        let wish = Arc::new(());
        let mark = Arc::downgrade(&wish);

        self.send_to_drive(Kind::Copy(wish), area, move || question(&mark));
    }

    pub(super) fn withdraw_file_copy(&mut self) {
        self.questions
            .retain(|question| !matches!(question.kind, Kind::Copy(_)));
    }

    /// The same for work whose end has to be heard, whatever the user does meanwhile.
    pub(super) fn work_on_drive<A>(
        &mut self,
        area: NoticeArea,
        work: impl FnOnce() -> A + Send + 'static,
    ) where
        A: FnOnce(&mut Self) + Send + 'static,
    {
        self.send_to_drive(Kind::Work, area, work);
    }

    /// Look whether another program has changed a file whose picture is shown.
    ///
    /// Nobody waits for the answer, and without a change an open menu keeps its rows.
    pub(super) fn glance_at_files(&mut self) {
        // As long as a drive is away, one look at it is enough.
        if self.glance.is_some() {
            return;
        }

        let history = &self.state.history;
        let listed = history
            .rows
            .iter()
            .chain(&history.recent)
            // Any other list is about to come, or was not wanted.
            .filter(|_| history.is_loaded())
            .filter_map(|row| {
                let stamp = history.stamps.get(&row.token.entry_id)?;

                Some((PathBuf::from(&row.local_path), *stamp))
            })
            .collect::<Vec<_>>();
        let latest = self
            .previewer
            .source()
            .map(|(path, stamp)| (path.to_owned(), stamp));
        let (done, glance) = mpsc::sync_channel(1);
        // Without a thread the pictures stay as they are.
        let _ = thread::Builder::new()
            .name("sharer-glance".to_owned())
            .spawn(move || {
                done.send(Changed {
                    // A file that is gone or out of reach has no other picture.
                    is_latest: latest.is_some_and(|(path, stamp)| {
                        Stamp::of(&path).is_some_and(|current| current != stamp)
                    }),
                    is_listed: listed
                        .iter()
                        .any(|(path, stamp)| Stamp::of(path) != Some(*stamp)),
                })
            });

        self.glance = Some(glance);
    }

    pub(super) const fn is_glancing(&self) -> bool {
        self.glance.is_some()
    }

    /// Show what other programs have changed. Returns whether there is something new.
    pub(super) fn hear_glance(&mut self) -> bool {
        let Some(glance) = &self.glance else {
            return false;
        };
        let Changed {
            is_latest,
            is_listed,
        } = match glance.try_recv() {
            Err(TryRecvError::Empty) => return false,
            answer => answer.unwrap_or_default(),
        };

        self.glance = None;

        if is_latest {
            self.previewer.forget_source();
            self.refresh_preview();
        }

        if is_listed {
            // Without its worker the list says by itself that it could not be loaded.
            let _ = self.follow_history();
        }

        is_latest || is_listed
    }

    /// Go on with whatever the drives have answered. Returns whether there was something.
    pub(super) fn hear_drives(&mut self) -> bool {
        let mut answers = Vec::new();

        self.questions.retain(|question| {
            let answer = match question.next.try_recv() {
                Ok(next) => Some(next),
                Err(TryRecvError::Disconnected) => None,
                Err(TryRecvError::Empty) => return true,
            };

            answers.push((question.area, answer));

            false
        });

        if answers.is_empty() {
            return false;
        }

        self.end_wait();

        for (area, answer) in answers {
            match answer {
                Some(next) => next(self),
                None => self.notify(area, FAULT, true),
            }
        }

        true
    }

    /// What the user has asked for is not wanted any more.
    pub(super) fn withdraw_wishes(&mut self) {
        self.questions
            .retain(|question| matches!(question.kind, Kind::Work));

        if self.questions.is_empty() {
            self.end_wait();
        }
    }

    /// Take back that something waits for a drive.
    fn end_wait(&mut self) {
        self.state
            .notice
            .take_if(|notice| notice.wait.is_some_and(|wait| wait.is_for_drive));
    }

    fn send_to_drive<A>(
        &mut self,
        kind: Kind,
        area: NoticeArea,
        work: impl FnOnce() -> A + Send + 'static,
    ) where
        A: FnOnce(&mut Self) + Send + 'static,
    {
        let (done, next) = mpsc::sync_channel::<Next>(1);
        // Without a thread the channel is closed at once, and that is the answer.
        let _ = thread::Builder::new()
            .name("sharer-drive".to_owned())
            .spawn(move || done.send(Box::new(work())));

        match next.recv_timeout(self.patience) {
            Ok(next) => next(self),

            Err(RecvTimeoutError::Disconnected) => self.notify(area, FAULT, true),

            Err(RecvTimeoutError::Timeout) => {
                self.questions.push(Question { next, area, kind });
                self.answer(Notice {
                    area,
                    text: format!("{WAITING}: {NO_ANSWER_YET}"),
                    failed: true,
                    tone: Tone::Caution,
                    wait: Some(Wait {
                        reason: WAITING,
                        instead: NO_ANSWER_YET,
                        is_for_drive: true,
                    }),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc::Sender, time::Instant};

    use sharer::upload::UploaderKind;

    use super::*;
    use crate::app::{
        artifact::CaptureTarget,
        history::{FILE_NOT_FOUND, HistoryRow, LocalFileAction},
        job::FailureStage,
        state::{Page, Warning},
        tests::support::{Fixture, local_history_file, png, take_away},
    };

    /// A drive that answers as soon as the test says so, and how the user hears about it.
    fn slow_drive() -> (Sender<&'static str>, impl FnOnce() -> Next + Send) {
        let (answer, awaited) = mpsc::channel();

        (answer, move || {
            let text = awaited.recv().unwrap();

            Box::new(move |desktop: &mut Desktop| desktop.warn(Warning::new(text, "")))
        })
    }

    /// Tick as the interface does until every drive has answered.
    fn wait_for_drives(desktop: &mut Desktop) {
        while desktop.expects_an_answer() {
            assert!(desktop.needs_tick());
            desktop.tick(Instant::now());
            thread::yield_now();
        }
    }

    fn told(desktop: &Desktop) -> Option<(&str, bool)> {
        let notice = desktop.state.notice.as_ref()?;

        Some((notice.text.as_str(), notice.wait.is_some()))
    }

    #[test]
    fn a_drive_that_does_not_answer_holds_up_nobody() {
        let mut fixture = Fixture::new();
        let desktop = &mut fixture.desktop;

        desktop.patience = Duration::ZERO;
        let (_first, question) = slow_drive();

        desktop.ask_drive(NoticeArea::History, question);
        assert_eq!(
            told(desktop),
            Some((
                "Waiting for the folder: its drive does not answer yet",
                true
            ))
        );
        assert!(desktop.needs_tick());

        // What was begun is heard to its end. Of the wishes only the last one counts.
        let (work, question) = slow_drive();

        desktop.work_on_drive(NoticeArea::History, question);
        let (second, question) = slow_drive();

        desktop.ask_drive(NoticeArea::History, question);
        assert_eq!(desktop.questions.len(), 2);
        assert!(!desktop.hear_drives(), "nobody has answered yet");

        work.send("deleted").unwrap();
        second.send("opened").unwrap();
        wait_for_drives(desktop);
        let told_words = |warning: &Warning| warning.what.clone().unwrap();
        let mut answers: Vec<_> = desktop.state.warnings.iter().map(told_words).collect();

        answers.sort();
        assert_eq!(answers, ["deleted", "opened"]);
        assert_eq!(told(desktop), None);

        // A wish that is taken back does not wait any more, but work still does.
        let (_third, question) = slow_drive();

        desktop.ask_drive(NoticeArea::History, question);
        desktop.withdraw_wishes();
        assert_eq!(told(desktop), None);
        let (_fourth, question) = slow_drive();

        desktop.work_on_drive(NoticeArea::History, question);
        desktop.withdraw_wishes();
        assert!(told(desktop).is_some_and(|(_, waits)| waits));
    }

    #[test]
    fn a_file_that_comes_late_does_not_replace_something_newer() {
        for newer in ["", "a text", "an image", "another wish"] {
            let mut fixture = Fixture::new();
            let desktop = &mut fixture.desktop;
            let (answer, awaited) = mpsc::channel();
            let (tell, told) = mpsc::channel();

            desktop.patience = Duration::ZERO;
            desktop.copy_from_drive(NoticeArea::Latest, move |copy| {
                awaited.recv().unwrap();
                tell.send(copy.strong_count() > 0).unwrap();

                |_: &mut Desktop| {}
            });

            match newer {
                "a text" => desktop.copy_example("a text"),
                "an image" => desktop.copy_image(NoticeArea::Latest, Path::new("/nowhere/a.png")),
                "another wish" => desktop.ask_drive(NoticeArea::Latest, || |_: &mut Desktop| {}),
                _ => {}
            }

            answer.send(()).unwrap();
            assert_eq!(told.recv().unwrap(), newer.is_empty(), "{newer}");
        }
    }

    #[test]
    fn a_question_that_goes_wrong_is_told_as_a_fault() {
        let mut fixture = Fixture::new();

        fixture.desktop.ask_drive(NoticeArea::Latest, || -> Next {
            panic!("a fault while a drive is asked")
        });
        assert_eq!(told(&fixture.desktop), Some((FAULT, false)));
    }

    #[test]
    fn everything_about_a_saved_file_also_works_on_a_slow_drive() {
        let mut fixture =
            Fixture::with_config(|config| config.uploader_kind = UploaderKind::Litterbox);
        let storage = fixture.open_storage();
        let image = png(4, 4, [9, 9, 9, 255]);
        let entry = local_history_file(fixture.directory.path(), &storage, "a.png", &image);
        let row = |desktop: &Desktop| -> HistoryRow { desktop.state.history.rows[0].clone() };

        fixture.desktop.window_shown();
        fixture.desktop.patience = Duration::ZERO;

        // Showing it leads to the capture page, unless the user has gone elsewhere meanwhile.
        for (elsewhere, page) in [
            (None, Page::Capture),
            (Some(Page::Settings), Page::Settings),
        ] {
            let desktop = &mut fixture.desktop;

            desktop.show_page(Page::History);
            desktop.wait_for_history();
            let token = row(desktop).token;

            desktop.open_recent(token);

            if let Some(elsewhere) = elsewhere.filter(|_| desktop.expects_an_answer()) {
                desktop.show_page(elsewhere);
                wait_for_drives(desktop);
                assert_eq!(desktop.state.page, page);
            } else {
                wait_for_drives(desktop);
                assert_eq!(desktop.state.latest.receipt.local_path, entry.local_path);
            }

            assert_eq!(told(desktop), None);
        }

        let desktop = &mut fixture.desktop;

        desktop.show_page(Page::History);
        desktop.wait_for_history();
        let target = CaptureTarget::Row(row(desktop).token);

        desktop.run_file_action(target, LocalFileAction::CopyImage);
        wait_for_drives(desktop);
        assert!(told(desktop).is_some_and(|(_, waits)| !waits));

        desktop.upload(target);
        wait_for_drives(desktop);
        assert!(desktop.state.work.is_uploading());
        assert!(fixture.jobs.try_recv().is_ok());
        fixture.fail_job(FailureStage::Upload, "the host is asleep");

        let desktop = &mut fixture.desktop;

        desktop.show_page(Page::History);
        desktop.wait_for_history();
        take_away(&entry.local_path);

        for action in [LocalFileAction::Open, LocalFileAction::Reveal] {
            let target = CaptureTarget::Row(row(desktop).token);

            desktop.run_file_action(target, action);
            wait_for_drives(desktop);
            assert_eq!(told(desktop), Some((FILE_NOT_FOUND, false)));
            desktop.wait_for_history();
        }
    }

    #[test]
    fn settings_are_saved_as_soon_as_a_slow_drive_takes_captures() {
        for is_changed in [false, true] {
            let mut fixture = Fixture::new();
            let folder = fixture.directory.path().join("elsewhere");
            let desktop = &mut fixture.desktop;

            desktop.patience = Duration::ZERO;
            desktop.edit_settings(|draft| draft.capture_directory = folder.display().to_string());
            desktop.save_settings();

            // What the user writes meanwhile is not saved without being asked for.
            let is_changed = is_changed && desktop.expects_an_answer();

            if is_changed {
                desktop.edit_settings(|draft| draft.behavior.completion_sound = true);
            }

            wait_for_drives(desktop);
            assert_eq!(desktop.state.settings.dirty, is_changed);
            assert_eq!(told(desktop), None);
        }
    }
}
