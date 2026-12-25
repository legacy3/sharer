//! Clicks on a window that leave the keyboard where it is.
//!
//! Whoever copies something on a slip wants to paste it into the program in front.
//! gpui activates each of its windows at a click, and has no option against that.

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{MA_NOACTIVATE, WM_MOUSEACTIVATE},
    },
};

/// Let the mouse work in a window of this thread without activating it.
///
/// Windows removes the procedure together with the window.
#[expect(unsafe_code, reason = "SetWindowSubclass is a Win32 function")]
pub(super) fn leave_the_keyboard(window: HWND) {
    const ID: usize = 1;

    // SAFETY: the procedure lives as long as the program, and Windows refuses a window of
    // another thread.
    let _ = unsafe { SetWindowSubclass(window, Some(stay_inactive), ID, 0) };
}

/// # Safety
///
/// Only Windows may call this, for a window of this thread.
#[expect(unsafe_code, reason = "Windows calls this function")]
unsafe extern "system" fn stay_inactive(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_MOUSEACTIVATE {
        return LRESULT(isize::try_from(MA_NOACTIVATE).unwrap_or_default());
    }

    // SAFETY: these are the arguments that Windows has passed.
    unsafe { DefSubclassProc(window, message, first, second) }
}

#[cfg(test)]
mod tests {
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, MA_ACTIVATE, SendMessageW, WINDOW_EX_STYLE, WS_POPUP,
        },
        core::w,
    };

    use super::*;

    /// What a window answers when somebody clicks it.
    #[expect(unsafe_code, reason = "SendMessageW is a Win32 function")]
    fn answer_to_a_click(window: HWND) -> LRESULT {
        // SAFETY: the window belongs to this thread, and the message holds no pointers.
        unsafe { SendMessageW(window, WM_MOUSEACTIVATE, None, None) }
    }

    #[test]
    #[expect(unsafe_code, reason = "these are Win32 functions")]
    fn a_click_leaves_the_keyboard_where_it_is() {
        // SAFETY: the class is one of Windows itself, and nothing else is passed.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();

        assert_eq!(
            answer_to_a_click(window),
            LRESULT(isize::try_from(MA_ACTIVATE).unwrap())
        );

        leave_the_keyboard(window);

        assert_eq!(
            answer_to_a_click(window),
            LRESULT(isize::try_from(MA_NOACTIVATE).unwrap())
        );

        // SAFETY: the window belongs to this thread.
        unsafe { DestroyWindow(window) }.unwrap();
    }
}
