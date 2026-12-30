//! Win32 calls for what gpui has no function of its own.
//!
//! `ShowWindow` and `SetWindowPos` run window procedures, which need the application.
//! Callers must therefore not hold a borrow of it.

mod clicks;
mod explorer;
mod frame;
mod keyboard;
mod legibility;

use std::{ffi::c_void, time::Duration};

use anyhow::{Context as _, Result};
use gpui_kit::{
    App, Application, AsyncApp, Bounds, DisplayId, Pixels, PlatformDisplay, Point, QuitMode, Size,
    Window, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use sharer::capture::{CapturedScreen, DesktopRegion};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWMWA_BORDER_COLOR, DWMWA_CLOAKED, DWMWA_COLOR_DEFAULT,
                DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE,
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWMWINDOWATTRIBUTE,
                DwmGetWindowAttribute, DwmSetWindowAttribute,
            },
            Gdi::{ClientToScreen, GetMonitorInfoW, HMONITOR, MONITORINFO},
        },
        UI::WindowsAndMessaging::{
            GW_HWNDPREV, GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindow, GetWindowLongW,
            GetWindowRect, HWND_TOPMOST, IDYES, IsIconic, IsWindow, IsWindowVisible, MB_ICONERROR,
            MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MESSAGEBOX_RESULT,
            MessageBoxW, SHOW_WINDOW_CMD, SW_HIDE, SW_SHOW, SW_SHOWNA, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageW,
            SetForegroundWindow, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
            WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_SHOWWINDOW, WS_EX_TOPMOST,
        },
    },
    core::{BOOL, HSTRING},
};

use super::{OverlayPlacement, PhysicalBounds, SlipFrame, match_displays, slip_beside_the_taskbar};
use crate::{app::rescue::Message, cli::RendererPreference, ui::selection::RegionOverlay};

use self::clicks::leave_the_keyboard;

pub(super) use self::legibility::legibility;
pub(in crate::app) use self::{
    explorer::select_in_explorer, frame::RecordingFrame, keyboard::KeyboardWatch,
};

/// Direct3D takes the first adapter that works. There is no way to choose another one.
pub(super) const CAN_FORCE_SOFTWARE: bool = false;

const SETTLE_ATTEMPTS: u32 = 30;
const SETTLE_INTERVAL: Duration = Duration::from_millis(10);
/// How often in a row an overlay has to be in its place.
const SETTLED: u32 = 2;
/// How many windows to pass on the way to the front. The order may change meanwhile.
const STACK_LIMIT: usize = 4096;

/// Create the application.
#[expect(
    clippy::unnecessary_wraps,
    reason = "other platforms may have no display server"
)]
pub(in crate::app) fn application(_renderer: RendererPreference) -> Result<Application> {
    explain_panics();

    Ok(gpui_kit::application().with_quit_mode(QuitMode::Explicit))
}

/// Say why the program ends, for example when no graphics device can be created.
///
/// Without a console it would just disappear.
fn explain_panics() {
    let main_thread = std::thread::current().id();
    let report = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |panic| {
        report(panic);

        if std::thread::current().id() == main_thread {
            let message = Message {
                title: "ShareR has to close".to_owned(),
                text: panic
                    .payload_as_str()
                    .unwrap_or("The reason is not known.")
                    .to_owned(),
                remedy: None,
            };
            // A dialog lets the timers and windows of its own thread go on. Here they would
            // reach for the application, which is still borrowed, and fail before anybody has
            // read the message.
            let dialog = std::thread::Builder::new().spawn(move || show_message(&message));

            if let Ok(dialog) = dialog {
                let _ = dialog.join();
            }
        }
    }));
}

/// Show a message and wait until it was read.
///
/// The buttons of this dialog have fixed names. The text ends with a question that fits them.
#[expect(unsafe_code, reason = "MessageBoxW is a Win32 function")]
pub(in crate::app) fn show_message(message: &Message) -> Option<bool> {
    let title = HSTRING::from(&message.title);
    let text = HSTRING::from(&message.text);
    let style = if message.remedy.is_some() {
        MB_YESNO | MB_ICONWARNING
    } else {
        MB_OK | MB_ICONERROR
    };

    // The overlays of a selection lie above all other windows. Their thread may be the one
    // that waits for this answer, so nobody would find the message below them.
    let place = MB_SETFOREGROUND | MB_TOPMOST;

    // SAFETY: both strings are valid and end with a zero for the duration of the call.
    let answer = unsafe { MessageBoxW(None, &text, &title, style | place) };

    // Zero means that there was no dialog.
    (answer != MESSAGEBOX_RESULT(0)).then_some(answer == IDYES)
}

/// Access to the window system.
#[derive(Clone, Debug)]
pub(in crate::app) struct Native;

/// The window that had the keyboard before the overlays opened.
#[derive(Clone, Copy, Debug)]
pub(super) struct PreviousFocus(HWND);

impl Native {
    pub(in crate::app) const fn new(_cx: &App) -> Self {
        Self
    }

    /// Windows draws the frame and the shadow itself, so no margin has to be transparent.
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

    /// The same for a slip that no recording may show. `None` where Windows cannot leave it out.
    pub(in crate::app) fn slip_beside(
        &self,
        card: Size<Pixels>,
        _region: DesktopRegion,
        _frame: Option<&RecordingFrame>,
        cx: &App,
    ) -> Option<WindowOptions> {
        can_leave_windows_out().then(|| self.slip_options(card, cx))
    }

    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(in crate::app) fn window(&self, window: &Window) -> Option<NativeWindow> {
        window_handle(window).map(NativeWindow)
    }

    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(super) fn focused_window(&self) -> Option<PreviousFocus> {
        foreground_window().map(PreviousFocus)
    }

    #[expect(
        clippy::unused_self,
        unsafe_code,
        reason = "SetForegroundWindow is a Win32 function"
    )]
    pub(super) fn restore_focus(&self, previous: PreviousFocus) {
        // SAFETY: both functions accept handles of windows that no longer exist.
        unsafe {
            if IsWindow(Some(previous.0)).as_bool() {
                let _ = SetForegroundWindow(previous.0);
            }
        }
    }

    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(super) fn plan_overlays(
        &self,
        screens: &[CapturedScreen],
        cx: &App,
    ) -> Result<Vec<OverlayPlacement>> {
        let displays = cx.displays();
        let monitors = displays
            .iter()
            .map(|display| monitor_bounds(display.id()))
            .collect::<Option<Vec<_>>>()
            .context("failed to read the display positions")?;
        let positions = monitors
            .iter()
            .map(|monitor| (monitor.x, monitor.y))
            .collect::<Vec<_>>();
        let origins = screens
            .iter()
            .map(CapturedScreen::selector_position)
            .collect::<Vec<_>>();
        let matches = match_displays(&origins, &positions)
            .context("the displays changed while the desktop was captured")?;
        let focused = cursor_position()
            .and_then(|cursor| {
                matches
                    .iter()
                    .position(|monitor| monitors[*monitor].contains(cursor))
            })
            .unwrap_or_default();

        Ok(matches
            .into_iter()
            .enumerate()
            .map(|(screen, monitor)| OverlayPlacement {
                screen,
                options: overlay_options(displays[monitor].as_ref(), screen == focused),
                takes_focus: screen == focused,
                physical: monitors[monitor],
            })
            .collect())
    }

    #[expect(clippy::unused_self, reason = "only some compositors need another way")]
    pub(super) const fn fallback_overlay(
        &self,
        _error: &anyhow::Error,
        _cx: &App,
    ) -> Option<OverlayPlacement> {
        None
    }

    /// Make sure that the overlay covers the display it was made for.
    ///
    /// gpui fills the display on which it believes the window to be.
    /// That may be the wrong one if the displays have different scales.
    /// A window that comes to a display with another scale is also resized once more.
    /// One correction is therefore not enough.
    pub(super) async fn settle_overlay(
        &self,
        overlay: WindowHandle<RegionOverlay>,
        physical: PhysicalBounds,
        takes_focus: bool,
        cx: &mut AsyncApp,
    ) {
        let mut settled = 0;
        let mut window = None;

        for _ in 0..SETTLE_ATTEMPTS {
            let Ok((handle, is_fullscreen)) = overlay.update(cx, |_, window, _| {
                (window_handle(window), window.is_fullscreen())
            }) else {
                return;
            };

            window = handle;

            // Without a handle there is nothing to correct.
            settled = if is_fullscreen && window.is_none_or(|window| covers(window, physical)) {
                settled + 1
            } else {
                0
            };

            if settled == SETTLED {
                break;
            }

            cx.background_executor().timer(SETTLE_INTERVAL).await;
        }

        if takes_focus {
            if let Some(window) = window {
                take_the_keyboard(window);
            }

            let _ = overlay.update(cx, |_, window, _| window.activate_window());
        }
    }
}

/// Whether recordings go on behind a window instead of showing a black one.
///
/// Version 2004 of Windows 10 has brought that.
fn can_leave_windows_out() -> bool {
    const BUILD: u32 = 19_041;

    windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|version| version.get_string("CurrentBuildNumber"))
        .is_ok_and(|build| build.parse::<u32>().is_ok_and(|build| build >= BUILD))
}

fn overlay_options(display: &dyn PlatformDisplay, takes_focus: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Fullscreen(display.bounds())),
        display_id: Some(display.id()),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: takes_focus,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        // Only one overlay is active, but the pointer may be on any of them.
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        ..WindowOptions::default()
    }
}

#[expect(unsafe_code, reason = "GetMonitorInfoW is a Win32 function")]
fn monitor_bounds(display: DisplayId) -> Option<PhysicalBounds> {
    let monitor = HMONITOR(usize::try_from(u64::from(display)).ok()? as *mut c_void);
    let mut info = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).ok()?,
        ..MONITORINFO::default()
    };

    // SAFETY: the structure announces its own size, and an outdated handle only fails.
    unsafe { GetMonitorInfoW(monitor, &raw mut info) }
        .as_bool()
        .then(|| physical_bounds(info.rcMonitor))
}

#[expect(unsafe_code, reason = "GetCursorPos is a Win32 function")]
fn cursor_position() -> Option<(i32, i32)> {
    let mut position = POINT::default();

    // SAFETY: the pointer refers to an initialized structure.
    unsafe { GetCursorPos(&raw mut position) }.ok()?;

    Some((position.x, position.y))
}

fn physical_bounds(rect: RECT) -> PhysicalBounds {
    PhysicalBounds {
        x: rect.left,
        y: rect.top,
        width: rect.right.abs_diff(rect.left),
        height: rect.bottom.abs_diff(rect.top),
    }
}

/// Whether the window has exactly these bounds. If not, it is moved there.
#[expect(unsafe_code, reason = "SetWindowPos is a Win32 function")]
fn covers(window: HWND, bounds: PhysicalBounds) -> bool {
    let mut actual = RECT::default();

    // SAFETY: the window belongs to this thread, and the pointer refers to an initialized
    // structure.
    let is_known = unsafe { GetWindowRect(window, &raw mut actual) }.is_ok();

    if is_known && physical_bounds(actual) == bounds {
        return true;
    }

    if let (Ok(width), Ok(height)) = (i32::try_from(bounds.width), i32::try_from(bounds.height)) {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe {
            SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                bounds.x,
                bounds.y,
                width,
                height,
                SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        };
    }

    false
}

/// Let Windows draw the line around a window for this appearance.
///
/// gpui follows the setting of Windows there, also when `ShareR` has one of its own.
pub(super) fn match_frame(window: &Window, is_dark: bool) {
    if let Some(window) = window_handle(window) {
        set_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &BOOL::from(is_dark));
    }
}

/// A top-level window of this thread.
#[derive(Debug)]
pub(in crate::app) struct NativeWindow(HWND);

impl NativeWindow {
    /// What gpui says is right here.
    #[expect(clippy::unused_self, reason = "X11 has to be asked")]
    pub(in crate::app) const fn corner(&self, _scale: f32) -> Option<Point<Pixels>> {
        None
    }

    /// Bring the window to the front before gpui does it.
    ///
    /// Windows goes to the virtual desktop of the window by itself.
    pub(in crate::app) fn come_here(&self, _is_asked: bool) {
        take_the_keyboard(self.0);
    }

    /// What gpui says is right here.
    #[expect(clippy::unused_self, reason = "X11 has to be asked")]
    pub(in crate::app) const fn has_keyboard(&self) -> Option<bool> {
        None
    }

    /// A new window stands where it was told to.
    #[expect(clippy::unused_self, reason = "window managers of X11 choose a place")]
    pub(in crate::app) const fn settle(&self, _place: WindowBounds, _scale: f32) {}

    /// Ask Windows, because gpui only learns about changes later.
    #[expect(unsafe_code, reason = "IsWindowVisible is a Win32 function")]
    pub(in crate::app) fn is_on_screen(&self) -> bool {
        // SAFETY: both functions only read the state of a window of this thread.
        let is_open = unsafe { IsWindowVisible(self.0).as_bool() && !IsIconic(self.0).as_bool() };

        is_open && !is_cloaked(self.0)
    }

    /// Make a slip out of a window: round corners, and no part in a recording.
    ///
    /// The keyboard stays with the program in front.
    /// Windows 10 has no round corners, and leaves the window as it is.
    pub(in crate::app) fn float(&self, is_recording: bool) {
        set_attribute(self.0, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND);
        // gpui takes the line around a window without a title bar away.
        set_attribute(self.0, DWMWA_BORDER_COLOR, &DWMWA_COLOR_DEFAULT);
        leave_the_keyboard(self.0);

        self.shield(is_recording);
    }

    /// Keep the window out of every picture and recording, or let it appear there again.
    ///
    /// Before version 2004 of Windows 10 the window is not left out, but black.
    #[expect(unsafe_code, reason = "SetWindowDisplayAffinity is a Win32 function")]
    pub(in crate::app) fn shield(&self, is_shielded: bool) {
        let affinity = if is_shielded {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };

        // SAFETY: the window belongs to this thread.
        let _ = unsafe { SetWindowDisplayAffinity(self.0, affinity) };
    }

    /// Take the window off the screen until [`HiddenWindow::show`].
    ///
    /// Windows itself remembers the smaller place of a maximized window.
    #[expect(unsafe_code, reason = "ShowWindow is a Win32 function")]
    pub(in crate::app) fn hide(self, _smaller_place: Option<Bounds<Pixels>>) -> HiddenWindow {
        let in_front = window_in_front_of(self.0);

        // A fading window would still be visible in the capture.
        set_transitions(self.0, false);
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { ShowWindow(self.0, SW_HIDE) };

        HiddenWindow {
            window: self.0,
            in_front,
        }
    }
}

/// A window that is off the screen but keeps everything it holds.
#[derive(Debug)]
pub(in crate::app) struct HiddenWindow {
    window: HWND,
    /// The window that was in front of it, unless it was the first one.
    in_front: Option<HWND>,
}

impl HiddenWindow {
    /// Where the content of the window begins on the desktop, in physical pixels.
    #[expect(unsafe_code, reason = "ClientToScreen is a Win32 function")]
    pub(in crate::app) fn position(&self) -> Option<(i32, i32)> {
        let mut corner = POINT::default();

        // SAFETY: the pointer refers to a POINT, and Windows refuses closed windows.
        unsafe { ClientToScreen(self.window, &raw mut corner) }
            .as_bool()
            .then_some((corner.x, corner.y))
    }

    /// The whole window on the desktop, in physical pixels.
    #[expect(unsafe_code, reason = "GetWindowRect is a Win32 function")]
    pub(super) fn bounds(&self) -> Option<PhysicalBounds> {
        let mut bounds = RECT::default();

        // SAFETY: the pointer refers to a RECT, and Windows refuses closed windows.
        unsafe { GetWindowRect(self.window, &raw mut bounds) }.ok()?;

        Some(physical_bounds(bounds))
    }

    pub(in crate::app) fn show(self) {
        self.show_with(SW_SHOW);
    }

    /// Show the window in its old place, without taking the keyboard from another one.
    pub(in crate::app) fn show_aside(self, _cx: &AsyncApp) {
        // The one in front may have been closed meanwhile, or is kept on top of all others now.
        let in_front = self.in_front.and_then(|in_front| {
            is_ordinary(in_front)
                .then_some(in_front)
                .or_else(|| foreground_window().filter(|window| is_ordinary(*window)))
        });

        if in_front.is_some_and(|in_front| show_behind(self.window, in_front)) {
            set_transitions(self.window, true);
        } else {
            self.show_with(SW_SHOWNA);
        }
    }

    #[expect(unsafe_code, reason = "ShowWindow is a Win32 function")]
    fn show_with(self, command: SHOW_WINDOW_CMD) {
        // SAFETY: the window belongs to this thread, and Windows ignores closed windows.
        let _ = unsafe { ShowWindow(self.window, command) };

        set_transitions(self.window, true);
    }
}

/// The nearest window in front of this one.
///
/// Those that are kept on top of all others do not count.
#[expect(unsafe_code, reason = "GetWindow is a Win32 function")]
fn window_in_front_of(window: HWND) -> Option<HWND> {
    std::iter::successors(Some(window), |window| {
        // SAFETY: Windows refuses closed windows.
        unsafe { GetWindow(*window, GW_HWNDPREV) }.ok()
    })
    .skip(1)
    .take(STACK_LIMIT)
    .find(|window| is_ordinary(*window))
}

/// Whether a window is visible and can be covered by others.
#[expect(unsafe_code, reason = "these are Win32 functions")]
fn is_ordinary(window: HWND) -> bool {
    // SAFETY: both functions accept handles of windows that no longer exist.
    let (is_visible, style) = unsafe {
        (
            IsWindowVisible(window).as_bool(),
            GetWindowLongW(window, GWL_EXSTYLE).cast_unsigned(),
        )
    };

    is_visible && style & WS_EX_TOPMOST.0 == 0
}

/// Show a hidden window right behind another one. Returns whether that was possible.
///
/// `ShowWindow` would put it on top of all others first, where it could flash up.
#[expect(unsafe_code, reason = "these are Win32 functions")]
fn show_behind(window: HWND, in_front: HWND) -> bool {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;

    // SAFETY: Windows refuses closed windows.
    let shown = unsafe { SetWindowPos(window, Some(in_front), 0, 0, 0, 0, flags) };

    if shown.is_ok() {
        // Only `ShowWindow` tells the window about it, and gpui waits for that before it draws.
        // SAFETY: the window belongs to this thread, and the message holds no pointers.
        unsafe { SendMessageW(window, WM_SHOWWINDOW, Some(WPARAM(1)), None) };
    }

    shown.is_ok()
}

/// The window that has the keyboard, of whatever program.
#[expect(unsafe_code, reason = "GetForegroundWindow is a Win32 function")]
fn foreground_window() -> Option<HWND> {
    // SAFETY: the function takes no arguments and only returns a handle.
    let window = unsafe { GetForegroundWindow() };

    (!window.is_invalid()).then_some(window)
}

/// Give the keyboard to a window of this program.
///
/// Windows allows that after a click on `ShareR`, or after one of its shortcuts.
/// gpui presses the Alt key first, to be allowed at any time.
/// If another program still has the keyboard then, that key opens its menu.
#[expect(unsafe_code, reason = "SetForegroundWindow is a Win32 function")]
fn take_the_keyboard(window: HWND) {
    // SAFETY: the function accepts handles of windows that no longer exist.
    let _ = unsafe { SetForegroundWindow(window) };
}

/// Whether an open window is hidden, because it is on another virtual desktop.
#[expect(unsafe_code, reason = "DwmGetWindowAttribute is a Win32 function")]
fn is_cloaked(window: HWND) -> bool {
    let mut reasons = 0_u32;
    let Ok(size) = u32::try_from(size_of_val(&reasons)) else {
        return false;
    };

    let target = (&raw mut reasons).cast();

    // SAFETY: the pointer refers to a number of the given size.
    let answer = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, target, size) };

    answer.is_ok() && reasons != 0
}

fn set_transitions(window: HWND, enabled: bool) {
    set_attribute(
        window,
        DWMWA_TRANSITIONS_FORCEDISABLED,
        &BOOL::from(!enabled),
    );
}

/// Change how the desktop draws a window. `value` has the type that the attribute asks for.
#[expect(unsafe_code, reason = "DwmSetWindowAttribute is a Win32 function")]
fn set_attribute<T>(window: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) {
    let Ok(size) = u32::try_from(size_of::<T>()) else {
        return;
    };

    // SAFETY: the pointer refers to a value of the given size, and Windows refuses a wrong one.
    let _ = unsafe { DwmSetWindowAttribute(window, attribute, (&raw const *value).cast(), size) };
}

fn window_handle(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut c_void)),
        _ => None,
    }
}
