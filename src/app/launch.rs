//! Handing links, files, and folders to the program that the system has chosen for them.
//!
//! The system may need seconds for that, so the interface never waits for it.
//! The outcome arrives as [`DesktopEvent::Opened`].

#[cfg(target_os = "macos")]
use std::process::Command;
use std::{
    ffi::{OsStr, OsString},
    io::Result,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

use sharer::{
    presentation::by_system,
    upload::{UploaderKind, web_link},
};

use super::{
    desktop::{Desktop, DesktopEvent},
    history::LocalFileAction,
    state::{NoticeArea, Status, Tone, UpdateState},
};

/// A launcher that is busy for longer has found a program and stays with it.
///
/// Outside a desktop environment `xdg-open` ends together with the program.
const PATIENCE: Duration = Duration::from_secs(1);
/// After that an error is about how the program ended, and not about its start.
const DOUBT: Duration = Duration::from_secs(30);

const NO_APP: &str = by_system(
    "no app on this Mac can open it",
    "no app on this PC can open it",
);

/// Hands a target to its default program. Tests bring their own.
pub(super) type Opener = fn(&OsStr) -> Result<()>;

/// A page in the settings of the system.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SystemSettings {
    /// Where somebody allows `ShareR` to see the screen of a Mac.
    ScreenAccess,
    /// Where Windows can be told to leave the Print Screen key to others.
    PrintScreenKey,
}

impl SystemSettings {
    const fn address(self) -> &'static str {
        match self {
            Self::ScreenAccess => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }

            Self::PrintScreenKey => "ms-settings:easeofaccess-keyboard",
        }
    }

    const fn failure(self) -> &'static str {
        match self {
            Self::ScreenAccess => "Could not open System Settings. Open it from the Apple menu.",

            Self::PrintScreenKey => {
                "Could not open the settings of Windows. Open them from the Start menu."
            }
        }
    }
}

/// A public page about what a host has to be told.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HelpPage {
    /// What `ShareR` sends to an own server, and what it wants back.
    OwnServer,
    /// Where the key for a host is found.
    KeyOf(UploaderKind),
}

impl HelpPage {
    const OWN_SERVER: &str = concat!(
        env!("CARGO_PKG_REPOSITORY"),
        "/blob/main/docs/custom-uploaders.md"
    );
    const IMGUR_APPLICATIONS: &str = "https://imgur.com/account/settings/apps";
    const PIXELDRAIN_KEYS: &str = "https://pixeldrain.com/user/api_keys";
    const SUL_ACCOUNT: &str = "https://s-ul.eu/account";

    /// Hosts that need no key have no such page.
    pub(crate) const fn address(self) -> Option<&'static str> {
        match self {
            Self::OwnServer => Some(Self::OWN_SERVER),
            Self::KeyOf(UploaderKind::Imgur) => Some(Self::IMGUR_APPLICATIONS),
            Self::KeyOf(UploaderKind::Pixeldrain) => Some(Self::PIXELDRAIN_KEYS),
            Self::KeyOf(UploaderKind::Sul) => Some(Self::SUL_ACCOUNT),
            Self::KeyOf(_) => None,
        }
    }
}

/// What was handed to the system, for the answer.
///
/// A deletion link can be part of it, so it is never printed.
#[derive(Clone)]
pub(crate) enum Opening {
    Link {
        area: NoticeArea,
        link: String,
    },
    DeletionPage {
        area: NoticeArea,
        link: String,
    },
    File {
        area: NoticeArea,
        path: PathBuf,
        action: LocalFileAction,
    },
    /// Without a window on the screen a failure brings one up.
    Folder {
        from_tray: bool,
    },
    ReleasePage,
    HelpPage(&'static str),
    SystemSettings(SystemSettings),
}

/// The system has answered.
pub(crate) struct Opened {
    opening: Opening,
    succeeded: bool,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Opened")
            .field("succeeded", &self.succeeded)
            .finish_non_exhaustive()
    }
}

impl Desktop {
    /// Open a page in the browser.
    ///
    /// Older versions have stored whatever a host answered, so the address is checked again.
    /// The system would start a program just as well.
    pub(super) fn open_page(&mut self, link: &str, opening: Opening) {
        match web_link(link) {
            Ok(link) => self.open_outside(link, opening),

            Err(_) => self.opened(Opened {
                opening,
                succeeded: false,
            }),
        }
    }

    /// Open `target` with its default program.
    pub(super) fn open_outside(&mut self, target: impl Into<OsString>, opening: Opening) {
        let opener = self.opener;
        let target = target.into();

        self.launch(opening, move || opener(&target));
    }

    /// Open a page that explains what a host has to be told.
    pub(crate) fn open_help(&mut self, page: HelpPage) {
        if let Some(address) = page.address() {
            self.open_page(address, Opening::HelpPage(address));
        }
    }

    /// Bring up a page in the settings of the system.
    pub(crate) fn open_system_settings(&mut self, page: SystemSettings) {
        self.open_outside(page.address(), Opening::SystemSettings(page));
    }

    /// Show a file in the file manager of the system.
    pub(super) fn reveal_outside(&mut self, path: &Path, opening: Opening) {
        let opener = self.opener;
        let path = path.to_owned();

        self.launch(opening, move || reveal(&path, opener));
    }

    /// Tell how it went, next to the control that asked for it.
    pub(super) fn opened(&mut self, opened: Opened) {
        let Opened { opening, succeeded } = opened;

        match opening {
            Opening::Link { area, link } => self.notify(
                self.place_of(area, &link),
                if succeeded {
                    "Public link opened in your browser"
                } else {
                    // Without the error of the launcher, which can repeat the whole command.
                    "Could not open the link. Copy it and open it in your browser."
                },
                !succeeded,
            ),

            Opening::DeletionPage { area, link } => self.notify(
                self.place_of(area, &link),
                if succeeded {
                    "Deletion page opened in your browser"
                } else {
                    "Could not open the deletion page. Copy its link and open it in your browser."
                },
                !succeeded,
            ),

            Opening::File { area, path, action } => {
                let result = if succeeded {
                    Ok(action.success().to_owned())
                } else {
                    Err(anyhow::anyhow!(NO_APP).context(action.failure()))
                };

                self.answer_file_action(area, &path, result);
            }

            Opening::Folder { .. } | Opening::SystemSettings(_) | Opening::HelpPage(_)
                if succeeded => {}

            Opening::HelpPage(address) => self.notify(
                NoticeArea::Application,
                format!("Could not open the page. Visit {address} in your browser."),
                true,
            ),

            Opening::Folder { from_tray } => self.folder_not_opened(NO_APP.to_owned(), from_tray),

            Opening::SystemSettings(page) => {
                self.notify(NoticeArea::Application, page.failure(), true);
            }

            Opening::ReleasePage if succeeded => self.dismiss_notice(),

            Opening::ReleasePage => {
                if let UpdateState::Available { url, .. } = &self.state.update {
                    let text =
                        format!("Could not open the release page. Visit {url} in your browser.");

                    self.notify(NoticeArea::Application, text, true);
                }
            }
        }
    }

    pub(super) fn folder_not_opened(&mut self, reason: String, from_tray: bool) {
        self.notify(
            NoticeArea::Application,
            format!("Could not open the folder: {reason}"),
            true,
        );

        if !self.state.work.is_busy() {
            self.tell(Status::new(
                Tone::Failure,
                "Could not open the folder",
                reason,
            ));
        }

        // The answer of the system can take a while, and a capture may have begun meanwhile.
        if from_tray {
            self.bring_up_window();
        }
    }

    fn launch(&mut self, opening: Opening, start: impl FnOnce() -> Result<()> + Send + 'static) {
        let events = self.events.clone();
        let told = opening.clone();
        let outcome = begin(start);
        let follower = thread::Builder::new()
            .name("sharer-launched".to_owned())
            .spawn(move || {
                follow([PATIENCE, DOUBT], &outcome, |succeeded| {
                    let _ = events.try_send(DesktopEvent::Opened(Opened {
                        opening: told.clone(),
                        succeeded,
                    }));
                });
            });

        if follower.is_err() {
            self.opened(Opened {
                opening,
                succeeded: false,
            });
        }
    }

    /// The latest result can be another one by now. This answer is not about it.
    fn place_of(&self, area: NoticeArea, link: &str) -> NoticeArea {
        if area == NoticeArea::Latest && self.state.latest.receipt.link != link {
            NoticeArea::Application
        } else {
            area
        }
    }
}

/// Start in the background. The answer arrives as soon as it is known.
///
/// Nothing arrives if it could not even be tried.
fn begin(start: impl FnOnce() -> Result<()> + Send + 'static) -> mpsc::Receiver<bool> {
    let (done, outcome) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("sharer-launcher".to_owned())
        .spawn(move || done.send(start().is_ok()));

    outcome
}

/// Report how a start went, and wait for that as long as it can matter.
///
/// A launcher that is still busy after the first limit has succeeded for now.
/// It can take that back until the second one.
fn follow([patience, doubt]: [Duration; 2], outcome: &mpsc::Receiver<bool>, report: impl Fn(bool)) {
    match outcome.recv_timeout(patience) {
        Ok(succeeded) => report(succeeded),

        Err(mpsc::RecvTimeoutError::Disconnected) => report(false),

        Err(mpsc::RecvTimeoutError::Timeout) => {
            report(true);

            if outcome.recv_timeout(doubt) == Ok(false) {
                report(false);
            }
        }
    }
}

/// Let the system decide which program opens `target`.
pub(super) fn default_program(target: &OsStr) -> Result<()> {
    #[cfg(target_os = "linux")]
    return super::native::open_with_default_program(target);

    #[cfg(windows)]
    return open::that_detached(target);

    // The outcome is only known when the launcher has ended.
    #[cfg(target_os = "macos")]
    return open::that(target);
}

#[cfg(windows)]
fn reveal(path: &Path, opener: Opener) -> Result<()> {
    // Another file manager may stand in for the one of Windows, and select nothing.
    super::native::select_in_explorer(path).or_else(|_| open_folder_of(path, opener))
}

#[cfg(target_os = "macos")]
fn reveal(path: &Path, _: Opener) -> Result<()> {
    let status = Command::new("open").arg("-R").arg(path).status()?;

    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(status.to_string()))
    }
}

/// There is no common way to select the file as well.
#[cfg(all(unix, not(target_os = "macos")))]
fn reveal(path: &Path, opener: Opener) -> Result<()> {
    open_folder_of(path, opener)
}

#[cfg(not(target_os = "macos"))]
fn open_folder_of(path: &Path, opener: Opener) -> Result<()> {
    path.parent().map_or_else(
        || Err(std::io::Error::other("its folder is not known")),
        |folder| opener(folder.as_os_str()),
    )
}

#[cfg(test)]
mod tests {
    use std::io::Error;

    use super::*;
    use crate::app::{artifact::CaptureTarget, tests::support::Fixture};

    const LINK: &str = "https://files.example/a.png";

    fn limits(patience: u64, doubt: u64) -> [Duration; 2] {
        [
            Duration::from_millis(patience),
            Duration::from_millis(doubt),
        ]
    }

    /// Everything that is reported, in order, until nothing more can come.
    fn reports(
        limits: [Duration; 2],
        start: impl FnOnce() -> Result<()> + Send + 'static,
    ) -> Vec<bool> {
        let reports = std::cell::RefCell::new(Vec::new());

        follow(limits, &begin(start), |succeeded| {
            reports.borrow_mut().push(succeeded);
        });
        reports.into_inner()
    }

    fn refuse(_: &OsStr) -> Result<()> {
        Err(Error::other("xdg-open https://files.example/delete/secret"))
    }

    fn with_link(link: &str) -> Fixture {
        let mut fixture = Fixture::new();

        link.clone_into(&mut fixture.desktop.state.latest.receipt.link);
        "https://files.example/delete/secret"
            .clone_into(&mut fixture.desktop.state.latest.receipt.delete_url);
        fixture
    }

    #[test]
    fn a_launcher_that_stays_with_its_program_has_succeeded() {
        let (close, closed) = mpsc::channel::<()>();

        assert_eq!(
            reports(limits(1, 1), move || {
                let _ = closed.recv();

                Err(Error::other("closed"))
            }),
            [true]
        );
        drop(close);
    }

    #[test]
    fn a_failure_is_told_however_late_it_comes() {
        assert_eq!(
            reports(limits(1, 60_000), || {
                thread::sleep(Duration::from_millis(50));

                Err(Error::other("no program"))
            }),
            [true, false]
        );
        assert_eq!(reports(limits(60_000, 1), || Ok(())), [true]);
        assert_eq!(
            reports(limits(60_000, 1), || panic!("a launcher that breaks down")),
            [false]
        );
    }

    #[test]
    fn opening_a_link_does_not_hold_the_interface() {
        fn hesitate(target: &OsStr) -> Result<()> {
            assert_eq!(target, LINK);
            thread::sleep(Duration::from_millis(300));

            Err(Error::other("no program"))
        }

        let mut fixture = with_link(LINK);

        fixture.desktop.opener = hesitate;
        let started = std::time::Instant::now();

        fixture.desktop.open_link(CaptureTarget::Latest);
        assert!(started.elapsed() < Duration::from_millis(200));
        assert_eq!(fixture.desktop.state.notice, None, "nothing is known yet");
        fixture.wait_for_opening();
        let notice = fixture.desktop.state.notice.take().unwrap();

        assert_eq!(notice.area, NoticeArea::Latest);
        assert!(notice.failed);

        // Another result has taken its place while the system was looking for a browser.
        fixture.desktop.open_link(CaptureTarget::Latest);
        fixture.desktop.state.latest.receipt.link.clear();
        fixture.wait_for_opening();
        assert_eq!(
            fixture.desktop.state.notice.take().unwrap().area,
            NoticeArea::Application
        );
    }

    #[test]
    fn a_failure_is_told_without_the_command_of_the_launcher() {
        let mut fixture = with_link(LINK);

        fixture.desktop.opener = refuse;
        fixture.desktop.ask_deletion_page(CaptureTarget::Latest);
        fixture.desktop.answer_confirmation(true);
        fixture.wait_for_opening();
        let notice = fixture.desktop.state.notice.take().unwrap();

        assert!(notice.failed);
        assert!(!notice.text.contains("secret"), "{}", notice.text);
    }

    #[test]
    fn a_stored_address_that_is_no_link_never_reaches_the_system() {
        for address in ["file:///usr/bin/true", "/usr/bin/true", "calc.exe"] {
            let mut fixture = with_link(address);

            fixture.desktop.opener = |_| panic!("the system was asked");
            fixture.desktop.open_link(CaptureTarget::Latest);
            assert!(
                fixture.desktop.state.notice.take().unwrap().failed,
                "{address}"
            );
        }
    }

    #[test]
    fn a_page_of_the_system_settings_that_does_not_open_is_named() {
        for (page, name) in [
            (SystemSettings::ScreenAccess, "System Settings"),
            (SystemSettings::PrintScreenKey, "settings of Windows"),
        ] {
            let mut fixture = with_link(LINK);

            fixture.desktop.opener = |target| {
                assert!(target.to_str().unwrap().contains("settings"));
                Err(Error::other("no such page"))
            };
            fixture.desktop.open_system_settings(page);
            fixture.wait_for_opening();

            let notice = fixture.desktop.state.notice.take().unwrap();

            assert!(notice.failed);
            assert!(notice.text.contains(name), "{}", notice.text);
        }
    }
}
