//! The line around a recording, which Windows leaves out of it.

use std::{
    future::{Ready, ready},
    sync::Once,
};

use gpui_kit::{App, AsyncApp};
use num_traits::ToPrimitive as _;
use sharer::capture::{CapturedScreen, DesktopRegion};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::CreateSolidBrush,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, LWA_ALPHA, RegisterClassW,
            SW_SHOWNOACTIVATE, SetLayeredWindowAttributes, SetWindowDisplayAffinity, ShowWindow,
            WDA_EXCLUDEFROMCAPTURE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
    core::{PCWSTR, w},
};

use super::{
    super::frame::{COLOR, Room, bars},
    Native, PhysicalBounds, can_leave_windows_out, monitor_bounds,
};

const CLASS: PCWSTR = w!("ShareR recording frame");

/// The line, until somebody takes it away.
#[derive(Debug)]
pub(in crate::app) struct RecordingFrame(Vec<HWND>);

impl Native {
    /// Draw a line around a region. Clicks go through it.
    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(in crate::app) fn frame(
        &self,
        _screens: &[CapturedScreen],
        _screen: usize,
        region: DesktopRegion,
        cx: &mut AsyncApp,
    ) -> Ready<Option<RecordingFrame>> {
        let region = PhysicalBounds::from(region);
        let windows = cx.update(|cx| room(region, cx)).map(|room| {
            bars(region, room)
                .into_iter()
                .filter_map(|bar| draw(bar, region))
                .collect()
        });

        ready(windows.map(RecordingFrame))
    }
}

impl RecordingFrame {
    #[expect(unsafe_code, reason = "DestroyWindow is a Win32 function")]
    pub(in crate::app) fn remove(self, _cx: &mut AsyncApp) {
        for window in self.0 {
            // SAFETY: this thread has created the window, and nobody else knows it.
            let _ = unsafe { DestroyWindow(window) };
        }
    }
}

/// The display that has the upper left corner of the region.
fn room(region: PhysicalBounds, cx: &App) -> Option<Room> {
    cx.displays().into_iter().find_map(|display| {
        let bounds = monitor_bounds(display.id())?;
        let scale = bounds.width.to_f32()? / display.bounds().size.width.as_f32();

        bounds.contains((region.x, region.y)).then_some(Room {
            display: bounds,
            scale,
            is_left_out: can_leave_windows_out(),
        })
    })
}

/// Show one side of the line. There is none if it would be in the recording.
#[expect(unsafe_code, reason = "these are Win32 functions")]
fn draw(bar: PhysicalBounds, region: PhysicalBounds) -> Option<HWND> {
    register_class();

    // Only a layered window lets clicks through to other programs.
    let style =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    // SAFETY: the class is registered, and both texts are constants that end with a zero.
    let window = unsafe {
        CreateWindowExW(
            style,
            CLASS,
            w!("ShareR recording frame"),
            WS_POPUP,
            bar.x,
            bar.y,
            bar.width.to_i32()?,
            bar.height.to_i32()?,
            None,
            None,
            None,
            None,
        )
    }
    .ok()?;

    // SAFETY: this thread has just created the window.
    unsafe {
        // Without it, Windows never shows a layered window.
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), u8::MAX, LWA_ALPHA);
        let is_left_out = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE).is_ok();

        if !is_left_out && bar.within(region).is_some() {
            let _ = DestroyWindow(window);

            return None;
        }

        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
    }

    Some(window)
}

/// Let Windows fill every window of this class with the color of the line.
#[expect(unsafe_code, reason = "RegisterClassW is a Win32 function")]
fn register_class() {
    static REGISTRATION: Once = Once::new();

    REGISTRATION.call_once(|| {
        let [red, green, blue] = COLOR;

        // SAFETY: the procedure and the name live as long as the program. So does the brush,
        // which then belongs to the class.
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(do_nothing),
                hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                hbrBackground: CreateSolidBrush(COLORREF(u32::from_le_bytes([
                    red, green, blue, 0,
                ]))),
                lpszClassName: CLASS,
                ..WNDCLASSW::default()
            };

            RegisterClassW(&raw const class);
        }
    });
}

/// The answers of Windows are right for a window that is only looked at.
///
/// # Safety
///
/// Only Windows may call this, for a window of the class.
#[expect(unsafe_code, reason = "Windows calls this function")]
unsafe extern "system" fn do_nothing(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    // SAFETY: these are the arguments that Windows has passed.
    unsafe { DefWindowProcW(window, message, first, second) }
}
