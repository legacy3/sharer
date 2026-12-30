//! A controller behind [`act`](super::act) for tests of the interface.
//!
//! Effects are recorded instead of performed, so a test never captures a screen, opens a
//! file dialog, or talks to a host.
//! What it copies lands in a clipboard of its own.

use std::{cell::RefCell, path::PathBuf, time::Instant};

use async_channel::Receiver;
use gpui_kit::{App, AppContext as _, Entity, Global};
use sharer::{
    clipboard::stand_in, config::AppConfig, history::HistoryEntry, storage::PlatformStorage,
    upload::UploaderKind,
};
use tempfile::TempDir;

use super::{
    Afterglow, Effect, MainWindow, Native, Reporter, Shell, SlipWindow, Standing, StartupError,
    Whereabouts,
};
use crate::app::{
    desktop::{Desktop, DesktopEvent, TrayIcon},
    job::{FailureStage, Job, JobResult, ProcessedUpload},
    landing::Cut,
    picture_file::Picture,
    settings::settings_state,
    state::{Copied, Failure, Work},
    tests::support::{Fixture, forget_tray, png, processed},
};

/// Everything the controller asked the platform to do.
#[derive(Default)]
struct Recorder(RefCell<Vec<String>>);

impl Global for Recorder {}

/// The controller under the interface, with a throw-away profile.
pub(crate) struct TestDesktop {
    pub entity: Entity<Desktop>,
    pub jobs: std::sync::mpsc::Receiver<Job>,
    _events: Receiver<DesktopEvent>,
    directory: TempDir,
}

impl TestDesktop {
    /// A user who finished the setup, saves captures, and uploads nothing unless changed.
    pub(crate) fn start(cx: &mut App, change: impl FnOnce(&mut AppConfig)) -> Self {
        let Fixture {
            mut desktop,
            jobs,
            events,
            directory,
        } = Fixture::with_config(change);

        desktop.handle(DesktopEvent::Tray(TrayIcon::Ready), Instant::now());
        let entity = cx.new(|_| desktop);
        let subscriptions = [cx.on_window_closed(|_, _| {}), cx.on_app_quit(|_| async {})];
        let native = Native::new(cx);

        stand_in::install();
        cx.set_global(Recorder::default());
        cx.set_global(Shell {
            desktop: entity.clone(),
            native,
            window: MainWindow::Closed,
            is_awaited: false,
            whereabouts: Whereabouts::default(),
            standing: Standing::InFront,
            arrival: async_channel::bounded(1).1,
            display_watch: None,
            slip: SlipWindow::default(),
            tray: None,
            ticking: false,
            is_recording: false,
            is_shielded: false,
            filmed: None,
            selection: None,
            afterglow: Afterglow::default(),
            renderer: None,
            requests: async_channel::unbounded().1,
            failure: StartupError::default(),
            reporter: Reporter::default(),
            _subscriptions: subscriptions,
        });

        Self {
            entity,
            jobs,
            _events: events,
            directory,
        }
    }

    /// Behave as if the command line said `--require-proxy`.
    pub(crate) fn force_proxy(&self, cx: &mut App) {
        self.entity.update(cx, |desktop, cx| {
            desktop.require_proxy = true;
            cx.notify();
        });
    }

    /// Behave as if the window of this profile was never closed before.
    pub(crate) fn forget_tray(&self) {
        forget_tray(self.directory.path());
    }

    /// Behave as if the profile uploads every capture to this host, which is no longer offered.
    pub(crate) fn retire_host(&self, closed: UploaderKind, cx: &mut App) {
        self.entity.update(cx, |desktop, cx| {
            let revision = desktop.state.settings.revision.wrapping_add(1);

            // An older version has saved both together. This one refuses to.
            desktop.config.uploader_kind = closed;
            desktop.config.behavior.auto_upload_captures = true;
            desktop.state.settings = settings_state(&desktop.config, revision);
            cx.notify();
        });
    }

    /// An existing file with this name, as a capture would have left it.
    pub(crate) fn file(&self, name: &str) -> PathBuf {
        let path = self.directory.path().join(name);

        std::fs::write(&path, b"not a picture").unwrap();

        path
    }

    /// The same in the folder where new captures go.
    pub(crate) fn capture(&self, name: &str) -> PathBuf {
        std::fs::create_dir_all(self.directory.path().join("captures")).unwrap();

        self.file(&format!("captures/{name}"))
    }

    /// Put records into the archive. The controller lists them after its next request.
    pub(crate) fn archive(&self, records: &[HistoryEntry]) -> Vec<i64> {
        let storage = PlatformStorage::open_in(self.directory.path()).unwrap();

        records
            .iter()
            .map(|record| storage.insert_history(record).unwrap())
            .collect()
    }

    /// Remove a record without a question, as another program can do it.
    pub(crate) fn take_from_archive(&self, id: i64) {
        let storage = PlatformStorage::open_in(self.directory.path()).unwrap();

        storage.remove_history(id).unwrap();
    }

    /// Write a link into a record, as the worker does when an upload has arrived.
    pub(crate) fn publish(&self, id: i64, link: &str) {
        let storage = PlatformStorage::open_in(self.directory.path()).unwrap();
        let original = storage.history_entry(id).unwrap().unwrap();
        let mut uploaded = HistoryEntry {
            link: link.to_owned(),
            uploaded_at: original.created_at,
            ..original.clone()
        };

        storage
            .complete_history_upload(&original, &mut uploaded)
            .unwrap();
    }

    /// Let the worker answer what was asked of the history. No clock of a test does that.
    pub(crate) fn answer_history(&self, cx: &mut App) {
        let desktop = self.entity.clone();

        desktop.update(cx, |desktop, cx| {
            desktop.wait_for_history();
            cx.notify();
        });
    }
}

/// A controller without a window, for tests that only read what it says.
pub(crate) struct LoneDesktop(Fixture);

impl LoneDesktop {
    /// The same user as in [`TestDesktop`], looking at the main window.
    pub(crate) fn new() -> Self {
        let mut fixture = Fixture::new();

        fixture.desktop.window_shown();

        Self(fixture)
    }

    pub(crate) const fn desktop(&mut self) -> &mut Desktop {
        &mut self.0.desktop
    }

    /// A region was chosen, and the worker still has to write its file.
    pub(crate) fn choose_region(&mut self, picture: Picture) {
        choose_region(&mut self.0.desktop, picture);
    }

    /// The worker has written the file of the region, and sends nothing.
    pub(crate) fn save_region(&mut self) {
        let entry = self.region();

        self.0.finish_job(processed(entry));
    }

    /// The worker has written the file of the region, and begins to send it.
    pub(crate) fn send_region(&mut self) {
        let entry = self.region();

        self.0.begin_sending("region.png", Some(entry));
    }

    /// The host has answered with a link for the region.
    pub(crate) fn publish_region(&mut self) {
        let link = "https://files.example/region.png".to_owned();
        let entry = self.region();

        self.0.finish_job(processed(HistoryEntry { link, ..entry }));
    }

    /// The decoder has read the file of the region.
    pub(crate) fn read_region(&mut self) {
        self.0.wait_for_preview();
    }

    /// Write the file of the region. Nobody has read it yet.
    fn region(&self) -> HistoryEntry {
        let path = self.0.directory.path().join("region.png");

        std::fs::write(&path, png(32, 24, [82, 224, 191, 255])).unwrap();

        HistoryEntry::local("region.png".to_owned(), 1, &path)
    }
}

/// A region was chosen, and the worker still has to write its file.
pub(crate) fn choose_region(desktop: &mut Desktop, picture: Picture) {
    desktop.expect_landing(Cut {
        picture,
        origin: None,
    });
    desktop.state.work = Work::Saving;
}

/// The worker has finished with a capture. Its file is where nobody can find it.
pub(crate) fn finish_capture(desktop: &mut Desktop, copied: Option<Copied>, link: &str) {
    finish(desktop, link, |capture| capture.copied = copied);
}

/// The worker has finished with a capture that is in the archive already.
pub(crate) fn finish_record(desktop: &mut Desktop, entry: HistoryEntry, copied: Option<Copied>) {
    let mut capture = processed(entry);

    capture.copied = copied;
    deliver(desktop, capture);
}

/// Let the worker finish a capture whose upload was canceled.
pub(crate) fn finish_canceled_upload(desktop: &mut Desktop) {
    finish(desktop, "", |capture| {
        capture.upload_failure = Some(Failure::new(
            FailureStage::UploadCancelled,
            "upload canceled",
        ));
    });
}

/// Let the worker finish a capture, with whatever has gone wrong on the way.
pub(crate) fn finish(desktop: &mut Desktop, link: &str, change: impl FnOnce(&mut ProcessedUpload)) {
    let entry = HistoryEntry {
        link: link.to_owned(),
        ..HistoryEntry::local("region.png".to_owned(), 3, "no-folder/region.png".as_ref())
    };
    let mut capture = processed(entry);

    change(&mut capture);
    deliver(desktop, capture);
}

fn deliver(desktop: &mut Desktop, capture: ProcessedUpload) {
    desktop.state.work = Work::Saving;
    desktop.handle(
        DesktopEvent::Job(JobResult::Success(Box::new(capture))),
        Instant::now(),
    );
}

/// Names of the effects since the last call, for example `CaptureScreen`.
pub(crate) fn take_effects(cx: &App) -> Vec<String> {
    std::mem::take(&mut *cx.global::<Recorder>().0.borrow_mut())
}

/// Returns whether the effects were recorded and must not be performed.
pub(super) fn record(effects: &[Effect], cx: &App) -> bool {
    let Some(recorder) = cx.try_global::<Recorder>() else {
        return false;
    };

    recorder.0.borrow_mut().extend(effects.iter().map(|effect| {
        let description = format!("{effect:?}");

        description
            .split(|letter: char| !letter.is_alphanumeric())
            .next()
            .unwrap_or_default()
            .to_owned()
    }));

    true
}
