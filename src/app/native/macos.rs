//! `AppKit` calls for what gpui has no function of its own.
//!
//! `AppKit` calls the window delegate, which needs the application, before it returns.
//! Callers must therefore not hold a borrow of the application.

mod frame;
mod keyboard;

use anyhow::{Context as _, Result};
use gpui_kit::{
    App, Application, AsyncApp, Bounds, Pixels, Point, QuitMode, Size, Window, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, WindowingRequest,
};
use num_traits::ToPrimitive as _;
use objc2::{MainThreadMarker, Message as _, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSScreen, NSView, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowNumberListOptions, NSWindowOrderingMode,
    NSWindowSharingType, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{
    CFOptionFlags, CFString, CFUserNotification, kCFUserNotificationCautionAlertLevel,
    kCFUserNotificationDefaultResponse, kCFUserNotificationStopAlertLevel,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use sharer::capture::{CapturedScreen, DesktopRegion};

use super::{OverlayPlacement, PhysicalBounds, SlipFrame, slip_beside_the_taskbar};
use crate::{
    app::rescue::Message,
    cli::RendererPreference,
    ui::{Legibility, selection::RegionOverlay},
};

pub(in crate::app) use self::{frame::RecordingFrame, keyboard::KeyboardWatch};

/// Metal has no software device.
pub(super) const CAN_FORCE_SOFTWARE: bool = false;

/// "Increase contrast" in the accessibility settings. macOS has no text size for all programs.
pub(super) fn legibility(_cx: &App) -> Legibility {
    let workspace = NSWorkspace::sharedWorkspace();

    Legibility {
        is_high_contrast: workspace.accessibilityDisplayShouldIncreaseContrast(),
        ..Legibility::default()
    }
}

/// Create the application.
#[expect(
    clippy::unnecessary_wraps,
    reason = "other platforms may have no display server"
)]
pub(in crate::app) fn application(_renderer: RendererPreference) -> Result<Application> {
    // "Headless" is only the name: windows open as usual, but the application lives in the
    // menu bar and never shows up in the Dock.
    Ok(gpui_kit::application()
        .with_windowing(WindowingRequest::Headless)
        .with_quit_mode(QuitMode::Explicit))
}

/// Show the panel with the name and version from the application bundle.
pub(in crate::app) fn show_about() {
    // Tasks of the foreground always run on the main thread.
    if let Some(main_thread) = MainThreadMarker::new() {
        NSApplication::sharedApplication(main_thread).orderFrontStandardAboutPanel(None);
    }
}

/// Show a message and wait until it was read.
///
/// The system draws it in a process of its own, even before the event loop has begun.
/// Nothing calls back into the application while this waits.
#[expect(
    unsafe_code,
    reason = "Core Foundation offers this only as a C function"
)]
pub(in crate::app) fn show_message(message: &Message) -> Option<bool> {
    let title = CFString::from_str(&message.title);
    let text = CFString::from_str(&message.text);
    let remedy = message.remedy.map(CFString::from_str);
    let quit = remedy.is_some().then(|| CFString::from_str("Quit"));
    let level = if message.remedy.is_some() {
        kCFUserNotificationCautionAlertLevel
    } else {
        kCFUserNotificationStopAlertLevel
    };
    let mut response: CFOptionFlags = 0;

    // SAFETY: every text and the place for the answer outlive the call. All that is left out
    // here may be NULL in C.
    let failure = unsafe {
        CFUserNotification::display_alert(
            0.,
            level,
            None,
            None,
            None,
            Some(&title),
            Some(&text),
            remedy.as_deref(),
            quit.as_deref(),
            None,
            &raw mut response,
        )
    };

    // The lowest two bits name the button.
    (failure == 0).then_some(response & 0b11 == kCFUserNotificationDefaultResponse)
}

/// Access to the window system.
#[derive(Clone, Debug)]
pub(in crate::app) struct Native;

/// The overlay never takes the keyboard from the active application for good.
#[derive(Clone, Copy, Debug)]
pub(super) enum PreviousFocus {}

impl Native {
    pub(in crate::app) const fn new(_cx: &App) -> Self {
        Self
    }

    /// macOS draws the frame and the shadow itself, so no margin has to be transparent.
    #[expect(clippy::unused_self, reason = "other platforms have to ask")]
    pub(in crate::app) const fn can_blend(&self) -> bool {
        false
    }

    #[expect(clippy::unused_self, reason = "other platforms have to ask")]
    pub(in crate::app) const fn slip_frame(&self) -> SlipFrame {
        SlipFrame::Native
    }

    /// A window for a small card in the corner of the desktop.
    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(in crate::app) fn slip_options(&self, card: Size<Pixels>, cx: &App) -> WindowOptions {
        slip_beside_the_taskbar(card, cx)
    }

    /// The same for a slip that no recording may show. The recorder leaves out all of `ShareR`.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "other platforms have to find a place"
    )]
    pub(in crate::app) fn slip_beside(
        &self,
        card: Size<Pixels>,
        _region: DesktopRegion,
        _frame: Option<&RecordingFrame>,
        cx: &App,
    ) -> Option<WindowOptions> {
        Some(self.slip_options(card, cx))
    }

    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(in crate::app) fn window(&self, window: &Window) -> Option<NativeWindow> {
        view(window)?.window().map(NativeWindow)
    }

    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(super) const fn focused_window(&self) -> Option<PreviousFocus> {
        None
    }

    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(super) const fn restore_focus(&self, previous: PreviousFocus) {
        match previous {}
    }

    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(super) fn plan_overlays(
        &self,
        screens: &[CapturedScreen],
        cx: &App,
    ) -> Result<Vec<OverlayPlacement>> {
        anyhow::ensure!(screens.len() == 1, "only one display can be selected from");
        let display = cx.primary_display().context("no display is connected")?;

        Ok(vec![OverlayPlacement {
            screen: 0,
            options: WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Point::default(),
                    display.bounds().size,
                ))),
                display_id: Some(display.id()),
                titlebar: None,
                kind: WindowKind::PopUp,
                // It would appear with a title bar and rounded corners first.
                show: false,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                inactive_frame_interval: None,
                low_power_frame_interval: None,
                ..WindowOptions::default()
            },
            takes_focus: true,
            physical: PhysicalBounds::default(),
        }])
    }

    #[expect(clippy::unused_self, reason = "only some compositors need another way")]
    pub(super) const fn fallback_overlay(
        &self,
        _error: &anyhow::Error,
        _cx: &App,
    ) -> Option<OverlayPlacement> {
        None
    }

    /// Turn the panel into a plain sheet over the whole display, and show it.
    #[expect(
        clippy::unused_async,
        reason = "other platforms have to wait for the window system"
    )]
    pub(super) async fn settle_overlay(
        &self,
        overlay: WindowHandle<RegionOverlay>,
        _physical: PhysicalBounds,
        _takes_focus: bool,
        cx: &mut AsyncApp,
    ) {
        let Ok(Some(view)) = overlay.update(cx, |_, window, _| view(window)) else {
            return;
        };
        let Some(panel) = view.window() else {
            return;
        };

        panel.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
        panel.setHasShadow(false);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        stay_on_every_space(&panel);

        // The first screen is the one with the menu bar, which is what gpui calls primary.
        if let Some(screen) =
            MainThreadMarker::new().and_then(|marker| NSScreen::screens(marker).firstObject())
        {
            panel.setFrame_display(screen.frame(), true);
        }

        view.setNeedsDisplay(true);
        panel.makeKeyAndOrderFront(None);
        // Changing the style took the keyboard away from the view.
        panel.makeFirstResponder(Some(&view));
    }
}

/// A window of this application.
#[derive(Debug)]
pub(in crate::app) struct NativeWindow(Retained<NSWindow>);

impl NativeWindow {
    /// What gpui says is right here.
    #[expect(clippy::unused_self, reason = "X11 has to be asked")]
    pub(in crate::app) const fn corner(&self, _scale: f32) -> Option<Point<Pixels>> {
        None
    }

    /// The system goes to the desktop of a window that it is told to show.
    #[expect(clippy::unused_self, reason = "window managers of X11 do not")]
    pub(in crate::app) const fn come_here(&self, _is_asked: bool) {}

    /// What gpui says is right here.
    #[expect(clippy::unused_self, reason = "X11 has to be asked")]
    pub(in crate::app) const fn has_keyboard(&self) -> Option<bool> {
        None
    }

    /// A new window stands where it was told to.
    #[expect(clippy::unused_self, reason = "window managers of X11 choose a place")]
    pub(in crate::app) const fn settle(&self, _place: WindowBounds, _scale: f32) {}

    /// Whether the window is on the space that the user looks at.
    ///
    /// It stays visible for macOS while another space covers it.
    /// A program that fills the screen has a space of its own.
    pub(in crate::app) fn is_on_screen(&self) -> bool {
        self.0.isVisible() && !self.0.isMiniaturized() && self.0.isOnActiveSpace()
    }

    /// Show a slip on every space, and keep it out of a running recording.
    pub(in crate::app) fn float(&self, is_recording: bool) {
        stay_on_every_space(&self.0);

        self.shield(is_recording);
        // ShareR is not the active application, and must not become it.
        self.0.orderFrontRegardless();
    }

    /// Keep the window out of every picture and recording, or let it appear there again.
    pub(in crate::app) fn shield(&self, is_shielded: bool) {
        self.0.setSharingType(if is_shielded {
            NSWindowSharingType::None
        } else {
            NSWindowSharingType::ReadOnly
        });
    }

    /// Take the window off the screen until [`HiddenWindow::show`].
    ///
    /// macOS itself remembers the smaller place of a zoomed window.
    pub(in crate::app) fn hide(self, _smaller_place: Option<Bounds<Pixels>>) -> HiddenWindow {
        let in_front = windows_in_front_of(self.0.windowNumber(), windows_from_the_front());

        self.0.orderOut(None);

        HiddenWindow {
            window: self.0,
            in_front,
        }
    }
}

/// A window that is off the screen but keeps everything it holds.
#[derive(Debug)]
pub(in crate::app) struct HiddenWindow {
    window: Retained<NSWindow>,
    /// The numbers of the windows in front of it, with the nearest one first.
    ///
    /// They belong to any program. Nothing if macOS did not show the window when it was hidden.
    in_front: Option<Vec<isize>>,
}

impl HiddenWindow {
    /// Screenshots of a region come from macOS itself, so nobody asks where the window was.
    #[expect(clippy::unused_self, reason = "other platforms know the place")]
    pub(in crate::app) const fn position(&self) -> Option<(i32, i32)> {
        None
    }

    /// The whole window, in points from the upper left corner of the menu bar.
    pub(super) fn bounds(&self) -> Option<PhysicalBounds> {
        let frame = self.window.frame();
        // AppKit counts upwards from the lower left corner of that display.
        let height = NSScreen::screens(MainThreadMarker::new()?)
            .firstObject()?
            .frame()
            .size
            .height;

        Some(PhysicalBounds {
            x: frame.origin.x.floor().to_i32()?,
            y: (height - frame.origin.y - frame.size.height)
                .floor()
                .to_i32()?,
            width: frame.size.width.ceil().to_u32()?,
            height: frame.size.height.ceil().to_u32()?,
        })
    }

    pub(in crate::app) fn show(self) {
        self.leave_the_dock();
        self.window.makeKeyAndOrderFront(None);
    }

    /// Show the window in its old place, without taking the keyboard from another one.
    pub(in crate::app) fn show_aside(self, _cx: &AsyncApp) {
        self.leave_the_dock();

        match old_place(self.in_front.as_deref(), &windows_from_the_front()) {
            OldPlace::Front => self.window.orderFrontRegardless(),

            OldPlace::Behind(number) => self
                .window
                .orderWindow_relativeTo(NSWindowOrderingMode::Below, number),

            OldPlace::Unknown => self.window.orderBack(None),
        }
    }

    /// The window may have been there when it was hidden.
    fn leave_the_dock(&self) {
        if self.window.isMiniaturized() {
            self.window.deminiaturize(None);
        }
    }
}

/// Where a window belongs when it comes back.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OldPlace {
    Front,
    Behind(isize),
    /// It must not cover the program that the user works with.
    Unknown,
}

/// Find the place between the windows that are still there.
///
/// Any of those in front may have been closed meanwhile.
fn old_place(in_front: Option<&[isize]>, windows: &[isize]) -> OldPlace {
    in_front.map_or(OldPlace::Unknown, |in_front| {
        in_front
            .iter()
            .find(|number| windows.contains(number))
            .map_or(OldPlace::Front, |number| OldPlace::Behind(*number))
    })
}

/// The windows in front of this one, with the nearest one first.
///
/// They include those that always are, like the menu bar. Below that is the first of the others.
fn windows_in_front_of(number: isize, mut windows: Vec<isize>) -> Option<Vec<isize>> {
    let place = windows.iter().position(|other| *other == number)?;

    windows.truncate(place);
    windows.reverse();

    Some(windows)
}

/// The numbers of all windows on the screen, of every program.
fn windows_from_the_front() -> Vec<isize> {
    MainThreadMarker::new()
        .and_then(|marker| {
            NSWindow::windowNumbersWithOptions(NSWindowNumberListOptions::AllApplications, marker)
        })
        .map_or_else(Vec::new, |numbers| {
            numbers.iter().map(|number| number.integerValue()).collect()
        })
}

fn stay_on_every_space(panel: &NSWindow) {
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    // A panel disappears with its application otherwise, and a shortcut does not
    // activate ShareR.
    panel.setHidesOnDeactivate(false);
}

#[expect(unsafe_code, reason = "the view is only available as a raw pointer")]
fn view(window: &Window) -> Option<Retained<NSView>> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };

    // SAFETY: gpui hands out the view of an open window, and windows only exist on the main
    // thread, where this runs.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };

    Some(view.retain())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_returns_behind_the_nearest_one_that_is_left() {
        let in_front = windows_in_front_of(4, vec![1, 2, 3, 4, 5]);

        assert_eq!(in_front.as_deref(), Some(&[3, 2, 1][..]));
        assert_eq!(
            old_place(in_front.as_deref(), &[1, 2, 3, 5]),
            OldPlace::Behind(3)
        );
        assert_eq!(
            old_place(in_front.as_deref(), &[1, 2, 5, 6]),
            OldPlace::Behind(2)
        );
        assert_eq!(old_place(in_front.as_deref(), &[5, 6]), OldPlace::Front);
    }

    #[test]
    fn a_window_that_nobody_saw_does_not_cover_others() {
        let in_front = windows_in_front_of(4, vec![1, 2, 3]);

        assert_eq!(in_front, None);
        assert_eq!(
            old_place(in_front.as_deref(), &[1, 2, 3]),
            OldPlace::Unknown
        );
        assert_eq!(
            old_place(
                Some(windows_in_front_of(1, vec![1, 2]).unwrap().as_slice()),
                &[2]
            ),
            OldPlace::Front
        );
    }
}
