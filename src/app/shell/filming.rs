//! What the desktop shows of a running recording: a line and a slip.

use std::time::Duration;

use gpui_kit::{App, AsyncApp, SharedString, WindowOptions};
use sharer::capture::{CapturedScreen, DesktopRegion};

use super::{Hiding, MainWindow, Shell, act, put_back, was_behind};
use crate::{
    app::{native::RecordingFrame, slip::Slip},
    ui,
};

/// Until the keyboard is with another program. A screen reader stops speaking when it gets it.
const HANDOVER: Duration = Duration::from_millis(500);

/// The region that is being recorded.
#[derive(Debug)]
pub(super) struct Filmed {
    region: DesktopRegion,
    /// Some desktops cannot show one.
    frame: Option<RecordingFrame>,
}

/// Draw a line around the region that is about to be recorded.
pub(super) async fn frame(
    screens: &[CapturedScreen],
    screen: usize,
    region: DesktopRegion,
    cx: &mut AsyncApp,
) {
    let native = cx.read_global(|shell: &Shell, _| shell.native.clone());
    let frame = native.frame(screens, screen, region, cx).await;

    cx.update_global(|shell: &mut Shell, _| shell.filmed = Some(Filmed { region, frame }));
}

/// Take the line off the screen, unless something is still recorded.
pub(super) fn take_the_frame_away(cx: &mut AsyncApp) {
    let filmed =
        cx.update_global(|shell: &mut Shell, _| shell.filmed.take_if(|_| !shell.is_recording));

    if let Some(frame) = filmed.and_then(|filmed| filmed.frame) {
        frame.remove(cx);
    }
}

/// Where the slip opens, or `None` if there is no place for it.
pub(super) fn slip_options(cx: &App) -> Option<WindowOptions> {
    // A compositor closes a slip without a display at once, as if somebody had read it.
    // macOS may list none while the display sleeps, but there the slip stays.
    if cfg!(target_os = "linux") && cx.displays().is_empty() {
        return None;
    }

    let shell = cx.global::<Shell>();
    let card = ui::slip::card_size(cx);
    let slip = shell.desktop.read(cx).state.slip.as_deref();
    let beside = shell.filmed.as_ref().and_then(|filmed| {
        shell
            .native
            .slip_beside(card, filmed.region, filmed.frame.as_ref(), cx)
    });

    // The recording would show how to end it. Any other news is worth more than a clean corner.
    if shell.filmed.is_some() && matches!(slip, Some(Slip::Recording)) {
        return beside;
    }

    Some(beside.unwrap_or_else(|| shell.native.slip_options(card, cx)))
}

/// What the overlays say in place of a window that would be in the recording.
///
/// Everywhere else than on Linux a slip does, because the systems leave it out of the recording.
pub(super) fn farewell(shell: &Shell, cx: &App) -> Option<SharedString> {
    let is_mute = !matches!(shell.window, MainWindow::Hidden(_, Hiding::Withdrawn(_)));

    (cfg!(target_os = "linux") && is_mute)
        .then(|| ui::words::recording_runs(shell.desktop.read(cx)))
}

/// Let the hidden main window say that a recording runs.
///
/// Nothing on the screen does, and an announcement is not in the recording.
pub(super) async fn tell_unseen(cx: &mut AsyncApp) {
    cx.background_executor().timer(HANDOVER).await;

    let hidden = cx.read_global(|shell: &Shell, _| match shell.window {
        MainWindow::Hidden(handle, Hiding::Withdrawn(_)) if shell.is_recording => Some(handle),
        _ => None,
    });

    if let Some(handle) = hidden {
        let _ = handle.update(cx, |_, window, cx| ui::tell_of_recording(window, cx));
    }
}

/// Bring the window back during a recording, unless it covers what is recorded.
///
/// The result brings it back otherwise.
pub(super) fn stand_beside(region: DesktopRegion, cx: &mut AsyncApp) {
    let is_clear =
        |hiding: &Hiding| matches!(hiding, Hiding::Withdrawn(window) if !window.covers(region));
    let is_back = put_back(cx, is_clear);
    let is_behind = was_behind(cx);

    cx.update(|cx| {
        act(cx, |desktop| {
            match (is_back, is_behind) {
                (true, true) => desktop.window_put_back(),
                (true, false) => desktop.window_shown(),
                (false, _) => {}
            }

            desktop.tell_of_recording();
        });
    });
}
