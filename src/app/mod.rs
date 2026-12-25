//! Desktop application: startup, and the modules that carry out what the interface asks for.
//!
//! [`desktop::Desktop`] decides, [`shell`] performs the platform work, and [`crate::ui`]
//! draws the state. Nothing in here knows what a button looks like.

pub(crate) mod artifact;
#[cfg(test)]
mod artifact_tests;
pub(crate) mod capture;
pub(crate) mod command_line;
pub(crate) mod commands;
mod confirmation;
mod copying;
pub(crate) mod desktop;
mod destination;
mod dialogs;
mod disk;
pub(crate) mod excerpt;
mod fault;
mod ffmpeg_setup;
mod held;
pub(crate) mod history;
pub(crate) mod job;
pub(crate) mod landing;
pub(crate) mod launch;
#[cfg(target_os = "macos")]
mod menu;
pub(crate) mod native;
mod onboarding;
pub(crate) mod picture_file;
pub(crate) mod placement;
mod preferences;
mod preview;
mod quitting;
pub(crate) mod region;
mod rescue;
pub(crate) mod result;
pub(crate) mod settings;
pub(crate) mod shell;
pub(crate) mod shortcut_recorder;
#[cfg(target_os = "linux")]
mod signals;
pub(crate) mod slip;
pub(crate) mod state;
#[cfg(test)]
pub(crate) mod tests;
mod thumbnails;
pub(crate) mod told;
mod tray_host;
mod updates;

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
};

use anyhow::{Context as _, Result};
use gpui_kit::App;
use sharer::{config::AppConfig, storage::PlatformStorage, upload::UploadCancellation};

use self::{
    desktop::{Desktop, DesktopEvent, Resources},
    job::UploadProgress,
    rescue::Profile,
};
use crate::{
    autostart::LoginEntry,
    cli::DesktopOptions,
    hotkeys::{self, Hotkeys},
    keep::refuges,
    recording::draft,
    single_instance::{self, Acquire, RepeatLaunch, Request},
};

/// The bundle identifier in `assets/macos/Info.plist`. Windows groups the windows by it.
const APP_IDENTIFIER: &str = "re.sharer";

/// The first fatal error, reported once the event loop has ended.
type StartupError = Rc<RefCell<Option<anyhow::Error>>>;

/// Run the desktop application until the user quits it.
///
/// An error that ends it has been explained on the screen, if there was a way to do that.
pub(crate) fn run(options: DesktopOptions) -> Result<()> {
    run_until_quit(options).inspect_err(rescue::explain)
}

fn run_until_quit(options: DesktopOptions) -> Result<()> {
    let config_dir = sharer::storage::config_directory()?;
    // On Linux this removes variables from the environment, which is only sound before the
    // first thread has started.
    let application = native::application(options.renderer)?;
    let repeat_launch = if options.require_tor {
        RepeatLaunch::RequireProxy
    } else {
        options
            .task
            .map(Request::Start)
            .or_else(|| options.show_on_start.then_some(Request::Show))
            .map_or(RepeatLaunch::KeepHidden, RepeatLaunch::Ask)
    };
    let (_instance_guard, requests) = match single_instance::acquire(&config_dir, repeat_launch)? {
        Acquire::Primary { guard, requests } => (guard, requests),
        Acquire::AlreadyRunning => return Ok(()),
    };
    let Some(Profile {
        storage,
        mut config,
    }) = rescue::open_profile(&config_dir, &mut native::show_message)?
    else {
        return Ok(());
    };

    settings::ensure_default_capture_directory(&mut config)?;

    let at_login = crate::autostart::login_entry();

    if let Ok(entry) = &at_login {
        config.behavior.start_at_login = *entry == LoginEntry::ThisCopy;
    }

    let other_copy_at_login = match at_login {
        Ok(LoginEntry::OtherCopy(program)) => Some(program),
        Ok(LoginEntry::Nothing | LoginEntry::ThisCopy) | Err(_) => None,
    };

    let (events, incoming) = async_channel::unbounded();
    let (jobs, job_rx) = mpsc::channel();
    let progress = Arc::new(UploadProgress::new());

    let worker_end = job::spawn_worker(
        job_rx,
        events.clone(),
        Arc::clone(&progress),
        refuges(&config_dir),
        options.require_tor,
    )?;

    // Nobody ran yet who could have done it.
    if let Some(task) = options.task {
        events.try_send(DesktopEvent::Started(task))?;
    }

    let left_behind = draft::recover(&draft::folder()?);

    if !left_behind.is_empty() {
        events.try_send(DesktopEvent::LeftBehind(left_behind))?;
    }

    let startup_error = StartupError::default();
    let failure = Rc::clone(&startup_error);

    application.on_reopen(shell::show_window);
    application.with_assets(crate::ui::Assets).run(move |cx| {
        let started = start(
            cx,
            Startup {
                config,
                storage,
                jobs,
                other_copy_at_login,
                worker_end,
                events,
                incoming,
                requests,
                progress,
                show_on_start: options.show_on_start,
                require_proxy: options.require_tor,
                renderer: options.renderer,
                failure: Rc::clone(&failure),
            },
        );

        if let Err(error) = started {
            shell::abort(cx, &failure, error);
        }
    });

    let error = startup_error.borrow_mut().take();

    error.map_or(Ok(()), Err)
}

/// Everything that was prepared before the event loop started.
struct Startup {
    config: AppConfig,
    storage: PlatformStorage,
    other_copy_at_login: Option<PathBuf>,
    jobs: mpsc::Sender<job::Job>,
    worker_end: job::WorkerEnd,
    events: async_channel::Sender<DesktopEvent>,
    incoming: async_channel::Receiver<DesktopEvent>,
    requests: async_channel::Receiver<Request>,
    progress: Arc<UploadProgress>,
    show_on_start: bool,
    require_proxy: bool,
    renderer: crate::cli::RendererPreference,
    failure: StartupError,
}

fn start(cx: &mut App, startup: Startup) -> Result<()> {
    let Startup {
        config,
        storage,
        other_copy_at_login,
        jobs,
        worker_end,
        events,
        incoming,
        requests,
        progress,
        show_on_start,
        require_proxy,
        renderer,
        failure,
    } = startup;

    // Windows wants to know this before the first window and the tray icon exist.
    cx.set_app_identity(APP_IDENTIFIER, "ShareR");
    crate::ui::init(cx);
    #[cfg(target_os = "linux")]
    native::watch_legibility(crate::ui::follow_system, cx);
    let presses = events.clone();

    hotkeys::forward_presses(move |id| {
        let _ = presses.try_send(DesktopEvent::Hotkey(id));
    });
    let abilities = native::abilities(cx);
    let hotkeys = if abilities.hears_shortcuts {
        Hotkeys::register(&config.shortcuts)
    } else {
        Hotkeys::none()
    };
    let mut desktop = Desktop::new(Resources {
        config,
        storage,
        hotkeys,
        abilities,
        jobs,
        worker_end,
        events: events.clone(),
        cancellation: Arc::new(UploadCancellation::new()),
        progress,
        require_proxy,
    })
    .context("failed to prepare the desktop application")?;

    desktop.state.other_copy_at_login = other_copy_at_login;

    #[cfg(target_os = "linux")]
    if native::can_retry_in_software(renderer) {
        desktop.pending.restart = desktop::Restart::Possible;
    }

    desktop.check_for_updates_at_start();

    shell::start(
        cx,
        shell::Launch {
            desktop,
            events,
            incoming,
            requests,
            show_on_start,
            renderer,
            failure,
        },
    );
    commands::install(cx);

    #[cfg(target_os = "linux")]
    signals::quit_on_request(cx)?;

    Ok(())
}
