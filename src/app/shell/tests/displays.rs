//! What waits for a display while there is none. Only a compositor on Linux needs that.

use gpui_kit::DisplayId;

use super::*;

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

/// The window opens for news, and somebody asks for it before its first frame.
#[gpui_kit::test]
fn whoever_asks_for_a_window_that_is_opening_gets_it_in_front(cx: &mut TestAppContext) {
    for (asks, is_awaited) in [
        ([false, false], false),
        ([false, true], true),
        ([true, false], true),
    ] {
        let _test = cx.update(|cx| {
            ui::init(cx);

            TestDesktop::start(cx, |_| {})
        });

        for is_asked in asks {
            cx.spawn(async move |cx| present_window(is_asked, &mut cx.clone()).await)
                .detach();
        }

        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        cx.read_global(|shell: &Shell, _| assert_eq!(shell.is_awaited, is_awaited, "{asks:?}"));
        close_windows(cx);
    }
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

/// A compositor closes a slip without a display at once, as if somebody had read it.
#[gpui_kit::test]
fn a_failure_without_a_display_is_told_in_the_window_later(cx: &mut TestAppContext) {
    let _test = cx.update(|cx| {
        ui::init(cx);

        TestDesktop::start(cx, |_| {})
    });
    let display = cx.update(|cx| cx.displays()[0].id());

    cx.simulate_display_removed(display);
    cx.update(|cx| {
        act(cx, |desktop| {
            desktop.state.work = Work::Uploading(UploadWork::default());
            desktop.handle(DesktopEvent::Job(refused_upload()), Instant::now());
        });
        assert_eq!(take_effects(cx), ["ShowSlip"]);
    });

    for (effect, follows) in [
        (Effect::ShowSlip, vec!["CloseSlip", "OfferWindow"]),
        (Effect::OfferWindow, vec![]),
    ] {
        cx.spawn(async move |cx| perform(effect, &mut cx.clone()).await)
            .detach();
        cx.run_until_parked();
        assert_eq!(cx.windows(), [], "there is no place for a window");
        assert_eq!(cx.update(|cx| take_effects(cx)), follows);
    }

    cx.simulate_display_added(display, None);
    cx.run_until_parked();
    assert!(cx.read_global(|shell: &Shell, _| matches!(shell.window, MainWindow::Open(_))));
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
