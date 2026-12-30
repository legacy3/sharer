//! The desktop controller: one owner for configuration, jobs, and everything on screen.
//!
//! Methods change [`UiState`], and queue an [`Effect`] for work of the platform layer.
//! That keeps every decision testable without a display.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{Receiver, Sender},
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use gpui_kit::RenderImage;
use sharer::{
    capture::{DesktopLayout, DesktopRegion},
    config::{AppConfig, TrayClickAction},
    presentation::TRAY,
    storage::PlatformStorage,
    upload::{UploadCancellation, UploadPayload, UploadTarget},
};

use super::{
    capture::ScreenCapture,
    copying::Copying,
    disk::{self, Changed, Question},
    held::{CaptureUpload, HeldCapture, HeldRetry},
    history::HistoryController,
    job::{Job, JobResult, UploadProgress, WorkerEnd},
    launch::{self, Opened, Opener},
    picture_file::Picture,
    preview,
    quitting::Quitting,
    region::{RegionRequest, Withdrawal},
    settings,
    state::{
        Abilities, Failure, HistoryLoad, HistoryState, Latest, Notice, NoticeArea, Page,
        SettingsSection, ShortcutSlot, Status, Tone, UiState, UpdateState, Wait, Warning,
        WindowPresence, Work,
    },
    thumbnails::Thumbnailer,
    told::Teller,
    updates::{self, ReleaseCheck},
};
use crate::{
    cli::Task,
    hotkeys::Hotkeys,
    single_instance::Request,
    tray::{ClickState, TrayAction, TrayClick},
    update::UpdateCheck,
};

/// How long another program may write before a click fails.
///
/// The window does nothing else meanwhile, and the user can click once more.
pub(super) const LOCK_WAIT: Duration = Duration::from_millis(200);

/// Something that happened outside the interface.
#[derive(Debug)]
pub(crate) enum DesktopEvent {
    /// A registered global shortcut was pressed.
    Hotkey(u32),
    /// An item of the tray menu was chosen.
    TrayMenu(TrayAction),
    /// The tray icon itself was clicked.
    TrayClick(TrayClick),
    /// What has become of the tray icon.
    Tray(TrayIcon),
    /// `ShareR` was started with something to do.
    Started(Task),
    /// `ShareR` was started once more.
    Asked(Request),
    /// These recordings were finished, but the last session has ended before they were saved.
    LeftBehind(Vec<UploadPayload>),
    Job(JobResult),
    Update(UpdateCheck),
    /// The system has opened something, or could not.
    Opened(Opened),
    Encoder(super::ffmpeg_setup::EncoderEvent),
}

/// Work for the platform layer, performed after the controller has finished its decision.
#[derive(Debug)]
pub(crate) enum Effect {
    /// Open the main window, or bring it to the front. The user has just asked for it.
    ShowWindow,
    /// Open it for news that nobody has asked for. It may have to wait behind other programs.
    OfferWindow,
    /// Bring back the window that a capture had hidden.
    RestoreWindow,
    /// The same, unless the window would cover the region that is being recorded.
    ///
    /// It takes no focus, because the user is about to show something else.
    StandBeside(DesktopRegion),
    /// Keep the window with its unsaved draft, but take it off the screen.
    HideWindow,
    /// Close the window and release everything it holds.
    CloseWindow,
    /// Tell on the desktop what the state has for it. See [`super::slip`].
    ShowSlip,
    CloseSlip,
    CaptureScreen(Box<ScreenCapture>),
    SelectRegion(Box<RegionRequest>),
    /// End the region selection without a region, whether its overlays are open yet or not.
    LeaveSelection,
    /// Find out where the displays and the windows of other programs are now.
    LookAtDesktop,
    /// Let the user choose a file for this host.
    PickUploadFile(Box<UploadTarget>),
    PickCaptureFolder(PathBuf),
    /// Tell that the window did not open, while the application goes on without it.
    Report(anyhow::Error),
    /// No window ever opened. Try another way to draw, or quit and tell why.
    Abort(anyhow::Error),
    Quit,
}

/// What has become of the icon that can bring back a window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TrayIcon {
    Ready,
    /// The icon exists, but this desktop has nothing that shows it.
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        expect(dead_code, reason = "every other system has a place for it")
    )]
    Unseen,
    /// There is none, for this reason.
    Failed(String),
}

/// Why the main window has to come, and what it lets go first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WindowReason {
    /// Somebody wants to see it, but it would be in the picture.
    Asked,
    /// Nothing else leads back to `ShareR`. Nobody has asked for it, so it spoils no recording.
    WayBack,
    /// It did not open. Another attempt to start may open it, but would cut off what is running.
    AnotherStart,
}

/// Whether another start of `ShareR` may open a window that this one cannot open.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Restart {
    /// It would draw in the same way, or there is nothing wrong with this one.
    #[default]
    Useless,
    /// It would draw in software. Only Linux has a driver for that.
    Possible,
    /// It is about to replace this program, and does the rest.
    Decided,
}

/// What waits for the end of the running work.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pending {
    pub quit: Option<Quitting>,
    /// The window comes as soon as it is not in the way.
    pub window: Option<WindowReason>,
    /// How long the recording took whose file is being written.
    pub recorded: Option<Duration>,
    /// The running job is another attempt with a held capture. The next one may follow.
    pub retries_held: Option<HeldRetry>,
    /// The recordings of the last session have not had their first attempt in this one.
    ///
    /// So it is with recordings that were put off because the user wanted to quit.
    pub left_behind: bool,
    /// The window goes away for the first time, and nobody has said yet what stays.
    pub introduction: bool,
    /// The dialog for a file to upload is open, and has not answered yet.
    pub file_dialog: bool,
    /// A shortcut in the setup captures this once a slow drive has answered.
    pub setup_capture: Option<TrayAction>,
    /// The number of the failure that the user has seen without the window.
    pub told_failure: Option<u64>,
    /// What a start of `ShareR` has asked for, as long as it has not happened.
    ///
    /// The next program does it if no window opens in this one.
    /// Nobody expects that of anything that was refused, declined, or given up.
    pub owed: Option<Task>,
    pub restart: Restart,
    /// No window opened, so the held captures are tried again. This is how many there were.
    pub saved_unseen: Option<usize>,
}

/// Long-lived resources handed to the controller at startup.
pub(crate) struct Resources {
    pub config: AppConfig,
    pub storage: PlatformStorage,
    pub hotkeys: Hotkeys,
    pub abilities: Abilities,
    pub jobs: Sender<Job>,
    pub worker_end: WorkerEnd,
    pub events: async_channel::Sender<DesktopEvent>,
    pub cancellation: Arc<UploadCancellation>,
    pub progress: Arc<UploadProgress>,
    /// The command line required a proxy for the whole session.
    pub require_proxy: bool,
}

/// Owner of the application state for the lifetime of the process.
pub(crate) struct Desktop {
    pub state: UiState,
    pub(super) config: AppConfig,
    pub(super) storage: PlatformStorage,
    pub(super) hotkeys: Option<Hotkeys>,
    pub(super) jobs: Sender<Job>,
    pub(super) worker_end: WorkerEnd,
    pub(super) events: async_channel::Sender<DesktopEvent>,
    pub(super) opener: Opener,
    /// Asks the system whether captures are allowed. Tests bring their own answer.
    pub(super) screen_access: fn() -> bool,
    pub(super) release_check: ReleaseCheck,
    pub(super) cancellation: Arc<UploadCancellation>,
    pub(super) progress: Arc<UploadProgress>,
    pub(super) recording_stop: Option<Sender<()>>,
    /// The captures behind [`UiState::held`], in the same order.
    pub(super) held: Vec<HeldCapture>,
    /// What is known about the upload of the capture that the running job is about.
    ///
    /// An attempt that only saves the capture still knows its host.
    pub(super) capture_upload: CaptureUpload,
    /// What had failed when held captures were saved without being asked.
    ///
    /// It is newer than they are, so it is told again after them.
    pub(super) interrupted: Option<Failure>,
    pub(super) copying: Option<Copying>,
    /// What still waits for a drive, the oldest first.
    pub(super) questions: Vec<Question>,
    /// The answer to the last look at the files on screen, unless it has come.
    pub(super) glance: Option<Receiver<Changed>>,
    /// How long the interface itself waits for a drive. Tests have more of it.
    pub(super) patience: Duration,
    /// Set as soon as a shortcut has ended the current region selection.
    pub(super) withdrawal: Option<Withdrawal>,
    pub(super) history: HistoryController,
    pub(super) previewer: preview::Previewer,
    pub(super) thumbnailer: Thumbnailer,
    pub(super) encoder_cancelled: Arc<AtomicBool>,
    pub(super) pending: Pending,
    pub(super) require_proxy: bool,
    /// The first news about the tray icon has not come yet.
    awaits_tray: bool,
    /// The window has opened at least once, so there is a way to draw it.
    has_opened: bool,
    clicks: ClickState,
    pub(super) effects: Vec<Effect>,
    /// Images that left the interface but may still occupy memory of the graphics card.
    retired: Vec<Arc<RenderImage>>,
    /// Tells every status, every notice, and every slip.
    pub(super) teller: Teller,
    /// Counts the regions that were chosen, see [`super::landing`].
    pub(super) landings: u64,
}

impl Desktop {
    pub(crate) fn new(resources: Resources) -> Result<Self> {
        let Resources {
            config,
            storage,
            hotkeys,
            abilities,
            jobs,
            worker_end,
            events,
            cancellation,
            progress,
            require_proxy,
        } = resources;

        // Only for this connection. The worker has its own, and waits longer to keep a link.
        storage.set_lock_wait_timeout(LOCK_WAIT)?;
        let history = HistoryController::new(&storage)?;
        let settings = settings::settings_state(&config, 0);
        let mut teller = Teller::default();
        let state = UiState {
            page: Page::default(),
            window: WindowPresence::Closed,
            status: teller.tell(Status::default()),
            notice: None,
            slip: None,
            refused_next: false,
            warnings: Vec::new(),
            work: Work::default(),
            job_file: None,
            latest: Latest::default(),
            held: Vec::new(),
            landing: None,
            history: HistoryState::default(),
            failed_uploads: BTreeMap::new(),
            wizard: settings::wizard_state(&config, false, 0),
            settings,
            encoder: None,
            confirmation: None,
            update: UpdateState::default(),
            update_requests: 0,
            tray_available: false,
            abilities,
            other_copy_at_login: None,
            layout: Arc::default(),
        };
        let mut desktop = Self {
            state,
            config,
            storage,
            hotkeys: Some(hotkeys),
            jobs,
            worker_end,
            events,
            opener: launch::default_program,
            screen_access: sharer::capture::has_screen_access,
            release_check: updates::ask_github,
            cancellation,
            progress,
            recording_stop: None,
            held: Vec::new(),
            capture_upload: CaptureUpload::default(),
            interrupted: None,
            copying: None,
            questions: Vec::new(),
            glance: None,
            patience: disk::PATIENCE,
            withdrawal: None,
            history,
            previewer: preview::Previewer::new(),
            thumbnailer: Thumbnailer::new(),
            encoder_cancelled: Arc::new(AtomicBool::new(false)),
            pending: Pending::default(),
            require_proxy,
            awaits_tray: true,
            has_opened: false,
            clicks: ClickState::default(),
            effects: Vec::new(),
            retired: Vec::new(),
            teller,
            landings: 0,
        };

        let status = desktop.initial_status();

        desktop.tell(status);
        desktop.show_shortcuts();

        Ok(desktop)
    }

    /// The configuration that captures and uploads use.
    pub(crate) const fn config(&self) -> &AppConfig {
        &self.config
    }

    /// The command line forces a proxy, whatever the saved preference says.
    pub(crate) const fn proxy_is_forced(&self) -> bool {
        self.require_proxy
    }

    pub(super) fn request(&mut self, effect: Effect) {
        // One failure can have more than one reason to bring up the window.
        let is_repeated = matches!(
            (self.effects.last(), &effect),
            (
                Some(Effect::ShowWindow | Effect::OfferWindow),
                Effect::OfferWindow
            ) | (Some(Effect::ShowWindow), Effect::ShowWindow)
        );

        if !is_repeated {
            self.effects.push(effect);
        }
    }

    /// Hand the queued platform work to the caller.
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        if self.is_window_due() {
            let reason = self.pending.window.take();

            self.request(if reason == Some(WindowReason::Asked) {
                Effect::ShowWindow
            } else {
                Effect::OfferWindow
            });
        }

        std::mem::take(&mut self.effects)
    }

    /// Hand over the images that nothing shows any more.
    pub(crate) fn take_retired_images(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    pub(super) fn retire(&mut self, pictures: impl IntoIterator<Item = Picture>) {
        // A closed window has already taken its copies with it.
        if self.shows_latest() {
            self.retired
                .extend(pictures.into_iter().flat_map(Picture::into_images));
        }
    }

    /// Describe what has just happened, even if the same has happened before.
    pub(crate) fn tell(&mut self, status: Status) {
        self.state.status = self.teller.tell(status);
    }

    /// Answer something that the user just did.
    pub(crate) fn notify(&mut self, area: NoticeArea, text: impl Into<String>, failed: bool) {
        self.answer(Notice {
            area,
            text: text.into(),
            failed,
            tone: if failed { Tone::Failure } else { Tone::Success },
            wait: None,
        });
    }

    /// The user came too early. Returns whether that is so.
    ///
    /// `instead` ends the sentence with what is possible right now, and can be empty.
    pub(crate) fn ask_to_wait(&mut self, area: NoticeArea, instead: &'static str) -> bool {
        let Some(reason) = self.state.work.refusal() else {
            return false;
        };

        self.answer(Notice {
            area,
            text: if instead.is_empty() {
                reason.to_owned()
            } else {
                format!("{reason}, {instead}")
            },
            failed: true,
            tone: Tone::Caution,
            wait: Some(Wait {
                reason,
                instead,
                is_for_drive: false,
            }),
        });

        true
    }

    pub(super) fn notify_result(&mut self, area: NoticeArea, result: Result<String>) {
        match result {
            Ok(text) => self.notify(area, text, false),
            Err(error) => self.notify(area, format!("{error:#}"), true),
        }
    }

    pub(crate) fn dismiss_notice(&mut self) {
        self.state.notice = None;
    }

    /// Tell about a restriction that stays for the whole session.
    pub(crate) fn warn(&mut self, warning: Warning) {
        self.state
            .status
            .amend(|status| status.append(&warning.to_string()));
        self.state.warnings.push(warning);
    }

    /// The oldest warning was read.
    pub(crate) fn dismiss_warning(&mut self) {
        if !self.state.warnings.is_empty() {
            self.state.warnings.remove(0);
        }
    }

    pub(crate) fn show_page(&mut self, page: Page) {
        if self.state.settings.recording.is_some() && page != Page::Settings {
            self.finish_shortcut_recording();
        }

        self.state.page = page;

        if page == Page::History {
            self.follow_thumbnails();
        }
    }

    /// Bring up the settings, from whatever the user is doing.
    pub(crate) fn open_settings(&mut self) {
        if self.is_picturing() {
            return;
        }

        if !self.config.behavior.onboarding_complete {
            self.state.wizard.visible = true;
        }

        // Whatever covers the page has to be answered first.
        if !self.state.wizard.visible && self.state.confirmation.is_none() {
            self.show_page(Page::Settings);
        }

        self.request(Effect::ShowWindow);
    }

    /// React to something that happened outside the interface.
    pub(crate) fn handle(&mut self, event: DesktopEvent, now: Instant) {
        // Whoever asks for something else no longer waits for what a start was about.
        // Another start that only asks for the window comes on top of it.
        if matches!(
            event,
            DesktopEvent::Hotkey(_) | DesktopEvent::TrayMenu(_) | DesktopEvent::TrayClick(_)
        ) {
            self.pending.owed = None;
        }

        match event {
            DesktopEvent::Hotkey(id) => {
                if let Some(slot) = self.hotkeys.as_ref().and_then(|keys| keys.action(id)) {
                    self.run(slot.into());
                }
            }

            DesktopEvent::TrayMenu(action) => self.run(action),

            DesktopEvent::TrayClick(click) => {
                let configured = self.config.behavior.tray_click_action;

                if let Some(action) = self.clicks.clicked(click, now, tray_action(configured)) {
                    self.run(action);
                }
            }

            DesktopEvent::Tray(icon) => self.tray_changed(icon),

            DesktopEvent::Started(task) | DesktopEvent::Asked(Request::Start(task)) => {
                // The next program takes the place of this one, and does it instead.
                let is_left_to_it = self.pending.restart == Restart::Decided;

                if is_left_to_it || self.take_on(task.into()) {
                    self.pending.owed = Some(task);
                }
            }

            DesktopEvent::Asked(Request::Show) => self.bring_up_window(),

            DesktopEvent::LeftBehind(recordings) => self.take_up(recordings),

            DesktopEvent::Job(result) => self.receive_job_result(result),

            DesktopEvent::Update(update) => self.receive_update(update),

            DesktopEvent::Opened(opened) => self.opened(opened),

            DesktopEvent::Encoder(event) => self.receive_encoder_event(event),
        }
    }

    /// Advance everything that is measured or decoded in the background.
    ///
    /// Returns whether the interface has something new to show.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let expired = self.clicks.take_expired(now);

        if let Some(action) = expired {
            self.run(action);
        }

        let progressed = self.update_upload_progress(now);
        let listed = self.hear_glance() | self.poll_history();
        let decoded = self.refresh_preview() | self.poll_thumbnails();
        let answered = self.poll_copying() | self.hear_drives();

        expired.is_some() || progressed || listed || decoded || answered
    }

    /// Whether [`Self::tick`] has to be called again soon.
    pub(crate) fn needs_tick(&self) -> bool {
        self.clicks.has_pending()
            || matches!(
                self.state.work,
                Work::ReadingClipboard | Work::Saving | Work::Encoding | Work::Uploading(_)
            )
            || self.is_glancing()
            || self.history_is_pending()
            || self.preview_is_pending()
            || self.thumbnails_are_pending()
            || self.expects_an_answer()
    }

    /// A window is about to open, and its first frame shows the newest records.
    pub(crate) fn window_is_coming(&mut self) {
        if let Err(error) = self.refresh_history() {
            self.clear_history(&error);
            self.warn(Warning::new("History unavailable", format!("{error:#}")));
        }
    }

    /// The window was created, or it was brought to the front. The user can read it.
    pub(crate) fn window_shown(&mut self) {
        self.window_arrived(WindowPresence::Shown);
        self.dismiss_slip();
    }

    /// The window is back where it was, behind the program that the user works with.
    pub(crate) fn window_put_back(&mut self) {
        self.window_arrived(WindowPresence::Behind);
    }

    /// The user has come back to the window.
    pub(crate) fn window_activated(&mut self) {
        if self.state.window.is_open() {
            self.state.window = WindowPresence::Shown;
            self.dismiss_slip();
        }

        self.retry_shortcuts();

        // Meanwhile windows were moved, or a display was connected.
        self.look_at_desktop();
        // A capture was cropped or painted over, and that is what an upload would send.
        self.glance_at_files();
    }

    /// A display came or went, or has another size now. Remote Desktop does that, for example.
    pub(crate) fn displays_changed(&mut self) {
        self.look_at_desktop();
    }

    /// The displays or the windows of other programs are somewhere else now.
    pub(crate) fn desktop_changed(&mut self, layout: DesktopLayout) {
        if *self.state.layout != layout {
            self.state.layout = Arc::new(layout);
        }
    }

    /// The pointer came to the Capture page.
    ///
    /// The page draws the display that a capture takes, which the pointer decides.
    pub(crate) fn pointer_came(&mut self) {
        let has_choice = self.state.layout.displays.len() > 1;

        if has_choice {
            self.look_at_desktop();
        }
    }

    /// The system tells whether an open window is minimized.
    pub(crate) fn window_minimized(&mut self, is_minimized: bool) {
        match (self.state.window, is_minimized) {
            (WindowPresence::Behind | WindowPresence::Shown, true) => {
                self.put_away(WindowPresence::Minimized);
            }

            (WindowPresence::Minimized, false) => {
                self.state.window = WindowPresence::Shown;
                self.dismiss_slip();
            }

            _ => {}
        }
    }

    /// The user works with another program, and looks at that one.
    pub(crate) fn window_left_behind(&mut self) {
        if self.state.window == WindowPresence::Shown {
            self.state.window = WindowPresence::Behind;
        }
    }

    /// The window could not be opened.
    ///
    /// With a tray icon captures still work, and the next click tries again.
    /// Without one nobody could ever reach the application.
    /// A window that has never opened will not do so later either.
    /// Held captures would end with the application, so it goes on until they are saved.
    pub(crate) fn window_failed(&mut self, error: anyhow::Error) {
        self.withdraw_encoder_offer();

        let has_icon = self.state.tray_available;
        let is_busy = self.state.work.is_busy();

        // It was read for the window that did not come.
        self.suspend_history();
        // Neither another start nor macOS lets this one get to `finish_before_the_end`.
        let _ = self.record_latest();

        if self.pending.restart == Restart::Possible {
            let nothing_is_lost = self.held.iter().all(HeldCapture::can_wait);

            // The next attempt does everything again that has not happened by now.
            if nothing_is_lost && (!is_busy || self.is_picturing()) {
                self.pending.restart = Restart::Decided;

                return self.request(Effect::Abort(error));
            }

            // Older captures are soon saved, so nobody has to read that the window comes later.
            let saves_older = self.pending.retries_held.is_some() || self.pending.left_behind;

            if is_busy && (!has_icon || saves_older) {
                self.pending.window = Some(WindowReason::AnotherStart);

                return;
            }
        }

        if is_busy && !has_icon {
            self.pending.quit = Some(Quitting::Anyway);
        }

        if !is_busy && self.save_held_unseen() {
            return;
        }

        let goes_on = is_busy || !self.held.is_empty() || (has_icon && self.has_opened);

        self.request(if goes_on {
            Effect::Report(error)
        } else {
            Effect::Abort(error)
        });
    }

    /// A capture or a preserved draft took the window off the screen.
    pub(crate) fn window_hidden(&mut self) {
        if self.state.window.is_open() {
            self.put_away(WindowPresence::Hidden);
        }

        self.introduce_tray();
    }

    /// A capture keeps a window away that was about to open. It comes back like a hidden one.
    pub(crate) const fn window_held_back(&mut self) {
        self.state.window = WindowPresence::Hidden;
    }

    /// The window is gone. Release what only it needed.
    pub(crate) fn window_closed(&mut self) {
        // Without the field that listens, nothing would ever register the shortcuts again.
        self.finish_shortcut_recording();
        self.put_away(WindowPresence::Closed);

        let was_asked = self.state.confirmation.take().is_some();
        let was_set_up = self.close_finished_encoder_setup();

        self.state.notice = None;
        self.state.page = Page::Capture;
        self.suspend_history();
        self.suspend_preview();
        self.reset_settings_draft();
        self.state.settings.section = SettingsSection::default();

        if !self.state.work.is_busy() {
            self.show_latest_outcome();
        }

        // They have waited for an answer, and nobody gives one any more.
        if was_asked || was_set_up {
            self.turn_to_left_behind();
        }

        self.introduce_tray();
    }

    /// Let the status describe the latest result again, not a later attempt.
    pub(super) fn show_latest_outcome(&mut self) {
        // Without a result the failure is all there is to show.
        if !self.state.latest.receipt.is_empty() {
            self.state.latest.ended = None;
            self.state.latest.unsent = None;
        }

        let status = if self.state.latest.outcome.is_empty() {
            self.initial_status()
        } else {
            self.state.latest.outcome.clone()
        };

        // Nothing has happened, so nobody hears about the old result again.
        self.state.status.recall(status);
        self.pending.told_failure = Some(self.state.status.serial());
    }

    /// Run an action from the tray, its menu, or a global shortcut.
    pub(crate) fn run(&mut self, action: TrayAction) {
        self.take_on(action);
    }

    /// Whether anything of `ShareR` on the screen would be in a picture.
    pub(super) const fn is_picturing(&self) -> bool {
        matches!(self.state.work, Work::Selecting(_) | Work::CapturingScreen)
    }

    /// Show the window, but never in the picture that is being taken.
    pub(super) fn bring_up_window(&mut self) {
        if self.is_picturing() {
            self.pending.window = Some(WindowReason::Asked);
        } else {
            self.request(Effect::ShowWindow);
        }
    }

    /// Whether a window that had to wait comes now.
    pub(super) fn is_window_due(&self) -> bool {
        // The recorder may still take a last frame while the file is finished.
        let is_filming = matches!(self.state.work, Work::Recording(_) | Work::Encoding);
        let is_clear = match self.pending.window {
            Some(WindowReason::Asked) => true,
            Some(WindowReason::WayBack) => self.is_unreachable() && !is_filming,
            Some(WindowReason::AnotherStart) => !self.state.work.is_busy(),
            None => false,
        };

        is_clear && !self.is_picturing()
    }

    pub(super) fn answer(&mut self, notice: Notice) {
        let failed = notice.failed;

        self.state.notice = Some(self.teller.tell(notice));

        // Nobody can read it while the window is away.
        if failed && self.state.window != WindowPresence::Shown {
            self.bring_up_window();
        }
    }

    /// The window has left the screen.
    fn put_away(&mut self, presence: WindowPresence) {
        self.state.window = presence;
        // By now the screen shows something else, which nobody wanted to capture.
        self.pending.setup_capture = None;
    }

    /// Begin an action, or refuse it. Returns whether it has begun.
    ///
    /// Nothing does later what was refused.
    fn take_on(&mut self, action: TrayAction) -> bool {
        match action {
            TrayAction::Quit => {
                self.quit_requested();

                return false;
            }

            TrayAction::Show => {
                self.bring_up_window();

                return false;
            }

            _ if self.is_picturing() => return self.withdraw_selection(action),

            _ => {}
        }

        if !self.config.behavior.onboarding_complete {
            self.state.wizard.visible = true;
        }

        let opens_folder =
            action == TrayAction::OpenCaptureFolder && self.config.behavior.onboarding_complete;

        if self.state.wizard.visible && !opens_folder {
            let has_begun = self.setup_gives_way_to(action);

            if !has_begun {
                self.request(Effect::ShowWindow);
            }

            return has_begun;
        }

        self.close_finished_encoder_setup();

        let stops_recording = action == TrayAction::Recording && self.state.work.is_recording();

        if action != TrayAction::OpenCaptureFolder && !stops_recording && !self.can_start_job() {
            self.refuse();

            return false;
        }

        match action {
            TrayAction::Region => self.capture_region(),

            TrayAction::Recording => self.toggle_recording(),

            TrayAction::Screenshot => self.capture_screen(),

            TrayAction::Clipboard => self.upload_clipboard(),

            // Nothing was decided yet, so the status can only show an older failure.
            TrayAction::ChooseFile => {
                self.choose_file();

                return true;
            }

            TrayAction::OpenCaptureFolder => {
                self.open_saved_capture_folder();

                return true;
            }

            TrayAction::Show | TrayAction::Quit => {}
        }

        self.reveal_hidden_failure();

        !stops_recording
    }

    /// Find out what the desktop looks like now, but never during a capture.
    fn look_at_desktop(&mut self) {
        if !self.is_picturing() {
            self.request(Effect::LookAtDesktop);
        }
    }

    fn window_arrived(&mut self, presence: WindowPresence) {
        let was_closed = self.state.window == WindowPresence::Closed;

        self.state.window = presence;
        self.has_opened = true;
        self.pending.restart = Restart::Useless;
        self.pending.saved_unseen = None;
        self.needs_no_way_back();

        if self.state.page != Page::Capture {
            self.receive_landing_elsewhere();
        }

        if was_closed && self.state.history.load == HistoryLoad::Idle {
            self.window_is_coming();
        }

        self.refresh_preview();
    }

    /// Something leads back to `ShareR` now, even if it does not stay for ever.
    fn needs_no_way_back(&mut self) {
        self.pending
            .window
            .take_if(|reason| *reason == WindowReason::WayBack);
    }

    /// Whether neither an icon in the tray nor the window leads to `ShareR`.
    fn is_unreachable(&self) -> bool {
        !self.state.tray_available && self.state.window == WindowPresence::Closed
    }

    /// The tray icon is there, or it is not.
    ///
    /// Its desktop may take it away later, and nothing opens then. Shortcuts go on working.
    /// Starting `ShareR` once more brings back the window.
    fn tray_changed(&mut self, icon: TrayIcon) {
        let is_start = std::mem::take(&mut self.awaits_tray);

        self.state.tray_available = icon == TrayIcon::Ready;

        // Without a tray icon a hidden application could never be reached again.
        // A capture brings back the window that it has hidden.
        let is_unreachable = is_start && self.is_unreachable();

        match icon {
            TrayIcon::Failed(reason) => {
                self.warn(Warning::new(
                    format!("ShareR has no icon in the {TRAY}"),
                    reason,
                ));
            }

            // Many desktops are like that, and the settings explain it.
            TrayIcon::Unseen if is_unreachable => self.warn(Warning::note(format!(
                "This desktop has no {TRAY}, so ShareR cannot run hidden. Closing the window \
                 quits ShareR."
            ))),

            TrayIcon::Ready | TrayIcon::Unseen => {}
        }

        // A shortcut may have started a recording by now, and the window would be in it.
        // An icon that comes meanwhile is a way back as well.
        if self.state.tray_available {
            self.needs_no_way_back();
        } else if is_unreachable {
            self.pending.window.get_or_insert(WindowReason::WayBack);
        }

        self.keep_recording_in_reach();
    }
}

impl std::fmt::Debug for Desktop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Desktop").finish_non_exhaustive()
    }
}

/// What a single click on the tray icon does.
const fn tray_action(configured: TrayClickAction) -> Option<TrayAction> {
    match configured {
        TrayClickAction::Region => Some(TrayAction::Region),
        TrayClickAction::Show => Some(TrayAction::Show),
        TrayClickAction::Screenshot => Some(TrayAction::Screenshot),
        TrayClickAction::Recording => Some(TrayAction::Recording),
        TrayClickAction::Clipboard => Some(TrayAction::Clipboard),
        TrayClickAction::None => None,
    }
}

impl From<Task> for TrayAction {
    fn from(task: Task) -> Self {
        match task {
            Task::Region => Self::Region,
            Task::Screen => Self::Screenshot,
            Task::Recording => Self::Recording,
            Task::Clipboard => Self::Clipboard,
        }
    }
}

impl From<ShortcutSlot> for TrayAction {
    fn from(slot: ShortcutSlot) -> Self {
        slot.task().into()
    }
}
