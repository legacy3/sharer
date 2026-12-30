//! What is on the screen between the choice of a region and the return of the window.
//!
//! The main window behaves as on Wayland, where no program can hide its window.
//! It stays and is empty, or it is closed and opened again.

use gpui_kit::{
    Decorations, DisplayId, TestAppContext, VisualTestContext, WindowHandle, WindowVisibility,
    test::TestWindowExt as _,
};
use image::{Rgba, RgbaImage};
use sharer::{
    capture::{CapturedScreen, NormalizedRegion},
    config::CaptureResolution,
};

use super::{testing::TestDesktop, *};
use crate::{
    app::{
        job::{FailureStage, JobResult, JobSource},
        shell::testing::{finish_capture, take_effects},
        slip::Slip,
        state::{Failure, RecordingWork, SelectionPurpose, UiState, UploadWork, Work},
    },
    tray::{TrayAction, TrayClick},
    ui::{picture::render_image, selection::RegionOverlay},
};

const CHOICE: Decision = Decision::Chosen {
    screen: 0,
    region: NormalizedRegion::new([0.25, 0.25, 0.5, 0.5]),
};

/// Just too short to matter to anybody.
const INSTANT: Duration = Duration::from_millis(1);

/// The main window has left the screen, and a region of a small display is on offer.
struct Stage<'a> {
    cx: &'a mut TestAppContext,
    test: TestDesktop,
    selection: Option<Selection>,
}

impl<'a> Stage<'a> {
    fn begin(cx: &'a mut TestAppContext, purpose: SelectionPurpose) -> Self {
        Self::begin_with(cx, purpose, |_, _| {})
    }

    /// `change` is the last chance to change something before the overlays open.
    fn begin_with(
        cx: &'a mut TestAppContext,
        purpose: SelectionPurpose,
        change: impl FnOnce(&mut RegionRequest, &mut App),
    ) -> Self {
        let test = cx.update(|cx| {
            ui::init(cx);
            cx.set_reduce_motion(true);

            TestDesktop::start(cx, |_| {})
        });
        let mut request = requested(&test, cx);

        request.purpose = purpose;
        cx.update(|cx| {
            act(cx, |desktop| {
                desktop.window_hidden();
                desktop.state.work = Work::Selecting(purpose);
            });
            change(&mut request, cx);
        });
        cx.spawn(async move |cx| offer_region(&request, Ok(sources()), &mut cx.clone()).await)
            .detach();
        cx.run_until_parked();

        let selection = cx.read_global(|shell: &Shell, _| shell.selection.clone());

        cx.update(|cx| take_effects(cx));

        Self {
            cx,
            test,
            selection,
        }
    }

    fn decide(&mut self, decision: Decision) {
        let selection = self.selection.clone().unwrap();

        self.cx.update(|cx| selection.decide(decision, cx));
        self.cx.run_until_parked();
    }

    fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// Let the display server ask a window for its next frame.
    fn draw(&mut self, window: AnyWindowHandle) {
        self.cx
            .update_window(window, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        self.cx.run_until_parked();
    }

    fn overlays(&self) -> usize {
        overlays(self.cx).len()
    }

    /// The window that somebody would work with.
    fn main_window(&mut self) -> Option<AnyWindowHandle> {
        self.cx.read_global(|shell: &Shell, _| match shell.window {
            MainWindow::Open(handle) => Some(handle),
            _ => None,
        })
    }

    fn effects(&mut self) -> Vec<String> {
        self.cx.update(|cx| take_effects(cx))
    }

    fn state<R>(&self, read: impl FnOnce(&UiState) -> R) -> R {
        self.test
            .entity
            .read_with(self.cx, |desktop, _| read(&desktop.state))
    }

    /// Whether the overlays could still draw the frozen desktop.
    fn has_pictures(&mut self) -> bool {
        let selection = self.selection.clone().unwrap();

        self.cx.update(|cx| selection.picture(0, cx).is_some())
    }
}

/// A display of 64 x 48 pixels as it was when the selection began.
fn sources() -> RegionSources {
    let picture = RgbaImage::from_pixel(64, 48, Rgba([1, 2, 3, 255]));
    let mut screen = CapturedScreen::from_preview(picture, (0, 0));
    let image = render_image(screen.take_preview());

    RegionSources {
        screens: vec![screen],
        images: vec![image],
        lights: vec![None],
        filename_stem: "capture".to_owned(),
    }
}

/// What the controller asks for when somebody wants to capture a region from the window.
fn requested(test: &TestDesktop, cx: &mut TestAppContext) -> RegionRequest {
    let effect = test.entity.update(cx, |desktop, _| {
        desktop.window_shown();
        desktop.capture_region();
        desktop.take_effects().pop()
    });

    match effect {
        Some(Effect::SelectRegion(request)) => *request,
        effect => panic!("expected a region selection, found {effect:?}"),
    }
}

fn overlays(cx: &TestAppContext) -> Vec<WindowHandle<RegionOverlay>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast())
        .collect()
}

#[gpui_kit::test]
fn the_overlay_hides_the_desktop_until_the_window_is_painted(cx: &mut TestAppContext) {
    let mut stage = Stage::begin(cx, SelectionPurpose::Screenshot);

    assert_eq!(stage.overlays(), 1);
    assert!(stage.main_window().is_none());
    stage.decide(CHOICE);

    // The window is there, but it has not drawn anything yet.
    let window = stage.main_window().expect("the window comes back");

    assert_eq!(stage.overlays(), 1);
    assert!(stage.has_pictures());

    let job = stage.test.jobs.try_recv().unwrap();

    assert!(matches!(job.source, JobSource::RegionCapture { .. }));
    // A compositor may show a new window only with its second frame.
    stage.draw(window);
    assert_eq!(stage.overlays(), 1);
    assert!(stage.has_pictures());
    stage.draw(window);
    assert_eq!(stage.overlays(), 0);
    assert!(!stage.has_pictures());
    assert_eq!(stage.main_window(), Some(window));
}

#[gpui_kit::test]
fn a_window_that_is_never_painted_does_not_keep_the_overlay(cx: &mut TestAppContext) {
    let mut stage = Stage::begin(cx, SelectionPurpose::Screenshot);

    stage.decide(CHOICE);
    stage.wait(FRAME_PATIENCE.saturating_sub(INSTANT));
    assert_eq!(stage.overlays(), 1);
    stage.wait(INSTANT);
    assert_eq!(stage.overlays(), 0);
    assert!(!stage.has_pictures());
}

#[gpui_kit::test]
fn the_overlay_stays_until_the_region_is_cut_out(cx: &mut TestAppContext) {
    let (finish, finished) = async_channel::bounded::<()>(1);
    let selection = cx.update(|cx| {
        ui::init(cx);
        cx.set_reduce_motion(true);
        TestDesktop::start(cx, |_| {});
        let RegionSources {
            screens, images, ..
        } = sources();
        let goal = selection::Goal {
            purpose: SelectionPurpose::Screenshot,
            resolution: CaptureResolution::Native,
            destination: selection::Destination::Here,
            stop: ui::words::Ending::Elsewhere("Stop it in ShareR"),
            farewell: None,
        };

        Selection::new(screens, images, goal, cx)
    });
    let offered = selection.clone();

    cx.spawn(async move |cx| {
        let mut cx = cx.clone();
        let native = cx.read_global(|shell: &Shell, _| shell.native.clone());
        let decided = decide(&native, &offered, &mut cx, |_, cx| {
            Some(cx.background_executor().spawn(async move {
                finished.recv().await?;

                anyhow::bail!("there are no pixels in this test")
            }))
        })
        .await
        .unwrap();

        assert!(decided.cut_out.is_some_and(|cut_out| cut_out.is_err()));
        decided.overlays.unwrap().close(&mut cx);
    })
    .detach();
    cx.run_until_parked();
    cx.update(|cx| selection.decide(CHOICE, cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(overlays(cx).len(), 1);
    finish.try_send(()).unwrap();
    cx.run_until_parked();
    assert_eq!(overlays(cx).len(), 0);
}

#[gpui_kit::test]
fn a_recording_begins_when_the_overlay_has_left_the_screen(cx: &mut TestAppContext) {
    let mut stage = Stage::begin(cx, SelectionPurpose::Recording);

    stage.decide(CHOICE);
    assert_eq!(stage.overlays(), 0);
    assert!(!stage.has_pictures());
    stage.wait(CAPTURE_HIDE_DELAY.saturating_sub(INSTANT));
    assert!(stage.test.jobs.try_recv().is_err());
    stage.wait(INSTANT);

    let job = stage.test.jobs.try_recv().unwrap();

    assert!(matches!(
        job.source,
        JobSource::Recording {
            restore_window: true,
            ..
        }
    ));
    // The window comes back later, and shows then what is recorded.
    assert!(stage.main_window().is_none());
    assert!(stage.state(|state| state.landing.is_some()));
}

/// The overlays have to be gone before the first frame, and somebody can be faster.
#[gpui_kit::test]
fn a_chosen_recording_can_be_taken_back_until_it_begins(cx: &mut TestAppContext) {
    let end: fn(&mut Desktop) = |desktop| desktop.run(TrayAction::Recording);

    for (take_back, last) in [(end, "RestoreWindow"), (Desktop::quit_requested, "Quit")] {
        let mut stage = Stage::begin(cx, SelectionPurpose::Recording);

        stage.decide(CHOICE);
        stage.cx.update(|cx| act(cx, take_back));
        stage.wait(CAPTURE_HIDE_DELAY);
        assert_eq!(
            stage.state(|state| state.work.clone()),
            Work::Idle,
            "{last}"
        );
        assert!(stage.test.jobs.try_recv().is_err());
        assert_eq!(stage.cx.windows(), []);
        assert_eq!(stage.effects().last().map(String::as_str), Some(last));
    }
}

/// The four windows around the region are all that is left on the screen.
#[gpui_kit::test]
fn a_line_marks_what_is_recorded_until_the_end(cx: &mut TestAppContext) {
    let mut stage = Stage::begin_with(cx, SelectionPurpose::Recording, |request, _| {
        request.restore_window = false;
    });

    stage.decide(CHOICE);
    stage.wait(CAPTURE_HIDE_DELAY);
    assert!(stage.state(|state| state.work.is_recording()));
    // Elsewhere, the windows of the line belong to the system and not to the toolkit.
    #[cfg(target_os = "linux")]
    assert_eq!(stage.cx.windows().len(), 4);

    stage.cx.update(|cx| act(cx, Desktop::toggle_recording));
    stage.cx.run_until_parked();
    assert_eq!(stage.state(|state| state.work.clone()), Work::Encoding);
    assert_eq!(stage.cx.windows(), []);
}

/// Nothing can be left out of a recording here, and the display is smaller than a slip.
#[gpui_kit::test]
fn a_slip_that_would_be_recorded_does_not_open(cx: &mut TestAppContext) {
    let mut stage = Stage::begin_with(cx, SelectionPurpose::Recording, |request, _| {
        request.restore_window = false;
    });

    stage.decide(CHOICE);
    stage.wait(CAPTURE_HIDE_DELAY);
    assert_eq!(
        stage.state(|state| state.slip.as_deref().copied()),
        Some(Slip::Recording)
    );
    let line = stage.cx.windows();

    stage
        .cx
        .spawn(async move |cx| show_slip(&mut cx.clone()).await)
        .detach();
    stage.cx.run_until_parked();
    assert_eq!(stage.cx.windows(), line);
    assert!(stage.state(|state| state.slip.is_none()), "it is over");
}

#[gpui_kit::test]
fn a_recording_that_cannot_begin_leaves_no_line(cx: &mut TestAppContext) {
    let mut stage = Stage::begin(cx, SelectionPurpose::Recording);

    // The worker is gone.
    drop(std::mem::replace(
        &mut stage.test.jobs,
        std::sync::mpsc::channel().1,
    ));
    stage.decide(CHOICE);
    stage.wait(CAPTURE_HIDE_DELAY);
    assert!(!stage.state(|state| state.work.is_busy()));
    assert_eq!(stage.cx.windows(), []);
}

#[gpui_kit::test]
fn without_a_choice_the_desktop_is_back_at_once(cx: &mut TestAppContext) {
    // An interruption is a failure. Its slip only comes if the window stays behind.
    for (decision, effects) in [
        (Decision::Left, &["RestoreWindow"][..]),
        (Decision::Interrupted, &["RestoreWindow", "ShowSlip"]),
    ] {
        let mut stage = Stage::begin(cx, SelectionPurpose::Screenshot);

        stage.decide(decision);
        assert_eq!(stage.overlays(), 0, "{decision:?}");
        assert!(!stage.has_pictures());
        assert!(stage.test.jobs.try_recv().is_err());
        assert_eq!(stage.effects(), effects);
    }
}

#[gpui_kit::test]
fn a_region_that_could_not_be_cut_out_does_not_keep_the_overlay(cx: &mut TestAppContext) {
    let mut stage = Stage::begin(cx, SelectionPurpose::Screenshot);

    stage.decide(Decision::Chosen {
        screen: 7,
        region: NormalizedRegion::new([0.0, 0.0, 1.0, 1.0]),
    });
    assert_eq!(stage.overlays(), 0);
    assert!(stage.test.jobs.try_recv().is_err());
    assert_eq!(stage.effects(), ["RestoreWindow", "ShowSlip"]);

    let error = stage.state(|state| state.latest.outcome.detail.clone());

    assert!(error.contains(DISPLAY_GONE), "{error}");
}

#[gpui_kit::test]
fn a_window_that_was_not_there_does_not_come_back(cx: &mut TestAppContext) {
    let mut stage = Stage::begin_with(cx, SelectionPurpose::Screenshot, |request, _| {
        request.restore_window = false;
    });

    stage.decide(CHOICE);
    assert_eq!(stage.overlays(), 0);
    assert!(stage.main_window().is_none());
    assert!(stage.test.jobs.try_recv().is_ok());
}

#[gpui_kit::test]
fn the_overlay_does_not_wait_for_a_window_that_stays_minimized(cx: &mut TestAppContext) {
    // A minimized window is not hidden for a capture, so for the shell it is open all the time.
    let mut stage = Stage::begin_with(cx, SelectionPurpose::Screenshot, |_, cx| {
        cx.spawn(async move |cx| open_window(false, cx).await)
            .detach();
    });
    let window = stage.main_window();

    assert!(window.is_some());
    assert_eq!(stage.overlays(), 1);
    stage.decide(CHOICE);
    assert_eq!(stage.overlays(), 0);
    assert_eq!(stage.main_window(), window);
    assert!(stage.test.jobs.try_recv().is_ok());
}

#[gpui_kit::test]
fn a_selection_that_was_withdrawn_never_opens(cx: &mut TestAppContext) {
    let stage = Stage::begin_with(cx, SelectionPurpose::Screenshot, |_, cx| {
        act(cx, |desktop| desktop.withdraw_selection(TrayAction::Region));
    });

    assert!(stage.selection.is_none());
    assert_eq!(stage.overlays(), 0);
    assert_eq!(stage.state(|state| state.work.clone()), Work::Idle);
}

/// The selection tool of macOS is a program of its own, which only a signal can end.
#[gpui_kit::test]
fn a_tool_without_overlays_hears_that_nobody_waits_for_it(cx: &mut TestAppContext) {
    let stage = Stage::begin(cx, SelectionPurpose::Screenshot);
    let (withdrawn, _watch) = stage.cx.update(notice_withdrawal);

    stage.cx.update(|cx| act(cx, |_| {}));
    assert_eq!(withdrawn.try_recv(), Err(mpsc::TryRecvError::Empty));

    stage
        .cx
        .update(|cx| act(cx, |desktop| desktop.withdraw_selection(TrayAction::Region)));
    assert_eq!(withdrawn.try_recv(), Err(mpsc::TryRecvError::Disconnected));

    // It was withdrawn before the tool has started.
    let (withdrawn, _watch) = stage.cx.update(notice_withdrawal);

    assert_eq!(withdrawn.try_recv(), Err(mpsc::TryRecvError::Disconnected));
}

/// What of `ShareR` is on the screen when a capture is asked for.
#[derive(Clone, Copy, Debug)]
enum Sight {
    Nothing,
    TrayClick,
    TrayMenu,
    Slip,
    Window,
    FullScreen,
    /// The menu was opened later, but it is gone first.
    WindowAndTrayMenu,
}

impl Sight {
    fn appear(self, cx: &mut TestAppContext) {
        match self {
            Self::Nothing => {}

            Self::TrayClick | Self::TrayMenu => {
                let (tray, events) = async_channel::unbounded();
                let event = if matches!(self, Self::TrayClick) {
                    DesktopEvent::TrayClick(TrayClick::Released)
                } else {
                    DesktopEvent::TrayMenu(TrayAction::Region)
                };

                cx.update(|cx| forward(cx, events, |event| event));
                tray.try_send(event).unwrap();
            }

            Self::Slip => {
                cx.update(|cx| act(cx, |desktop| finish_capture(desktop, None, "")));
                cx.spawn(async move |cx| show_slip(&mut cx.clone()).await)
                    .detach();
            }

            Self::Window => {
                cx.spawn(async move |cx| open_window(false, &mut cx.clone()).await)
                    .detach();
            }

            Self::FullScreen => {
                Self::Window.appear(cx);
                cx.update_window(cx.windows()[0], |_, window, _| window.toggle_fullscreen())
                    .unwrap();
            }

            Self::WindowAndTrayMenu => {
                Self::Window.appear(cx);
                Self::TrayMenu.appear(cx);
            }
        }

        cx.run_until_parked();
    }

    const fn windows(self) -> usize {
        match self {
            Self::Nothing | Self::TrayClick | Self::TrayMenu => 0,
            Self::Slip | Self::Window | Self::FullScreen | Self::WindowAndTrayMenu => 1,
        }
    }
}

#[gpui_kit::test]
fn nothing_of_sharer_is_left_when_the_desktop_is_frozen(cx: &mut TestAppContext) {
    // Compositors of X11 fade a slip and a menu, but not a window that asks them not to.
    let sights = [
        // A shortcut takes the moment in which it was pressed.
        (Sight::Nothing, Duration::ZERO, Duration::ZERO),
        (Sight::TrayClick, CAPTURE_HIDE_DELAY, CAPTURE_HIDE_DELAY),
        (Sight::TrayMenu, CAPTURE_HIDE_DELAY, MENU_FADE.on_x11),
        (Sight::Slip, CLOSE_ANIMATION, SLIP_FADE.on_x11),
        (Sight::Window, CAPTURE_HIDE_DELAY, CAPTURE_HIDE_DELAY),
        (Sight::FullScreen, CLOSE_ANIMATION, CLOSE_ANIMATION),
        (
            Sight::WindowAndTrayMenu,
            CAPTURE_HIDE_DELAY,
            MENU_FADE.on_x11,
        ),
    ];

    for (sight, delay, compositor) in sights
        .into_iter()
        .flat_map(|(sight, usual, on_x11)| [(sight, usual, "Wayland"), (sight, on_x11, "X11")])
    {
        let test = cx.update(|cx| {
            ui::init(cx);

            let test = TestDesktop::start(cx, |_| {});

            cx.global_mut::<Shell>().afterglow = Afterglow::under(compositor);
            test
        });

        sight.appear(cx);
        assert_eq!(cx.windows().len(), sight.windows(), "{sight:?}");
        let (gone, left) = async_channel::bounded::<()>(1);

        cx.spawn(async move |cx| {
            leave_the_screen(Absence::Picture, &mut cx.clone()).await;
            gone.try_send(()).unwrap();
        })
        .detach();
        cx.run_until_parked();

        for window in cx.windows() {
            draw(window, cx);
            assert!(is_empty(window, cx), "{sight:?}");
        }

        if !delay.is_zero() {
            cx.executor().advance_clock(delay.saturating_sub(INSTANT));
            cx.run_until_parked();
            assert!(left.try_recv().is_err(), "{sight:?}");
            cx.executor().advance_clock(INSTANT);
            cx.run_until_parked();
        }

        assert!(left.try_recv().is_ok(), "{sight:?}");

        close_windows(cx);
        drop(test);
    }
}

/// Everybody finds it where they have put it, and it is not in the picture.
#[gpui_kit::test]
fn a_minimized_window_stays_minimized_during_a_capture(cx: &mut TestAppContext) {
    let _test = cx.update(|cx| {
        ui::init(cx);

        TestDesktop::start(cx, |_| {})
    });

    Sight::Window.appear(cx);
    cx.simulate_window_visibility_change(cx.windows()[0], WindowVisibility::Hidden);
    let left = leaving(Absence::Picture, cx);

    cx.run_until_parked();
    assert_eq!(left.try_recv(), Ok(false), "nothing has to fade away");
    assert_eq!(cx.windows().len(), 1);
    assert!(cx.read_global(|shell: &Shell, _| matches!(shell.window, MainWindow::Open(_))));
}

/// Let a capture take everything off the screen, and tell what it learns about the window.
fn leaving(absence: Absence, cx: &TestAppContext) -> async_channel::Receiver<bool> {
    let (gone, left) = async_channel::bounded(1);

    cx.spawn(async move |cx| {
        let has_window_come = leave_the_screen(absence, &mut cx.clone()).await;

        gone.try_send(has_window_come).unwrap();
    })
    .detach();

    left
}

#[gpui_kit::test]
fn a_capture_waits_for_what_is_about_to_open_and_takes_it_away(cx: &mut TestAppContext) {
    for is_slip in [false, true] {
        let test = cx.update(|cx| {
            ui::init(cx);

            TestDesktop::start(cx, |_| {})
        });

        if is_slip {
            cx.update(|cx| act(cx, |desktop| finish_capture(desktop, None, "")));
        }

        // A window needs a while, and the capture is asked for in the middle of that.
        cx.spawn(async move |cx| {
            let mut cx = cx.clone();

            if is_slip {
                show_slip(&mut cx).await;
            } else {
                present_window(true, &mut cx).await;
            }
        })
        .detach();
        let left = leaving(Absence::Picture, cx);

        cx.run_until_parked();
        assert_eq!(cx.windows().is_empty(), is_slip);

        for window in cx.windows() {
            draw(window, cx);
            assert!(is_empty(window, cx));
        }

        assert!(left.try_recv().is_err(), "it has not faded away yet");
        cx.executor().advance_clock(CLOSE_ANIMATION);
        cx.run_until_parked();
        // Only the window has to come back afterwards.
        assert_eq!(left.try_recv(), Ok(!is_slip));
        close_windows(cx);
        drop(test);
    }
}

#[gpui_kit::test]
fn a_capture_waits_until_the_system_shows_an_open_window(cx: &mut TestAppContext) {
    let _test = cx.update(|cx| {
        ui::init(cx);

        TestDesktop::start(cx, |_| {})
    });

    Sight::Window.appear(cx);
    // It was asked for once more, and the window manager takes its time.
    let (arriving, arrival) = async_channel::bounded(1);

    cx.update(|cx| cx.global_mut::<Shell>().arrival = arrival);
    let left = leaving(Absence::Picture, cx);

    let window = cx.windows()[0];

    cx.run_until_parked();
    draw(window, cx);
    assert!(!is_empty(window, cx), "nobody can take it away yet");
    drop(arriving);
    cx.run_until_parked();
    draw(window, cx);
    assert!(is_empty(window, cx));
    cx.executor().advance_clock(CAPTURE_HIDE_DELAY);
    cx.run_until_parked();
    assert_eq!(left.try_recv(), Ok(true));
}

#[gpui_kit::test]
fn a_window_that_never_arrives_does_not_hold_up_a_capture(cx: &mut TestAppContext) {
    let (_arriving, arrival) = async_channel::bounded(1);
    let _test = cx.update(|cx| {
        ui::init(cx);
        let test = TestDesktop::start(cx, |_| {});

        let shell = cx.global_mut::<Shell>();

        shell.window = MainWindow::Opening;
        shell.arrival = arrival;
        test
    });
    let left = leaving(Absence::Picture, cx);

    cx.run_until_parked();
    cx.executor()
        .advance_clock(ARRIVAL_PATIENCE.saturating_sub(INSTANT));
    cx.run_until_parked();
    assert!(left.try_recv().is_err());
    cx.executor().advance_clock(INSTANT);
    cx.run_until_parked();
    assert_eq!(left.try_recv(), Ok(false));
}

fn open_main_window(cx: &mut TestAppContext) -> (TestDesktop, AnyWindowHandle) {
    let test = cx.update(|cx| {
        ui::init(cx);

        TestDesktop::start(cx, |_| {})
    });

    Sight::Window.appear(cx);

    (test, cx.windows()[0])
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Leave nothing for the next case.
fn close_windows(cx: &mut TestAppContext) {
    for window in cx.windows() {
        cx.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
    }

    cx.run_until_parked();
}

fn is_empty(window: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
    cx.update_window(window, |_, window, _| {
        window.try_find("main-window").is_none()
    })
    .unwrap()
}

/// Nobody could open it in the same place again, or as the same tile between the others.
#[gpui_kit::test]
fn a_window_stays_and_is_empty_in_a_picture(cx: &mut TestAppContext) {
    let tiling = gpui_kit::Tiling::default();

    for frame in [Decorations::Server, Decorations::Client { tiling }] {
        let (_test, window) = open_main_window(cx);

        cx.simulate_window_decorations_change(window, frame);
        cx.run_until_parked();
        draw(window, cx);
        assert!(!is_empty(window, cx));

        let focus = cx
            .update_window(window, |_, window, cx| window.focused(cx))
            .unwrap();
        let left = leaving(Absence::Picture, cx);

        cx.run_until_parked();
        assert!(focus.is_some());
        // The picture waits for the frame without the window, and until everybody has seen it.
        cx.executor()
            .advance_clock(CAPTURE_HIDE_DELAY.saturating_sub(INSTANT));
        cx.run_until_parked();
        draw(window, cx);
        assert!(is_empty(window, cx));
        cx.executor()
            .advance_clock(CAPTURE_HIDE_DELAY.saturating_sub(INSTANT));
        cx.run_until_parked();
        assert!(left.try_recv().is_err());
        cx.executor().advance_clock(INSTANT);
        cx.run_until_parked();
        assert_eq!(left.try_recv(), Ok(false));

        cx.spawn(async move |cx| restore_window(&mut cx.clone()).await)
            .detach();
        cx.run_until_parked();
        draw(window, cx);
        assert_eq!(cx.windows(), [window]);
        assert!(!is_empty(window, cx));
        assert!(cx.read_global(|shell: &Shell, _| matches!(shell.window, MainWindow::Open(_))));

        let found = cx
            .update_window(window, |_, window, cx| window.focused(cx))
            .unwrap();

        assert_eq!(found, focus);
        close_windows(cx);
    }
}

/// An empty window that has the keyboard would swallow what somebody types for the recording.
#[gpui_kit::test]
fn only_a_window_behind_others_stays_during_a_recording(cx: &mut TestAppContext) {
    for (absence, standing, is_fullscreen, stays) in [
        (Absence::Picture, Standing::InFront, false, true),
        // Behind an empty one in full screen many compositors show black instead of the desktop.
        (Absence::Picture, Standing::InFront, true, false),
        (Absence::Picture, Standing::Behind, true, true),
        (Absence::Recording, Standing::InFront, false, false),
        (Absence::Recording, Standing::Behind, false, true),
        (Absence::Farewell, Standing::InFront, false, false),
        (Absence::Farewell, Standing::Behind, false, false),
    ] {
        let (_test, window) = open_main_window(cx);

        if standing == Standing::Behind {
            VisualTestContext::from_window(window, cx).deactivate_window();
        }

        if is_fullscreen {
            cx.update_window(window, |_, window, _| window.toggle_fullscreen())
                .unwrap();
        }

        let _left = leaving(absence, cx);

        cx.run_until_parked();
        assert_eq!(
            cx.windows().contains(&window),
            stays,
            "{absence:?}, {standing:?}, full screen: {is_fullscreen}"
        );

        close_windows(cx);
    }
}

/// Where the keyboard follows the pointer, a pointer on its way must not bring the window.
#[gpui_kit::test]
fn an_empty_window_shows_itself_during_a_recording_only_for_a_key(cx: &mut TestAppContext) {
    let (_test, window) = open_main_window(cx);

    VisualTestContext::from_window(window, cx).deactivate_window();
    let _left = leaving(Absence::Recording, cx);

    cx.run_until_parked();
    draw(window, cx);
    assert!(is_empty(window, cx));
    cx.update(|cx| {
        act(cx, |desktop| {
            desktop.state.work = Work::Recording(RecordingWork {
                started: Instant::now(),
                limit: Duration::from_secs(60),
                size: None,
                uploads: false,
            });
        });
    });
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    draw(window, cx);
    assert!(is_empty(window, cx));
    cx.simulate_keystrokes(window, "a");
    draw(window, cx);
    assert!(!is_empty(window, cx));
    cx.update(|cx| {
        assert_eq!(desktop(cx).read(cx).state.window, WindowPresence::Shown);
    });
}

#[gpui_kit::test]
fn a_window_in_full_screen_is_closed_and_comes_back_in_full_screen(cx: &mut TestAppContext) {
    let (_test, window) = open_main_window(cx);
    let is_fullscreen = |window: AnyWindowHandle, cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, _| window.is_fullscreen())
            .unwrap()
    };

    cx.update_window(window, |_, window, _| window.toggle_fullscreen())
        .unwrap();
    let _left = leaving(Absence::Picture, cx);

    cx.run_until_parked();
    assert!(!cx.windows().contains(&window));

    for is_large in [true, false] {
        cx.spawn(async move |cx| present_window(true, &mut cx.clone()).await)
            .detach();
        cx.run_until_parked();

        let window = cx.windows()[0];

        assert_eq!(is_fullscreen(window, cx), is_large);
        // Whoever closes it gets a new one, and not the old one back.
        cx.spawn(async move |cx| close_window(&mut cx.clone()))
            .detach();
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 0);
    }
}

/// The only display goes to sleep or is unplugged, and with it goes the recording.
///
/// The window was closed for the recording. Returns the display.
fn recorded_until_the_display_went_away(cx: &mut TestAppContext) -> (TestDesktop, DisplayId) {
    let (test, _) = open_main_window(cx);
    let display = cx.update(|cx| cx.displays()[0].id());
    let left = leaving(Absence::Recording, cx);

    cx.run_until_parked();
    cx.executor().advance_clock(CLOSE_ANIMATION);
    cx.run_until_parked();
    assert!(left.try_recv().is_ok());
    cx.simulate_display_removed(display);
    come_back(cx);
    assert_eq!(cx.windows(), [], "there is no place for a window");

    (test, display)
}

fn come_back(cx: &mut TestAppContext) {
    cx.spawn(async move |cx| restore_window(&mut cx.clone()).await)
        .detach();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_closed_window_comes_back_as_soon_as_there_is_a_display(cx: &mut TestAppContext) {
    let (_test, display) = recorded_until_the_display_went_away(cx);

    // The controller and the end of a selection can both ask for it.
    come_back(cx);
    cx.simulate_display_added(display, None);
    cx.run_until_parked();

    let windows = cx.windows();

    assert_eq!(windows.len(), 1);
    // Whatever happens to the displays later has nothing to do with it.
    cx.spawn(async move |cx| close_window(&mut cx.clone()))
        .detach();
    cx.run_until_parked();
    cx.simulate_display_removed(display);
    cx.simulate_display_added(display, None);
    cx.run_until_parked();
    assert_eq!(cx.windows(), []);
}

#[gpui_kit::test]
fn whoever_asks_for_the_window_does_not_wait_for_a_display(cx: &mut TestAppContext) {
    let (_test, display) = recorded_until_the_display_went_away(cx);

    cx.spawn(async move |cx| present_window(true, &mut cx.clone()).await)
        .detach();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);

    // It was closed again, so nothing is left to wait for, and no capture brings it back.
    cx.spawn(async move |cx| close_window(&mut cx.clone()))
        .detach();
    cx.run_until_parked();
    let left = leaving(Absence::Recording, cx);

    cx.executor().advance_clock(CLOSE_ANIMATION);
    cx.run_until_parked();
    assert_eq!(left.try_recv(), Ok(false));
    cx.simulate_display_added(display, None);
    cx.run_until_parked();
    assert_eq!(cx.windows(), []);
}

/// A command has started `ShareR` for a recording, and only its end brings the first window.
#[gpui_kit::test]
fn a_window_that_was_never_open_waits_for_a_display_as_well(cx: &mut TestAppContext) {
    for is_captured in [false, true] {
        let _test = cx.update(|cx| {
            ui::init(cx);

            TestDesktop::start(cx, |_| {})
        });
        let display = cx.update(|cx| cx.displays()[0].id());

        cx.simulate_display_removed(display);
        cx.spawn(async move |cx| perform(Effect::OfferWindow, &mut cx.clone()).await)
            .detach();
        cx.run_until_parked();
        assert_eq!(cx.windows(), [], "there is no place for a window");

        if is_captured {
            let left = leaving(Absence::Picture, cx);

            cx.run_until_parked();
            assert_eq!(left.try_recv(), Ok(true), "it has to come back afterwards");
        }

        cx.simulate_display_added(display, None);
        cx.run_until_parked();
        assert_eq!(cx.windows().is_empty(), is_captured);

        // The end of the capture asks for it. Otherwise it is there already.
        come_back(cx);
        assert_eq!(cx.windows().len(), 1);
        close_windows(cx);
    }
}

/// Otherwise the window would be in the picture, or would not come back any more.
#[gpui_kit::test]
fn a_capture_takes_care_of_a_window_that_waits_for_a_display(cx: &mut TestAppContext) {
    let (_test, display) = recorded_until_the_display_went_away(cx);
    let left = leaving(Absence::Recording, cx);

    cx.executor().advance_clock(CLOSE_ANIMATION);
    cx.run_until_parked();
    assert_eq!(left.try_recv(), Ok(true), "it has to come back afterwards");
    cx.simulate_display_added(display, None);
    cx.run_until_parked();
    assert_eq!(cx.windows(), []);

    // The displays can also come back just before the capture begins with its work.
    cx.simulate_display_removed(display);
    come_back(cx);
    cx.update(|cx| {
        act(cx, |desktop| {
            desktop.state.work = Work::Selecting(SelectionPurpose::Recording);
        });
    });
    cx.simulate_display_added(display, None);
    cx.run_until_parked();
    assert_eq!(cx.windows(), []);

    let left = leaving(Absence::Recording, cx);

    cx.run_until_parked();
    assert_eq!(left.try_recv(), Ok(true));
}

/// Somebody who works with another program calls for a capture, and gets the keyboard back.
#[gpui_kit::test]
fn only_a_window_that_was_in_use_comes_back_with_the_keyboard(cx: &mut TestAppContext) {
    for is_in_use in [true, false] {
        let (_test, window) = open_main_window(cx);

        draw(window, cx);

        if !is_in_use {
            VisualTestContext::from_window(window, cx).deactivate_window();
        }

        Sight::TrayMenu.appear(cx);

        let request = cx.update(|cx| {
            let desktop = desktop(cx).read(cx);

            assert!(matches!(desktop.state.work, Work::Selecting(_)));
            desktop.state.window
        });

        assert_eq!(
            request,
            if is_in_use {
                WindowPresence::Shown
            } else {
                WindowPresence::Behind
            }
        );
        let _left = leaving(Absence::Picture, cx);

        cx.run_until_parked();
        cx.update(|cx| act(cx, |desktop| desktop.state.work = Work::Idle));
        cx.spawn(async move |cx| restore_window(&mut cx.clone()).await)
            .detach();
        cx.run_until_parked();
        draw(window, cx);
        assert!(!is_empty(window, cx), "it is back either way");
        cx.update(|cx| {
            assert_eq!(cx.active_window() == Some(window), is_in_use);
            assert_eq!(desktop(cx).read(cx).state.window, request);

            // Only the window behind another one needs a slip for the result.
            act(cx, |desktop| finish_capture(desktop, None, ""));
            assert_eq!(desktop(cx).read(cx).state.slip.is_some(), !is_in_use);
        });
        close_windows(cx);
    }
}

/// An upload takes long enough to go on with something else, over the open window.
#[gpui_kit::test]
fn whoever_works_elsewhere_hears_how_an_upload_ends(cx: &mut TestAppContext) {
    for is_in_use in [true, false] {
        let (_test, window) = open_main_window(cx);
        let (worker, results) = async_channel::unbounded();

        cx.update(|cx| {
            forward(cx, results, DesktopEvent::Job);
            act(cx, |desktop| {
                desktop.state.work = Work::Uploading(UploadWork::default());
            });
        });

        if !is_in_use {
            VisualTestContext::from_window(window, cx).deactivate_window();
        }

        worker
            .try_send(JobResult::Error {
                failure: Failure::new(FailureStage::Upload, "the host does not answer"),
                payload: None,
            })
            .unwrap();
        cx.run_until_parked();

        cx.update(|cx| {
            let state = &desktop(cx).read(cx).state;

            assert_eq!(state.work, Work::Idle);
            assert_eq!(
                state.slip.as_deref(),
                (!is_in_use).then_some(&Slip::Failure)
            );
        });
        close_windows(cx);
    }
}

#[test]
fn a_picture_only_flies_to_a_window_that_can_be_seen() {
    let place = Some((40, 30));

    assert_eq!(visible_place(Standing::InFront, place), place);
    assert_eq!(visible_place(Standing::Behind, place), None);
}
