//! Where the main window belongs, also when the system cannot tell.
//!
//! X11 knows where a maximized window is, but not where it was before.
//! Wayland knows no place at all, and only a new window shows what a compositor adds to a size.
//! Therefore the window is looked at whenever it has moved and stands still again.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, AsyncApp, Bounds, Pixels, Size, Task, WindowBounds};

use super::{MainWindow, Shell, wait_for_frames};
use crate::app::placement::Placement;

/// The window stands still when it has kept its place for this long.
///
/// Some systems tell only a little later that a window with another place is maximized.
const STANDSTILL: Duration = Duration::from_millis(300);

/// What is known about the place of the main window.
#[derive(Debug, Default)]
pub(super) struct Whereabouts {
    /// How large a new window should be, until it had the time to get there.
    asked_size: Option<Size<Pixels>>,
    /// How the window was when it last stood still without filling a display.
    resting: Option<Placement>,
    /// Waits until the window stands still.
    watch: Option<Task<()>>,
    /// The window filled a display when a capture closed it for a moment.
    pub was_fullscreen: bool,
}

impl Whereabouts {
    /// The window is about to open with these bounds. Returns the bounds that it opens with.
    pub(super) fn begin(
        &mut self,
        bounds: WindowBounds,
        placement: Option<Placement>,
    ) -> WindowBounds {
        self.asked_size = Some(bounds.get_bounds().size);
        self.resting = placement;

        if std::mem::take(&mut self.was_fullscreen) {
            WindowBounds::Fullscreen(bounds.get_bounds())
        } else {
            bounds
        }
    }

    /// Where the window belongs once nothing makes it larger any more.
    pub(super) fn smaller_place(&self) -> Option<Bounds<Pixels>> {
        self.resting.as_ref()?.smaller_place()
    }

    fn note(&mut self, placement: Placement) {
        if placement.is_resting() {
            // From now on another size means that somebody wants it.
            self.asked_size = None;
            self.resting = Some(placement.completed_by(self.resting.as_ref()));
        }
    }
}

/// Look at a new window once it has its size and its frame.
pub(super) fn watch_new_window(window: AnyWindowHandle, cx: &AsyncApp) {
    cx.spawn(async move |cx| {
        wait_for_frames(1, window, cx).await;
        cx.update(window_moved);
    })
    .detach();
}

/// The main window has another place or another size.
pub(crate) fn window_moved(cx: &mut App) {
    let watch = cx.spawn(async move |cx| {
        cx.background_executor().timer(STANDSTILL).await;
        cx.update(note_place);
    });

    // Whoever was waiting before does not have to any more.
    cx.global_mut::<Shell>().whereabouts.watch = Some(watch);
}

fn note_place(cx: &mut App) {
    if matches!(cx.global::<Shell>().window, MainWindow::Open(_))
        && let Some(placement) = present_placement(cx)
    {
        cx.global_mut::<Shell>().whereabouts.note(placement);
    }
}

/// Note where the window is before it goes away, so that it comes back there.
pub(super) fn remember_place(cx: &mut App) {
    if let Some(placement) = present_placement(cx) {
        let shell = cx.global::<Shell>();
        let placement = placement.completed_by(shell.whereabouts.resting.as_ref());

        shell.desktop.read(cx).remember_placement(placement);
    }
}

/// How the main window is now, as far as the system tells.
fn present_placement(cx: &mut App) -> Option<Placement> {
    let shell = cx.global::<Shell>();
    let (MainWindow::Open(window) | MainWindow::Hidden(window, _)) = shell.window else {
        return None;
    };
    let native = shell.native.clone();
    let asked = shell.whereabouts.asked_size;

    window
        .update(cx, |_, window, cx| {
            let corner = native
                .window(window)
                .and_then(|native| native.corner(window.scale_factor()));

            Placement::of(window, asked, corner, cx)
        })
        .ok()?
}
