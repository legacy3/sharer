//! Carries out what the controller decided: windows, dialogs, captures, and time.
//!
//! Every native call runs in a foreground task between two updates of the application.
//! Showing or hiding a window calls back into gpui, which must not be borrowed then.

mod afterglow;
mod filming;
#[cfg(all(test, feature = "driver"))]
pub(crate) mod testing;
// The other systems would ask the real desktop where the overlays belong.
#[cfg(all(test, feature = "driver", target_os = "linux"))]
mod tests;
mod whereabouts;

#[cfg(any(
    target_os = "macos",
    all(test, feature = "driver", target_os = "linux")
))]
use std::sync::mpsc;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use futures_util::future::{Either, select};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, BorrowAppContext as _, Entity, FutureExt as _,
    Global, Subscription, Task, Window, WindowId, WindowOptions,
};
use sharer::{
    capture::{DesktopLayout, ScreenInUse},
    upload::UploadTarget,
};

use self::{
    afterglow::{Afterglow, CAPTURE_HIDE_DELAY, CLOSE_ANIMATION, Fade, MENU_FADE, SLIP_FADE},
    filming::{Filmed, stand_beside},
    whereabouts::{Whereabouts, remember_place},
};
use super::{
    StartupError,
    capture::ScreenCapture,
    desktop::{Desktop, DesktopEvent, Effect},
    dialogs,
    fault::{FAULT, contained},
    landing::Cut,
    native::{HiddenWindow, Native, NativeWindow, Overlays, SlipFrame},
    region::{CutOut, DISPLAY_GONE, RegionChoice, RegionRequest, RegionSources},
    rescue::{self, Reporter},
    state::{SelectionPurpose, Warning, WindowPresence, Work},
    tray_host::TrayHost,
};
use crate::{
    cli::RendererPreference,
    single_instance::Request,
    ui::{
        self, MainView, SlipView, motion,
        selection::{self, Decision, Selection},
        veil,
    },
};

pub(crate) use self::whereabouts::window_moved;

/// How long a capture waits for a window to be drawn, or to be empty.
const FRAME_PATIENCE: Duration = Duration::from_millis(300);
/// How often progress and finished background work are collected while there is any.
const TICK: Duration = Duration::from_millis(30);
/// The first frame waits at most this long for a look at the desktop.
const HEAD_START: Duration = Duration::from_millis(120);
/// How long a capture waits for a window of `ShareR` that is about to open.
const ARRIVAL_PATIENCE: Duration = Duration::from_secs(1);
/// How often the shell looks whether the window manager has shown the main window.
const ARRIVAL_CHECK: Duration = Duration::from_millis(10);

/// What the shell needs to start.
pub(super) struct Launch {
    pub desktop: Desktop,
    pub events: async_channel::Sender<DesktopEvent>,
    pub incoming: async_channel::Receiver<DesktopEvent>,
    /// What other starts of `ShareR` ask for.
    pub requests: async_channel::Receiver<Request>,
    pub show_on_start: bool,
    pub renderer: RendererPreference,
    pub failure: StartupError,
}

/// Closes when a window that was about to appear is there, or could not come.
type Arrival = async_channel::Receiver<()>;

/// The main window as the platform sees it.
#[derive(Debug)]
enum MainWindow {
    Closed,
    /// Nobody can take it off the screen before it is there.
    Opening,
    Open(AnyWindowHandle),
    /// Nobody can see it, but it holds everything it had.
    Hidden(AnyWindowHandle, Hiding),
}

/// How the main window is kept from everybody's sight.
#[derive(Debug)]
enum Hiding {
    /// The system has taken it off the screen.
    Withdrawn(HiddenWindow),
    /// It is still where it was, and draws nothing.
    Veiled,
}

/// What the main window has to make room for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Absence {
    /// A picture, which is taken in a moment. Then the window comes back, or something covers it.
    Picture,
    /// A recording, which can take minutes.
    Recording,
    /// The user has put the window away.
    Farewell,
}

impl Absence {
    /// Whether an empty window may stay where it is, if the system cannot hide it.
    ///
    /// Whoever closes a window on Wayland cannot open the next one in the same place.
    /// Nobody misses the window behind another program, and that program keeps the keyboard.
    /// One in use would keep the keyboard, and in full screen many compositors draw black behind it.
    const fn may_leave_it_empty(self, standing: Standing, is_fullscreen: bool) -> bool {
        match (self, standing) {
            (Self::Farewell, _) | (Self::Recording, Standing::InFront) => false,
            (Self::Picture | Self::Recording, Standing::Behind) => true,
            (Self::Picture, Standing::InFront) => !is_fullscreen,
        }
    }
}

/// Where the main window stood among all others when it made room.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Standing {
    /// The user worked with it.
    InFront,
    /// The user worked with another program, which may have covered it.
    Behind,
}

/// The slip on the desktop as the platform sees it.
#[derive(Debug, Default)]
enum SlipWindow {
    #[default]
    Closed,
    Opening(Arrival),
    Open(AnyWindowHandle),
}

/// Platform side of the running application.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the timer, the recording, and the window have nothing to do with each other"
)]
struct Shell {
    desktop: Entity<Desktop>,
    native: Native,
    window: MainWindow,
    /// Somebody has asked for the window that is opening, so it comes to the front.
    is_awaited: bool,
    whereabouts: Whereabouts,
    /// The window goes back there.
    standing: Standing,
    /// Open while the main window was asked for and is not on the screen yet.
    arrival: Arrival,
    /// Set while a closed window waits for a display, because there is none.
    display_watch: Option<Subscription>,
    slip: SlipWindow,
    tray: Option<TrayHost>,
    ticking: bool,
    /// What the tray was told last.
    is_recording: bool,
    /// Whether the main window has to stay out of a recording.
    is_shielded: bool,
    /// The region that is being recorded, with the line around it.
    filmed: Option<Filmed>,
    /// The region selection whose overlays are open.
    selection: Option<Selection>,
    afterglow: Afterglow,
    /// Consumed by the first window, whose graphics device shows what is really in use.
    renderer: Option<RendererPreference>,
    /// What nobody has read yet of the requests of other starts.
    requests: async_channel::Receiver<Request>,
    failure: StartupError,
    reporter: Reporter,
    _subscriptions: [Subscription; 2],
}

impl Global for Shell {}

pub(super) fn start(cx: &mut App, launch: Launch) {
    let Launch {
        desktop,
        events,
        incoming,
        requests,
        show_on_start,
        renderer,
        failure,
    } = launch;
    let desktop = cx.new(|_| desktop);
    let native = Native::new(cx);
    let subscriptions = [
        cx.on_window_closed(window_vanished),
        cx.on_app_quit(|cx| {
            remember_place(cx);
            cx.update_global(|shell: &mut Shell, _| {
                // Another start of `ShareR` waits for the end of this one instead of asking it.
                shell.requests.close();
                shell.tray = None;
            });
            self::desktop(cx).update(cx, |desktop, _| desktop.finish_before_the_end());

            async {}
        }),
    ];

    cx.set_global(Shell {
        desktop,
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
        afterglow: Afterglow::under(cx.compositor_name()),
        renderer: Some(renderer),
        requests: requests.clone(),
        failure,
        reporter: Reporter::default(),
        _subscriptions: subscriptions,
    });
    forward(cx, incoming, |event| event);
    forward(cx, requests, DesktopEvent::Asked);

    if show_on_start {
        show_window(cx);
    } else {
        act(cx, Desktop::started_hidden);
    }

    let can_record = self::desktop(cx).read(cx).state.abilities.records;
    let tray = TrayHost::start(&events, can_record);

    cx.update_global(|shell: &mut Shell, _| shell.tray = Some(tray));
}

/// Hand every message to the controller for as long as somebody can send one.
fn forward<T>(
    cx: &App,
    messages: async_channel::Receiver<T>,
    event: impl Fn(T) -> DesktopEvent + 'static,
) where
    T: 'static,
{
    cx.spawn(async move |cx| {
        loop {
            let Ok(message) = messages.recv().await else {
                break;
            };

            cx.update(|cx| {
                let event = event(message);
                // Somebody calls from anywhere, or learns how something has ended.
                let wants_answer = matches!(
                    event,
                    DesktopEvent::Hotkey(_)
                        | DesktopEvent::TrayMenu(_)
                        | DesktopEvent::TrayClick(_)
                        | DesktopEvent::Started(_)
                        | DesktopEvent::Asked(Request::Start(_))
                        | DesktopEvent::Job(_)
                );

                // The menu is about to close, and so is the box that some icons are in.
                match event {
                    DesktopEvent::TrayMenu(_) => let_fade(MENU_FADE, cx),
                    DesktopEvent::TrayClick(_) => leave_an_afterglow(CAPTURE_HIDE_DELAY, cx),
                    _ => {}
                }

                note_minimized(cx);

                // Nothing tells who had the keyboard before a click on the tray took it.
                // An open window that nobody works with can lie behind others, and its news too.
                if wants_answer && !is_in_use(cx) {
                    act(cx, Desktop::window_left_behind);
                }

                act(cx, |desktop| desktop.handle(event, Instant::now()));
            });
        }
    })
    .detach();
}

/// No window has ever opened.
fn give_up(error: anyhow::Error, cx: &mut App) {
    #[cfg(target_os = "linux")]
    if desktop(cx).read(cx).pending.restart == super::desktop::Restart::Decided {
        let shell = cx.global_mut::<Shell>();
        let requests = shell.requests.clone();

        // Its icon would survive a program that replaces itself.
        shell.tray = None;
        // Whoever has no answer yet asks the next program. The others rely on this one.
        requests.close();
        let owed = desktop(cx).update(cx, |desktop, _| {
            for request in std::iter::from_fn(|| requests.try_recv().ok()) {
                desktop.handle(DesktopEvent::Asked(request), Instant::now());
            }

            desktop.pending.owed
        });

        super::native::retry_in_software(owed);
    }

    let failure = cx.global::<Shell>().failure.clone();

    abort(cx, &failure, error);
}

/// Stop before anything is shown, and leave the reason for [`super::run`].
pub(super) fn abort(cx: &App, failure: &StartupError, error: anyhow::Error) {
    if cfg!(target_os = "macos") {
        // AppKit ends the process without ever returning from the event loop.
        rescue::explain(&error);
        let _ = crate::write_error(&mut std::io::stderr().lock(), &error);

        std::process::exit(1);
    }

    failure.borrow_mut().get_or_insert(error);
    cx.quit();
}

/// Change the application state, show the result, and start the work it asks for.
pub(crate) fn act<R>(cx: &mut App, action: impl FnOnce(&mut Desktop) -> R) -> R {
    let desktop = cx.global::<Shell>().desktop.clone();
    let result = desktop.update(cx, |desktop, cx| {
        cx.notify();

        action(desktop)
    });

    carry_out(&desktop, cx);
    keep_ticking(cx);

    result
}

/// The controller, for a view that waits for one of its answers.
pub(crate) fn desktop(cx: &App) -> Entity<Desktop> {
    cx.global::<Shell>().desktop.clone()
}

/// Start the work that the controller has asked for.
fn carry_out(desktop: &Entity<Desktop>, cx: &mut App) {
    follow_recording(desktop, cx);
    let (effects, images) = desktop.update(cx, |desktop, _| {
        (desktop.take_effects(), desktop.take_retired_images())
    });

    for image in images {
        cx.drop_image(image, None);
    }

    if effects.is_empty() {
        return;
    }

    #[cfg(all(test, feature = "driver"))]
    if testing::record(&effects, cx) {
        return;
    }

    cx.spawn(async move |cx| {
        for effect in effects {
            perform(effect, cx).await;
        }
    })
    .detach();
}

/// Collect progress for as long as the controller expects any.
fn keep_ticking(cx: &mut App) {
    let shell = cx.global::<Shell>();

    if shell.ticking || !shell.desktop.read(cx).needs_tick() {
        return;
    }

    cx.update_global(|shell: &mut Shell, _| shell.ticking = true);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;

            if !cx.update(tick) {
                break;
            }
        }
    })
    .detach();
}

/// Returns whether another tick is needed.
fn tick(cx: &mut App) -> bool {
    let desktop = cx.global::<Shell>().desktop.clone();

    // A shortcut in the setup can wait for a drive, and nothing else tells that the window is away.
    // Without the setup, a late failure would bring the window back in front of another program.
    if desktop.read(cx).state.wizard.visible {
        note_minimized(cx);
    }

    let needs_tick = desktop.update(cx, |desktop, cx| {
        if desktop.tick(Instant::now()) {
            cx.notify();
        }

        desktop.needs_tick()
    });

    carry_out(&desktop, cx);

    if !needs_tick {
        cx.update_global(|shell: &mut Shell, _| shell.ticking = false);
    }

    needs_tick
}

async fn perform(effect: Effect, cx: &mut AsyncApp) {
    match effect {
        Effect::ShowWindow => present_window(true, cx).await,

        Effect::OfferWindow => present_window(false, cx).await,

        Effect::RestoreWindow => restore_window(cx).await,

        Effect::StandBeside(region) => stand_beside(region, cx),

        Effect::HideWindow => hide_window(Absence::Farewell, cx).await,

        Effect::CloseWindow => close_window(cx),

        Effect::ShowSlip => show_slip(cx).await,

        Effect::CloseSlip => close_slip(cx),

        Effect::CaptureScreen(capture) => capture_screen(*capture, cx).await,

        Effect::SelectRegion(request) => select_region(*request, cx).await,

        Effect::LeaveSelection => cx.update(leave_selection),

        Effect::LookAtDesktop => look_at_desktop(cx).detach(),

        Effect::PickUploadFile(host) => pick_upload_file(&host, cx).await,

        Effect::PickCaptureFolder(current) => pick_capture_folder(current, cx).await,

        Effect::Report(error) => cx.read_global(|shell: &Shell, cx| {
            let held = shell.desktop.read(cx).state.held.len();

            shell.reporter.window_failed(&error, held);
        }),

        Effect::Abort(error) => cx.update(|cx| give_up(error, cx)),

        Effect::Quit => cx.update(|cx| cx.quit()),
    }
}

/// Without overlays the selection finds out by itself before it opens them.
fn leave_selection(cx: &mut App) {
    if let Some(selection) = cx.global::<Shell>().selection.clone() {
        selection.cancel(cx);
    }
}

async fn pick_upload_file(host: &UploadTarget, cx: &mut AsyncApp) {
    let parent = visible_window(cx);
    let chosen = dialogs::pick_upload_file(parent, cx).await;

    cx.update(|cx| {
        act(cx, |desktop| desktop.file_chosen(chosen, host));
    });
}

async fn pick_capture_folder(current: PathBuf, cx: &mut AsyncApp) {
    let parent = visible_window(cx);
    let chosen = dialogs::pick_capture_folder(current, parent, cx).await;

    cx.update(|cx| {
        act(cx, |desktop| match chosen {
            Ok(Some(path)) => desktop.capture_folder_chosen(&path),
            Ok(None) => {}
            Err(_) => desktop.no_folder_dialog(),
        });
    });
}

fn visible_window(cx: &AsyncApp) -> Option<AnyWindowHandle> {
    cx.read_global(|shell: &Shell, _| match shell.window {
        MainWindow::Open(handle) => Some(handle),
        MainWindow::Closed | MainWindow::Opening | MainWindow::Hidden(..) => None,
    })
}

/// Open the main window, or bring it to the front.
pub(crate) fn show_window(cx: &mut App) {
    cx.spawn(async move |cx| present_window(false, cx).await)
        .detach();
}

/// Show the main window. Unless it `is_asked` for, the program in use may stay in front of it.
async fn present_window(is_asked: bool, cx: &mut AsyncApp) {
    if !is_asked && cx.update(wait_for_a_display) {
        return;
    }

    let (arriving, arrival) = async_channel::bounded(1);
    let current = cx.update_global(|shell: &mut Shell, _| {
        let next = match &shell.window {
            MainWindow::Closed => {
                shell.is_awaited = is_asked;

                MainWindow::Opening
            }

            // Whoever has asked first tells when it is there.
            MainWindow::Opening => {
                shell.is_awaited |= is_asked;

                return MainWindow::Opening;
            }

            MainWindow::Open(handle) | MainWindow::Hidden(handle, _) => MainWindow::Open(*handle),
        };

        shell.arrival = arrival;
        shell.display_watch = None;

        std::mem::replace(&mut shell.window, next)
    });

    match current {
        MainWindow::Opening => return,

        MainWindow::Closed => open_window(cx).await,

        MainWindow::Open(handle) => raise_window(handle, is_asked, cx),

        MainWindow::Hidden(handle, hiding) => {
            // A recording may have begun or ended while the window was away.
            shield_window(cx);

            match hiding {
                Hiding::Withdrawn(hidden) => hidden.show(),
                Hiding::Veiled => lift_veil(handle, cx),
            }

            raise_window(handle, is_asked, cx);
        }
    }

    announce_arrival(arriving, cx);
}

/// Let go of `arriving` when the window manager has put the window on the screen.
///
/// Until then the system describes it like a minimized one.
/// A capture that took it for one would find it in the picture.
fn announce_arrival(arriving: async_channel::Sender<()>, cx: &AsyncApp) {
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let mapping = async {
            while cx.update(is_out_of_sight) {
                executor.timer(ARRIVAL_CHECK).await;
            }
        };

        // Some window managers only point at a window on another desktop, and do not show it.
        let _ = mapping.with_timeout(ARRIVAL_PATIENCE, &executor).await;

        drop(arriving);
    })
    .detach();
}

async fn open_window(cx: &mut AsyncApp) {
    prepare_first_frame(cx).await;

    let opening = cx.update(|cx| {
        ui::follow_system(cx);

        let shell = cx.global::<Shell>();
        let desktop = shell.desktop.clone();
        let placement = desktop.read(cx).placement();
        let native = shell.native.clone();
        let mut options = ui::window_options(native.can_blend(), placement.as_ref(), cx);
        let place = placement.as_ref().and(options.window_bounds);

        options.window_bounds = options.window_bounds.map(|bounds| {
            let whereabouts = &mut cx.global_mut::<Shell>().whereabouts;

            whereabouts.begin(bounds, placement)
        });

        gpui_kit::open_window(options, cx, move |window, cx| {
            if let Some(native) = native.window(window) {
                // Before anything is drawn, or its first moment would be in the recording.
                native.shield(cx.global::<Shell>().is_shielded);

                if let Some(place) = place {
                    native.settle(place, window.scale_factor());
                }
            }

            window.on_window_should_close(cx, |_, cx| {
                act(cx, Desktop::close_requested);

                // Closing is one of the effects the controller may ask for.
                false
            });

            // Whatever has arrived meanwhile is there from the first frame on.
            tick(cx);

            cx.new(|cx| MainView::new(desktop, window, cx))
        })
    });

    match opening.await.context(rescue::WindowFailure) {
        Ok((handle, _)) => {
            let is_asked = cx.update_global(|shell: &mut Shell, _| {
                shell.window = MainWindow::Open(handle);

                shell.is_awaited
            });

            raise_window(handle, is_asked, cx);
            explain_renderer(handle, cx);
            whereabouts::watch_new_window(handle, cx);
        }

        Err(error) => {
            cx.update_global(|shell: &mut Shell, _| shell.window = MainWindow::Closed);
            cx.update(|cx| act(cx, |desktop| desktop.window_failed(error)));
        }
    }
}

/// Ask for what the first frame shows, and wait for it, but not for long.
///
/// The history comes meanwhile, and the window looks for it when it is built.
async fn prepare_first_frame(cx: &mut AsyncApp) {
    cx.update(|cx| act(cx, Desktop::window_is_coming));

    let looking = look_at_desktop(cx);
    let limit = cx.background_executor().timer(HEAD_START);

    if let Either::Right(((), looking)) = select(looking, limit).await {
        looking.detach();
    }
}

/// Find out where the displays and windows are. The empty Capture page draws them.
fn look_at_desktop(cx: &AsyncApp) -> Task<()> {
    let reading = cx.background_spawn(async { contained(DesktopLayout::read) });

    cx.spawn(async move |cx| {
        if let Some(layout) = reading.await {
            cx.update(|cx| act(cx, |desktop| desktop.desktop_changed(layout)));
        }
    })
}

fn raise_window(handle: AnyWindowHandle, is_asked: bool, cx: &mut AsyncApp) {
    shield_window(cx);

    if let Some((_, Some(window))) = cx.update(native_window) {
        window.come_here(is_asked);
    }

    cx.update(|cx| {
        cx.activate(true);
        let _ = handle.update(cx, |_, window, _| window.activate_window());

        act(cx, Desktop::window_shown);
    });
}

/// Tell the user when the renderer they asked for is not the one they got.
fn explain_renderer(handle: AnyWindowHandle, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(requested) = cx.update_global(|shell: &mut Shell, _| shell.renderer.take()) else {
            return;
        };
        let specs = handle
            .update(cx, |_, window, _| window.gpu_specs())
            .ok()
            .flatten();

        if let Some(warning) = super::native::renderer_warning(requested, specs.as_ref()) {
            act(cx, |desktop| desktop.warn(Warning::note(warning)));
        }
    });
}

/// Bring the window back that a capture had taken away.
///
/// One that was behind another program goes back there, and its result comes on a slip.
async fn restore_window(cx: &mut AsyncApp) {
    if !window_is_hidden(cx) {
        return;
    }

    if was_behind(cx) && put_back(cx, |_| true) {
        cx.update(|cx| act(cx, Desktop::window_put_back));
    } else {
        present_window(false, cx).await;
    }
}

/// Leave a closed window closed until there is a display for it. Returns whether that is so.
///
/// Nobody has asked for it just now, and some compositors crash over a window without a display.
/// macOS may list none while the display sleeps, and does not tell when it wakes up.
fn wait_for_a_display(cx: &mut App) -> bool {
    let is_closed = matches!(cx.global::<Shell>().window, MainWindow::Closed);

    if cfg!(not(target_os = "linux")) || !is_closed || !cx.displays().is_empty() {
        return false;
    }

    let watch = cx.observe_displays(|_, cx| {
        // A capture brings the window back by itself.
        if cx.displays().is_empty() || desktop(cx).read(cx).is_picturing() {
            return;
        }

        if cx.global_mut::<Shell>().display_watch.take().is_some() {
            show_window(cx);
        }
    });

    cx.global_mut::<Shell>().display_watch = Some(watch);

    true
}

fn was_behind(cx: &AsyncApp) -> bool {
    cx.read_global(|shell: &Shell, _| shell.standing == Standing::Behind)
}

/// Whether the window is off the screen, but not closed for good. A minimized one is not hidden.
fn window_is_hidden(cx: &AsyncApp) -> bool {
    cx.read_global(|shell: &Shell, cx| match shell.window {
        MainWindow::Hidden(..) => true,
        MainWindow::Closed => shell.desktop.read(cx).state.window == WindowPresence::Hidden,
        MainWindow::Open(_) | MainWindow::Opening => false,
    })
}

/// Show the hidden window without giving it the keyboard. Returns whether it is there now.
///
/// It may not come if `may_stand` says no, or if it had to be closed.
fn put_back(cx: &mut AsyncApp, may_stand: impl FnOnce(&Hiding) -> bool) -> bool {
    let (arriving, arrival) = async_channel::bounded(1);
    let hidden = cx.update_global(|shell: &mut Shell, _| {
        let next = match &shell.window {
            MainWindow::Hidden(handle, hiding) if may_stand(hiding) => MainWindow::Open(*handle),
            _ => return None,
        };

        shell.arrival = arrival;

        Some(std::mem::replace(&mut shell.window, next))
    });
    let Some(MainWindow::Hidden(handle, hiding)) = hidden else {
        return false;
    };

    // It may come back into a recording.
    shield_window(cx);

    match hiding {
        Hiding::Withdrawn(hidden) => hidden.show_aside(cx),
        Hiding::Veiled => lift_veil(handle, cx),
    }

    announce_arrival(arriving, cx);

    true
}

/// Tell the tray and the window whether a recording runs.
fn follow_recording(desktop: &Entity<Desktop>, cx: &mut App) {
    let work = &desktop.read(cx).state.work;
    let is_recording = work.is_recording();
    // The recorder may still take a last frame while the file is finished.
    let is_shielded = is_recording || *work == Work::Encoding;
    let shell = cx.global_mut::<Shell>();
    let was_recording = std::mem::replace(&mut shell.is_recording, is_recording);
    let was_shielded = std::mem::replace(&mut shell.is_shielded, is_shielded);

    if was_recording != is_recording
        && let Some(tray) = &shell.tray
    {
        tray.show_recording(is_recording);
    }

    if was_recording && !is_recording {
        cx.spawn(async move |cx| filming::take_the_frame_away(cx))
            .detach();
    }

    if was_shielded != is_shielded {
        cx.spawn(async move |cx| shield_window(cx)).detach();
    }
}

/// Keep the main window out of a running recording, where the system can do that.
fn shield_window(cx: &mut AsyncApp) {
    let is_shielded = cx.read_global(|shell: &Shell, _| shell.is_shielded);

    if let Some((_, Some(window))) = cx.update(native_window) {
        window.shield(is_shielded);
    }
}

/// The open main window. Its native part is missing where a single window cannot be hidden.
fn native_window(cx: &mut App) -> Option<(AnyWindowHandle, Option<NativeWindow>)> {
    let shell = cx.global::<Shell>();
    let MainWindow::Open(handle) = shell.window else {
        return None;
    };
    let native = shell.native.clone();
    let window = handle
        .update(cx, |_, window, _| native.window(window))
        .ok()?;

    Some((handle, window))
}

/// Whether the user has put the window away. One that is just coming is not minimized.
fn is_minimized(cx: &mut App) -> bool {
    cx.global::<Shell>().arrival.is_closed() && is_out_of_sight(cx)
}

/// Whether the main window is open, but the system does not show it.
fn is_out_of_sight(cx: &mut App) -> bool {
    match native_window(cx) {
        Some((_, Some(window))) => !window.is_on_screen(),

        // Newer Wayland compositors say when a window is minimized or on another desktop.
        Some((handle, None)) => handle
            .update(cx, |_, window, _| !window.visibility().is_visible())
            .unwrap_or_default(),

        None => false,
    }
}

/// Let the controller know whether anybody can read what it is about to say.
///
/// No platform reports that by itself in time.
fn note_minimized(cx: &mut App) {
    let is_minimized = is_minimized(cx);
    let desktop = cx.global::<Shell>().desktop.clone();

    desktop.update(cx, |desktop, _| desktop.window_minimized(is_minimized));
}

/// Take the window off the screen, also when it is minimized, and keep its state.
async fn hide_window(absence: Absence, cx: &mut AsyncApp) {
    let is_in_use = cx.update(is_in_use);
    let Some((handle, window)) = cx.update(native_window) else {
        return;
    };

    let standing = if is_in_use {
        Standing::InFront
    } else {
        Standing::Behind
    };

    let is_fullscreen = handle
        .update(cx, |_, window, _| window.is_fullscreen())
        .unwrap_or_default();

    cx.update_global(|shell: &mut Shell, _| shell.standing = standing);

    let hiding = if let Some(window) = window {
        let place = cx.read_global(|shell: &Shell, _| shell.whereabouts.smaller_place());

        Some(Hiding::Withdrawn(window.hide(place)))
    } else {
        let may_be_empty = absence.may_leave_it_empty(standing, is_fullscreen);

        (may_be_empty && draw_veil(handle, cx)).then_some(Hiding::Veiled)
    };
    let is_veiled = matches!(hiding, Some(Hiding::Veiled));
    let afterglow = if let Some(hiding) = hiding {
        cx.update_global(|shell: &mut Shell, _| {
            shell.window = MainWindow::Hidden(handle, hiding);
        });

        CAPTURE_HIDE_DELAY
    } else {
        // The state outlives the window, so it can be opened again as it was.
        cx.update(remember_place);
        cx.update_global(|shell: &mut Shell, _| {
            shell.window = MainWindow::Closed;
            shell.whereabouts.was_fullscreen = is_fullscreen;
        });
        let _ = handle.update(cx, |_, window, _| window.remove_window());

        CLOSE_ANIMATION
    };

    cx.update(|cx| act(cx, Desktop::window_hidden));

    if is_veiled {
        wait_for_frames(1, handle, cx).await;
    }

    cx.update(|cx| leave_an_afterglow(afterglow, cx));
}

/// Let the main window draw nothing from its next frame on. Returns whether it can do that.
fn draw_veil(handle: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    handle
        .update(cx, |_, window, cx| veil::draw(window, cx))
        .unwrap_or_default()
}

fn lift_veil(handle: AnyWindowHandle, cx: &mut AsyncApp) {
    let _ = handle.update(cx, |_, window, cx| veil::lift(window, cx));
}

fn close_window(cx: &mut AsyncApp) {
    cx.update(remember_place);

    let handle = cx.update_global(|shell: &mut Shell, _| match shell.window {
        MainWindow::Open(handle) | MainWindow::Hidden(handle, _) => {
            shell.window = MainWindow::Closed;

            Some(handle)
        }

        // An opening window cannot be closed yet; keep waiting for it.
        MainWindow::Closed | MainWindow::Opening => None,
    });

    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());

        cx.update(|cx| {
            leave_an_afterglow(CLOSE_ANIMATION, cx);
            act(cx, Desktop::window_closed);
        });
    }
}

/// Show the slip that the state has. An open one shows what is new by itself.
async fn show_slip(cx: &mut AsyncApp) {
    let (_arriving, arrival) = async_channel::bounded(1);
    let is_free = cx.update_global(|shell: &mut Shell, cx| {
        let is_wanted = shell.desktop.read(cx).state.slip.is_some();
        // The main window is on its way and tells everything itself.
        let is_away = !matches!(shell.window, MainWindow::Opening);
        let is_free = is_wanted && is_away && matches!(shell.slip, SlipWindow::Closed);

        if is_free {
            shell.slip = SlipWindow::Opening(arrival);
        }

        is_free
    });

    if !is_free {
        return;
    }

    let opening = cx.update(|cx| {
        ui::follow_system(cx);

        filming::slip_options(cx).map(|options| open_slip(options, cx))
    });
    let opened = match opening {
        Some(opening) => opening.await.ok(),
        None => None,
    };

    if let Some(handle) = opened {
        let (native, is_recording) = cx.update_global(|shell: &mut Shell, cx| {
            shell.slip = SlipWindow::Open(handle);

            let state = &shell.desktop.read(cx).state;

            (shell.native.clone(), state.work.is_recording())
        });
        let window = handle.update(cx, |_, window, _| native.window(window));

        if let Ok(Some(window)) = window {
            window.float(is_recording);
        }

        // It may have been dismissed while it was opening.
        close_slip(cx);
    } else {
        cx.update_global(|shell: &mut Shell, _| shell.slip = SlipWindow::Closed);
        cx.update(|cx| act(cx, Desktop::slip_failed));
        cx.spawn(async move |cx| filming::tell_unseen(cx).await)
            .detach();
    }
}

/// Open the window of a slip, on Linux without the root of the kit.
///
/// That one paints a ground behind everything, and on Wayland a frame as well.
/// Around a card with an edge of its own nothing may be seen.
/// Such a window never has the keyboard, and everything else that the root does is for that.
fn open_slip(options: WindowOptions, cx: &mut App) -> Task<Result<AnyWindowHandle>> {
    let shell = cx.global::<Shell>();
    let desktop = shell.desktop.clone();
    let native = shell.native.clone();
    let frame = native.slip_frame();
    let is_recording = desktop.read(cx).state.work.is_recording();
    let build = move |window: &mut Window, cx: &mut App| {
        // Before anything is drawn, or its first moment would be in the recording.
        if let Some(window) = native.window(window).filter(|_| is_recording) {
            window.shield(true);
        }

        cx.new(|cx| SlipView::new(desktop, frame, window, cx))
    };

    if frame == SlipFrame::Native {
        let opening = gpui_kit::open_window(options, cx, build);

        cx.spawn(async move |_| Ok(opening.await?.0))
    } else {
        let opening = cx.open_window(options, build);

        cx.spawn(async move |_| Ok(opening.await?.into()))
    }
}

/// Take the slip off the screen, unless it has something new to tell.
fn close_slip(cx: &mut AsyncApp) {
    let handle = cx.update_global(|shell: &mut Shell, cx| {
        let SlipWindow::Open(handle) = shell.slip else {
            return None;
        };

        if shell.desktop.read(cx).state.slip.is_some() {
            return None;
        }

        shell.slip = SlipWindow::Closed;

        Some(handle)
    });

    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());

        cx.update(|cx| let_fade(SLIP_FADE, cx));
    }
}

/// Something leaves the screen now, and can be seen for this long.
fn leave_an_afterglow(duration: Duration, cx: &mut App) {
    let now = cx.background_executor().now();

    cx.global_mut::<Shell>().afterglow.extend(now, duration);
}

/// A slip or a menu leaves the screen now, for which some desktops take longer.
fn let_fade(fade: Fade, cx: &mut App) {
    let now = cx.background_executor().now();

    cx.global_mut::<Shell>().afterglow.extend_by(now, fade);
}

/// Wait for whatever is about to appear, because nobody can take it away before.
///
/// Returns whether the main window has come meanwhile.
async fn welcome_windows(cx: &AsyncApp) -> bool {
    let (window, slip) = cx.read_global(|shell: &Shell, _| {
        let slip = match &shell.slip {
            SlipWindow::Opening(arrival) => Some(arrival.clone()),
            SlipWindow::Closed | SlipWindow::Open(_) => None,
        };

        (shell.arrival.clone(), slip)
    });
    let is_window_due = !window.is_closed();
    let executor = cx.background_executor().clone();
    let arrivals = async {
        for arrival in std::iter::once(window).chain(slip) {
            let _ = arrival.recv().await;
        }
    };

    // Whatever takes longer than that must not hold back the picture as well.
    let _ = arrivals.with_timeout(ARRIVAL_PATIENCE, &executor).await;

    is_window_due && visible_window(cx).is_some()
}

/// Wait until nothing is left of what was taken off the screen.
///
/// A shortcut takes the picture at once if nothing of `ShareR` was there.
async fn fade_away(cx: &AsyncApp) {
    let now = cx.background_executor().now();
    let rest = cx.read_global(|shell: &Shell, _| shell.afterglow.rest(now));

    if !rest.is_zero() {
        cx.background_executor().timer(rest).await;
    }
}

/// Whether the user works with the open main window.
///
/// A shortcut that is still held down can hide that from gpui, so the system is asked first.
fn is_in_use(cx: &mut App) -> bool {
    native_window(cx)
        .and_then(|(_, window)| window?.has_keyboard())
        .unwrap_or_else(|| active_window(cx).is_some())
}

/// The user has come back to the main window, as far as gpui knows.
///
/// A shortcut over the window looks the same, while the user works with another program.
pub(crate) fn window_activated(window: &Window, cx: &mut App) {
    let native = cx.global::<Shell>().native.window(window);
    let is_mistaken = native.and_then(|window| window.has_keyboard()) == Some(false);

    if is_mistaken {
        return;
    }

    act(cx, Desktop::window_activated);
}

/// Somebody presses keys in the empty window, and sees nothing of what they do.
///
/// Only that shows it during a recording, and not that it has the keyboard.
/// A pointer on its way is enough for that on some desktops, and it would be filmed.
pub(crate) fn empty_window_used(cx: &mut App) {
    if cx.global::<Shell>().is_recording {
        show_window(cx);
    }
}

/// The main window, if gpui says that it is the active one.
fn active_window(cx: &App) -> Option<AnyWindowHandle> {
    match cx.global::<Shell>().window {
        MainWindow::Open(handle) => (cx.active_window() == Some(handle)).then_some(handle),
        MainWindow::Closed | MainWindow::Opening | MainWindow::Hidden(..) => None,
    }
}

/// Ask the controller to close the main window. The overlays have their own way out.
pub(super) fn close_requested(cx: &mut App) {
    if active_window(cx).is_some() {
        act(cx, Desktop::close_requested);
    }
}

#[cfg(target_os = "macos")]
pub(super) fn minimize(cx: &mut App) {
    if let Some(handle) = active_window(cx) {
        // The command may come from this window, which is borrowed until it is done.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.minimize_window());
        });
    }
}

/// The main window went away without being asked to.
fn window_vanished(cx: &mut App, id: WindowId) {
    let shell = cx.global_mut::<Shell>();
    let is_main = match &shell.window {
        MainWindow::Open(handle) | MainWindow::Hidden(handle, _) => handle.window_id() == id,
        MainWindow::Closed | MainWindow::Opening => false,
    };

    if is_main {
        shell.window = MainWindow::Closed;
        act(cx, Desktop::window_closed);
        leave_an_afterglow(CLOSE_ANIMATION, cx);
    } else if matches!(shell.slip, SlipWindow::Open(handle) if handle.window_id() == id) {
        shell.slip = SlipWindow::Closed;
        act(cx, Desktop::dismiss_slip);
        let_fade(SLIP_FADE, cx);
    } else {
        // Whoever has closed it knows whether it can be seen for longer.
        leave_an_afterglow(CAPTURE_HIDE_DELAY, cx);
    }
}

/// Take everything of `ShareR` off the screen, and wait until it has faded away.
///
/// Returns whether that includes a window that was still on its way when the capture began.
/// The controller could not know of it, and it has to come back as well.
/// So does a window that waits for a display.
async fn leave_the_screen(absence: Absence, cx: &mut AsyncApp) -> bool {
    let was_waiting = cx.update(|cx| {
        let was_waiting = cx.global_mut::<Shell>().display_watch.take().is_some();

        if was_waiting {
            act(cx, Desktop::window_held_back);
        }

        act(cx, Desktop::dismiss_slip);
        was_waiting
    });

    close_slip(cx);

    let has_window_come = welcome_windows(cx).await;

    // A minimized window is not in the picture and must stay where the user put it.
    if !cx.update(is_minimized) {
        hide_window(absence, cx).await;
    }

    // Somebody has just asked for it, even if the system has not given it the keyboard yet.
    if has_window_come {
        cx.update_global(|shell: &mut Shell, _| shell.standing = Standing::InFront);
    }

    fade_away(cx).await;

    has_window_come || was_waiting
}

async fn capture_screen(mut capture: ScreenCapture, cx: &mut AsyncApp) {
    // Until the window is away, the pointer may have moved to another display.
    let screen = cx
        .background_spawn(async { contained(ScreenInUse::find) })
        .await
        .unwrap_or_default();

    capture.restore_window |= leave_the_screen(Absence::Picture, cx).await;
    let (capture, result, landing) = cx
        .background_executor()
        .spawn(async move {
            // The window waits for an answer, whatever goes wrong.
            let result = contained(|| capture.take(screen)).context(FAULT).flatten();
            // Nobody but a window shows the picture before there is a file.
            let picture = || Cut::whole(&result.as_ref().ok()?.0);
            let landing = capture
                .restore_window
                .then(|| contained(picture).flatten())
                .flatten();

            (capture, result, landing)
        })
        .await;

    // The window must not come back empty and get its picture later.
    if let Some(landing) = landing {
        cx.update(|cx| act(cx, |desktop| desktop.expect_landing(landing)));
    }

    if capture.restore_window {
        restore_window(cx).await;
    }

    cx.update(|cx| {
        note_minimized(cx);
        act(cx, |desktop| desktop.screen_captured(capture, result));
    });
}

async fn select_region(mut request: RegionRequest, cx: &mut AsyncApp) {
    let absence = match request.purpose {
        SelectionPurpose::Screenshot => Absence::Picture,
        SelectionPurpose::Recording => Absence::Recording,
    };

    request.restore_window |= leave_the_screen(absence, cx).await;

    #[cfg(target_os = "macos")]
    if request.purpose == SelectionPurpose::Screenshot {
        return select_region_natively(request, cx).await;
    }

    let (request, sources) = cx
        .background_executor()
        .spawn(async move {
            let sources = contained(|| request.capture_sources())
                .context(FAULT)
                .flatten();

            (request, sources)
        })
        .await;

    offer_region(&request, sources, cx).await;
}

/// Let the user choose a region of the frozen desktop, and tell the controller.
async fn offer_region(request: &RegionRequest, sources: Result<RegionSources>, cx: &mut AsyncApp) {
    let (choice, curtain) = match sources {
        Ok(sources) => choose_region(request, sources, cx).await,
        Err(error) => (Err(error), None),
    };

    cx.update(|cx| {
        note_minimized(cx);
        act(cx, |desktop| match choice {
            Ok(Some(choice)) => desktop.region_chosen(request, choice, Instant::now()),
            Ok(None) => desktop.region_cancelled(request),
            Err(error) => desktop.region_failed(request, &error),
        });
    });

    // A recording that could not begin needs no line around its region.
    filming::take_the_frame_away(cx);

    if let Some(curtain) = curtain {
        curtain.rise(cx).await;
    }
}

/// Overlays that show the untouched desktop until the main window is back.
struct Curtain {
    overlays: Overlays,
    selection: Selection,
}

impl Curtain {
    /// Show the desktop as it is now, with the window in its place.
    ///
    /// Without the wait, whatever changed on the desktop would flash up between the two.
    async fn rise(self, cx: &mut AsyncApp) {
        if window_is_painted(cx).await && !was_behind(cx) {
            self.overlays.uncover_window(cx);
        } else {
            self.overlays.close(cx);
        }

        cx.update(|cx| self.selection.release_pictures(cx));
    }
}

/// Bring the window back, and wait until it can be seen. Returns whether there is a window.
async fn window_is_painted(cx: &mut AsyncApp) -> bool {
    // A compositor may answer the first frame of a new window with a size, and show the next one.
    // If the overlays left in between, it would first deal with that, and show nothing at all.
    let frames = cx.read_global(|shell: &Shell, _| match shell.window {
        MainWindow::Closed | MainWindow::Opening => 2,
        MainWindow::Open(_) | MainWindow::Hidden(..) => 1,
    });

    // The controller has asked for the window as well. Whoever comes second finds it open.
    restore_window(cx).await;
    let Some(handle) = visible_window(cx) else {
        return false;
    };

    wait_for_frames(frames, handle, cx).await;

    true
}

/// Let a window draw its present state. After the last frame everybody can see it.
async fn wait_for_frames(count: u8, window: AnyWindowHandle, cx: &mut AsyncApp) {
    let executor = cx.background_executor().clone();
    let drawing = async {
        for _ in 0..count {
            draw_again(window, cx).await;
        }
    };

    // A frame is late if the display server draws nothing for a window behind others.
    let _ = drawing.with_timeout(FRAME_PATIENCE, &executor).await;
}

/// Wait for the next frame of a window, which shows its present state.
async fn draw_again(handle: AnyWindowHandle, cx: &mut AsyncApp) {
    let (painted, frame) = async_channel::bounded::<()>(1);
    let _ = handle.update(cx, |_, window, _| {
        window.refresh();
        // The window is drawn directly after this, before anything else can happen.
        window.on_next_frame(move |_, _| drop(painted));
    });
    let _ = frame.recv().await;
}

/// What the user has decided, and what became of it while the overlays were open.
struct Decided {
    decision: Decision,
    cut_out: Option<Result<CutOut>>,
    /// They show the untouched desktop. `None` if they never opened.
    overlays: Option<Overlays>,
}

/// Show one overlay per display and wait for the user's decision.
///
/// The overlays are only left if the window comes back with a chosen screenshot.
async fn choose_region(
    request: &RegionRequest,
    sources: RegionSources,
    cx: &mut AsyncApp,
) -> (Result<Option<RegionChoice>>, Option<Curtain>) {
    let RegionSources {
        screens,
        images,
        lights,
        filename_stem,
    } = sources;
    let (native, goal) = cx.read_global(|shell: &Shell, cx| {
        let config = shell.desktop.read(cx).config();
        let goal = selection::Goal {
            purpose: request.purpose,
            resolution: request.capture_resolution,
            destination: selection::Destination::of(config),
            stop: ui::words::ending(shell.desktop.read(cx)),
            farewell: filming::farewell(shell, cx),
        };

        (shell.native.clone(), goal)
    });
    let selection = cx.update(|cx| {
        ui::follow_system(cx);

        let selection = Selection::new(screens, images, goal, cx);
        let shell = cx.global_mut::<Shell>();

        shell.selection = Some(selection.clone());
        selection
    });
    let decided = decide(&native, &selection, cx, |decision, cx| {
        request.cut_out(&selection, decision, lights, window_position(cx), cx)
    })
    .await;

    cx.update_global(|shell: &mut Shell, _| shell.selection = None);

    let Decided {
        decision,
        cut_out,
        overlays,
    } = match decided {
        Ok(decided) => decided,

        Err(error) => {
            cx.update(|cx| selection.release_pictures(cx));

            return (Err(error), None);
        }
    };
    // A recording films the desktop itself, so nothing of ShareR may be left on it.
    let is_screenshot = request.purpose == SelectionPurpose::Screenshot;
    let window_follows = is_screenshot
        && request.restore_window
        && window_is_hidden(cx)
        && matches!(cut_out, Some(Ok(_)));
    let curtain = match overlays {
        Some(overlays) if window_follows && overlays.can_cover_a_window() => Some(Curtain {
            overlays,
            selection: selection.clone(),
        }),

        overlays => {
            if let Some(overlays) = overlays {
                overlays.close(cx);
                cx.update(|cx| leave_an_afterglow(CAPTURE_HIDE_DELAY, cx));
            }

            // From here on only the chosen part of the frozen desktop is in memory.
            cx.update(|cx| selection.release_pictures(cx));

            None
        }
    };

    let choice = match decision {
        Decision::Chosen { screen, region } => {
            if !is_screenshot {
                fade_away(cx).await;
            }

            let choice = selection
                .screens()
                .get(screen)
                .context(DISPLAY_GONE)
                .and_then(|screen| request.choose(screen, region, &filename_stem, cut_out));

            if let Some(region) = choice.as_ref().ok().and_then(RegionChoice::recorded) {
                filming::frame(selection.screens(), screen, region, cx).await;
            }

            choice.map(Some)
        }

        Decision::Left => Ok(None),

        Decision::Interrupted => Err(anyhow::anyhow!(
            "the displays changed during the selection. Start it again"
        )),
    };

    (choice, curtain)
}

/// Keep the overlays open until the user has decided.
///
/// `cut_out` starts its work while they fade. They are still open when it is done.
async fn decide(
    native: &Native,
    selection: &Selection,
    cx: &mut AsyncApp,
    cut_out: impl FnOnce(Decision, &App) -> Option<Task<Result<CutOut>>>,
) -> Result<Decided> {
    let is_withdrawn = cx.read_global(|shell: &Shell, cx| {
        let desktop = shell.desktop.read(cx);

        desktop.is_selection_withdrawn()
    });

    if is_withdrawn {
        return Ok(Decided {
            decision: Decision::Left,
            cut_out: None,
            overlays: None,
        });
    }

    let overlays = native.open_overlays(selection, cx).await?;
    let decision = selection.decision().await;
    let cutting = cx.update(|cx| cut_out(decision, cx));

    // First the overlays turn into the untouched desktop, so that nothing flashes.
    if !cx.update(|cx| cx.reduce_motion()) {
        cx.background_executor().timer(motion::FAST).await;
    }

    // The picture of a large display can take longer than that.
    let cut_out = match cutting {
        Some(cutting) => Some(cutting.await),
        None => None,
    };

    Ok(Decided {
        decision,
        cut_out,
        overlays: Some(overlays),
    })
}

/// Where the hidden window has its content, if a picture can fly there.
fn window_position(cx: &App) -> Option<(i32, i32)> {
    let shell = cx.global::<Shell>();
    let place = match &shell.window {
        MainWindow::Hidden(_, Hiding::Withdrawn(hidden)) => hidden.position(),
        MainWindow::Closed
        | MainWindow::Opening
        | MainWindow::Open(_)
        | MainWindow::Hidden(_, Hiding::Veiled) => None,
    };

    visible_place(shell.standing, place)
}

/// Nobody sees a picture fly to a window that is behind others.
fn visible_place(standing: Standing, place: Option<(i32, i32)>) -> Option<(i32, i32)> {
    place.filter(|_| standing == Standing::InFront)
}

/// Let a thread know that nobody waits for its selection any more.
///
/// Nothing is ever sent. The channel closes, and so it does without the subscription.
#[cfg(any(
    target_os = "macos",
    all(test, feature = "driver", target_os = "linux")
))]
fn notice_withdrawal(cx: &mut App) -> (mpsc::Receiver<()>, Subscription) {
    let desktop = desktop(cx);
    let (open, withdrawn) = mpsc::channel();
    // A shortcut can be faster than the window, which leaves the screen first.
    let mut open = (!desktop.read(cx).is_selection_withdrawn()).then_some(open);
    let watch = cx.observe(&desktop, move |desktop, cx| {
        if desktop.read(cx).is_selection_withdrawn() {
            drop(open.take());
        }
    });

    (withdrawn, watch)
}

/// macOS brings its own selection tool for screenshots, which takes regions and windows.
#[cfg(target_os = "macos")]
async fn select_region_natively(request: RegionRequest, cx: &mut AsyncApp) {
    let (withdrawn, _watch) = cx.update(notice_withdrawal);
    let (request, result, landing) = cx
        .background_executor()
        .spawn(async move {
            let result = request.capture_natively(&withdrawn);
            let picture = || Cut::whole(result.as_ref().ok()?.as_ref()?);
            let landing = contained(picture).flatten();

            (request, result, landing)
        })
        .await;

    cx.update(|cx| {
        // The tool was on the screen until now, and another capture can follow at once.
        leave_an_afterglow(CAPTURE_HIDE_DELAY, cx);
        act(cx, |desktop| match result {
            Ok(Some(payload)) => {
                if let Some(landing) = landing {
                    desktop.expect_landing(landing);
                }

                desktop.native_region_captured(&request, payload);
            }

            Ok(None) => desktop.region_cancelled(&request),

            Err(error) => desktop.region_failed(&request, &error),
        });
    });
}
