//! A controller with a throw-away profile and nobody behind its channels.

use std::{
    io::{Cursor, Read as _, Write as _},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use gpui_kit::RenderImage;
use image::{ImageFormat, Rgba, RgbaImage};
use sharer::{
    capture::{CapturedScreen, NormalizedRegion, RegionPixels},
    config::{AppConfig, CaptureNamingConfig, ShortcutConfig},
    history::{HistoryEntry, HistoryFilter},
    storage::{PlatformStorage, Storage as _},
    upload::{UploadCancellation, UploadPayload, UploadTarget, UploaderKind},
};
use tempfile::TempDir;

use crate::{
    app::{
        desktop::{Desktop, DesktopEvent, Effect, Resources},
        disk::Found,
        job::{
            FailureStage, Job, JobResult, JobSource, ProcessedUpload, UploadOptions, UploadProgress,
        },
        landing::Cut,
        region::{CutOut, RegionRequest},
        slip::KNOWS_TRAY,
        state::{Abilities, Failure, JobFile, SelectionPurpose},
    },
    hotkeys::Hotkeys,
    ui::picture::render_image,
};

/// What the worker says about an upload that the history could not keep.
pub(in crate::app) const UNSAVED: &str = "History entry could not be saved: the disk is full";

/// Every global shortcut switched off.
pub(in crate::app) const fn no_shortcuts() -> ShortcutConfig {
    ShortcutConfig {
        region: String::new(),
        recording: String::new(),
        screen: String::new(),
        clipboard: String::new(),
    }
}

/// Delete a file behind the back of the app, and wait until nobody finds it any more.
///
/// Windows can keep a file until its last reader has closed it, and a decoder may be one.
pub(crate) fn take_away(path: impl AsRef<Path>) {
    let path = path.as_ref();
    let deadline = Instant::now() + Duration::from_secs(10);

    std::fs::remove_file(path).unwrap();

    while path.exists() {
        assert!(Instant::now() < deadline, "the file is still there");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Move a folder with captures behind the back of the app.
///
/// Windows refuses that as long as somebody reads a file in it, as a decoder may.
pub(crate) fn move_folder(from: &Path, to: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);

    while let Err(error) = std::fs::rename(from, to) {
        assert!(
            Instant::now() < deadline,
            "could not move the folder: {error}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// Let another program change a record: it does not know any longer where its file was.
pub(crate) fn change_record(directory: &Path, id: i64) {
    rusqlite::Connection::open(directory.join("sharer.sqlite3"))
        .unwrap()
        .execute(
            "UPDATE upload_history SET local_path = '' WHERE id = ?1",
            [id],
        )
        .unwrap();
}

/// The window of this profile was never closed before.
pub(in crate::app) fn forget_tray(directory: &Path) {
    rusqlite::Connection::open(directory.join("sharer.sqlite3"))
        .unwrap()
        .execute("DELETE FROM settings WHERE key = ?1", [KNOWS_TRAY])
        .unwrap();
}

/// The controller, and the far ends of everything it talks to.
pub(in crate::app) struct Fixture {
    pub desktop: Desktop,
    /// Jobs that the capture worker would have received.
    pub jobs: mpsc::Receiver<Job>,
    /// Kept open, so that background work started by the controller can report.
    pub events: async_channel::Receiver<DesktopEvent>,
    pub directory: TempDir,
}

impl Fixture {
    /// A user who finished the setup, saves captures, and uploads nothing.
    pub(in crate::app) fn new() -> Self {
        Self::with_config(|_| {})
    }

    /// Like [`Self::new`], with a changed configuration.
    pub(in crate::app) fn with_config(change: impl FnOnce(&mut AppConfig)) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();

        config.behavior.onboarding_complete = true;
        config.behavior.save_captures = true;
        config.behavior.auto_upload_captures = false;
        config.behavior.completion_sound = false;
        config.capture_directory = directory.path().join("captures").display().to_string();
        change(&mut config);
        let fixture = Self::in_directory(directory, config, false);

        // Everything but the very first time that the window is closed.
        fixture.open_storage().write(KNOWS_TRAY, b"yes").unwrap();

        fixture
    }

    /// Start from an exact configuration, optionally with a proxy forced by the command line.
    pub(in crate::app) fn in_directory(
        directory: TempDir,
        config: AppConfig,
        require_proxy: bool,
    ) -> Self {
        let storage = PlatformStorage::open_in(directory.path()).unwrap();

        config.save(&storage).unwrap();
        let (jobs, job_rx) = mpsc::channel();
        let (events, event_rx) = async_channel::unbounded();
        let mut desktop = Desktop::new(Resources {
            config,
            storage,
            // Real ones would be taken away from whoever works on this computer.
            hotkeys: Hotkeys::register(&no_shortcuts()),
            abilities: Abilities::default(),
            jobs,
            worker_end: mpsc::channel().1,
            events,
            cancellation: Arc::new(UploadCancellation::new()),
            progress: Arc::new(UploadProgress::new()),
            require_proxy,
        })
        .unwrap();

        // No test may start a program on the computer that runs it.
        desktop.opener = |_| Err(std::io::ErrorKind::Unsupported.into());
        desktop.screen_access = || true;
        // A busy computer has slow disks, and that is no reason to go on without them.
        desktop.patience = Duration::from_secs(10);
        desktop.release_check = |_, _| Ok(());

        Self {
            desktop,
            jobs: job_rx,
            events: event_rx,
            directory,
        }
    }

    /// What a new process would load from the database.
    pub(in crate::app) fn saved_config(&self) -> AppConfig {
        AppConfig::load(&self.open_storage()).unwrap()
    }

    /// A second connection to the same database.
    pub(in crate::app) fn open_storage(&self) -> PlatformStorage {
        PlatformStorage::open_in(self.directory.path()).unwrap()
    }

    /// From now on no setting can be saved.
    pub(in crate::app) fn break_settings_table(&self) {
        rusqlite::Connection::open(self.directory.path().join("sharer.sqlite3"))
            .unwrap()
            .execute_batch("ALTER TABLE settings RENAME TO kept_settings")
            .unwrap();
    }

    /// Names of the queued effects, in order. Clears the queue.
    pub(in crate::app) fn effects(&mut self) -> Vec<Effect> {
        self.desktop.take_effects()
    }

    /// The worker reports a result.
    pub(in crate::app) fn finish_job(&mut self, upload: ProcessedUpload) {
        self.receive(JobResult::Success(Box::new(upload)));
    }

    /// The worker reports that nothing came of the job.
    pub(in crate::app) fn fail_job(&mut self, stage: FailureStage, message: &str) {
        self.receive(JobResult::Error {
            failure: Failure::new(stage, message),
            payload: None,
        });
    }

    /// The worker is about to send this file. A new capture was saved before.
    pub(in crate::app) fn begin_sending(&mut self, name: &str, saved: Option<HistoryEntry>) {
        self.receive(JobResult::FileReady {
            file: JobFile {
                name: name.to_owned(),
                size_bytes: 1,
                ..JobFile::default()
            },
            saved: saved.map(Box::new),
        });
    }

    /// Upload what somebody has copied, up to the point where the worker sends it.
    pub(in crate::app) fn upload_clipboard(&mut self) {
        self.desktop.upload_clipboard();
        self.begin_sending("clipboard.png", None);
    }

    /// The worker has taken the last picture.
    pub(in crate::app) fn finish_capture(&mut self) {
        self.receive(JobResult::CaptureComplete {
            restore_window: false,
        });
    }

    /// The system has answered what became of the last thing it was asked to open.
    pub(in crate::app) fn wait_for_opening(&mut self) {
        let opened = self.events.recv_blocking().unwrap();

        assert!(matches!(opened, DesktopEvent::Opened(_)), "{opened:?}");
        self.desktop.handle(opened, Instant::now());
    }

    /// Every drive that still had something to say has answered.
    pub(in crate::app) fn wait_for_drives(&mut self) {
        while self.desktop.is_asking_a_drive() {
            self.desktop.tick(Instant::now());
            thread::yield_now();
        }
    }

    /// Let the real decoder finish the preview of the latest file.
    pub(in crate::app) fn wait_for_preview(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);

        while self.desktop.state.latest.preview.is_loading() {
            assert!(Instant::now() < deadline, "the preview was never finished");
            thread::sleep(Duration::from_millis(5));
            self.desktop.tick(Instant::now());
        }
    }

    /// The user chooses this part of a frozen display, and the overlays are gone.
    pub(in crate::app) fn choose(
        &mut self,
        request: &RegionRequest,
        mut screen: CapturedScreen,
        region: [f32; 4],
    ) {
        let region = NormalizedRegion::new(region);
        let light = screen.take_light();
        let shown = render_image(screen.take_preview());
        let is_recording = request.purpose == SelectionPurpose::Recording;
        let part = screen.part(region).unwrap();
        let shown = shown.as_bytes(0).unwrap();
        let pixels = RegionPixels::cut(part, shown, light, request.color_mode).unwrap();
        let place = screen.desktop_region(region).unwrap();
        let landing = (is_recording || request.restore_window)
            .then(|| Cut::new(pixels.picture(), place, Some((0, 0))));
        let cut_out = Ok(CutOut { pixels, landing });
        let choice = request
            .choose(&screen, region, "capture", Some(cut_out))
            .unwrap();

        self.desktop.region_chosen(request, choice, Instant::now());
    }

    fn receive(&mut self, result: JobResult) {
        self.desktop
            .handle(DesktopEvent::Job(result), Instant::now());
    }
}

/// What the worker reports about `entry` when nothing went wrong.
pub(in crate::app) fn processed(entry: HistoryEntry) -> ProcessedUpload {
    ProcessedUpload {
        was_unwanted: false,
        was_rescued: false,
        local_copy: (!entry.local_path.is_empty()).then(|| PathBuf::from(&entry.local_path)),
        lost_copy: None,
        entry,
        history_warning: None,
        clipboard_warning: None,
        copied: None,
        capture_warnings: Vec::new(),
        refused_folder: None,
        upload_failure: None,
        undecided: None,
        unsaved: None,
        original: None,
    }
}

/// What an upload of the latest result would send.
pub(in crate::app) fn upload_source_of_latest(desktop: &Desktop) -> anyhow::Result<JobSource> {
    let path = Path::new(&desktop.state.latest.receipt.local_path);

    desktop.latest_upload_source(path, Found::at(path))
}

/// How many entries the history has.
pub(in crate::app) fn entry_count(storage: &PlatformStorage) -> u64 {
    storage.history_counts("").unwrap().of(HistoryFilter::All)
}

/// The picture on the capture page, as large as it was kept.
pub(in crate::app) fn thumbnail(desktop: &Desktop) -> &Arc<RenderImage> {
    let preview = &desktop.state.latest.preview;

    preview
        .picture()
        .unwrap_or_else(|| panic!("expected a picture, found {preview:?}"))
        .for_width(f32::MAX)
}

/// A picture file in a single color.
pub(in crate::app) fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());

    RgbaImage::from_pixel(width, height, Rgba(color))
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// Upload to a server of the test without a proxy.
pub(in crate::app) fn custom_upload(endpoint: String) -> UploadOptions {
    UploadOptions {
        uploader: UploadTarget {
            kind: UploaderKind::Custom,
            custom_url: endpoint,
            ..UploadTarget::default()
        },
        lifetime_seconds: 60,
        require_tor: false,
        copy_link: false,
        naming: CaptureNamingConfig {
            send_window_title: true,
            ..CaptureNamingConfig::default()
        },
    }
}

/// A finished picture that only has to be saved and uploaded.
pub(in crate::app) fn prepared_capture(
    directory: &Path,
    upload: UploadOptions,
    cancellation: Arc<UploadCancellation>,
) -> Job {
    Job {
        source: JobSource::Prepared {
            payload: UploadPayload::from_bytes(
                vec![1, 2, 3],
                "capture.png".to_owned(),
                "image/png".to_owned(),
            ),
            warning: None,
            save_directory: Some(directory.to_owned()),
            is_unanswered: false,
        },
        upload: Some(upload),
        shown: None,
        remove_exif: false,
        copy_image: false,
        cancellation,
    }
}

/// Upload a file that is already listed in the history.
pub(in crate::app) fn history_upload_job(
    original: HistoryEntry,
    endpoint: String,
    cancellation: Arc<UploadCancellation>,
) -> Job {
    Job {
        source: JobSource::History(original),
        upload: Some(custom_upload(endpoint)),
        shown: None,
        remove_exif: false,
        copy_image: false,
        cancellation,
    }
}

/// Answer one upload and return the complete request.
pub(in crate::app) fn fake_upload_server(
    status: &str,
    body: &str,
) -> (String, thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();

        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut chunk = [0_u8; 4096];

        loop {
            let count = stream.read(&mut chunk).unwrap();

            assert_ne!(count, 0, "upload ended before its complete request body");
            request.extend_from_slice(&chunk[..count]);
            let Some(header_end) = request.windows(4).position(|part| part == b"\r\n\r\n") else {
                continue;
            };
            let headers = std::str::from_utf8(&request[..header_end]).unwrap();
            let length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;

                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .expect("upload must declare its content length");

            if request.len() >= header_end + 4 + length {
                break;
            }
        }

        stream.write_all(response.as_bytes()).unwrap();
        request
    });

    (format!("http://{address}/upload"), server)
}

pub(in crate::app) fn local_history_capture(
    directory: &Path,
    storage: &PlatformStorage,
) -> HistoryEntry {
    local_history_file(directory, storage, "capture.png", &[1, 2, 3])
}

/// Write a file into a new capture directory and list it in the history.
pub(in crate::app) fn local_history_file(
    directory: &Path,
    storage: &PlatformStorage,
    filename: &str,
    bytes: &[u8],
) -> HistoryEntry {
    let captures = directory.join("captures");

    std::fs::create_dir(&captures).unwrap();
    let path = captures.join(filename);

    std::fs::write(&path, bytes).unwrap();
    let mut entry = HistoryEntry::local(
        filename.to_owned(),
        u64::try_from(bytes.len()).unwrap(),
        &path,
    );

    entry.created_at = 123;
    entry.id = storage.insert_history(&entry).unwrap();
    entry
}
