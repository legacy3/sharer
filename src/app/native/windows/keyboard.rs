//! Every keyboard message of the user interface thread, before gpui gets it.
//!
//! gpui never mentions `PrintScreen`, Pause and the media keys.
//! The hook only sees what is sent to `ShareR` itself, and needs no permission.

use std::cell::RefCell;

use async_channel::Sender;
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{App, Window};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetKeyState, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VIRTUAL_KEY,
            VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_PROCESSKEY,
            VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{
            CallNextHookEx, HC_ACTION, HHOOK, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD,
        },
    },
};

use super::window_handle;
use crate::app::shortcut_recorder::{
    KeyEvent,
    keys::windows::{KeyFlags, code},
};

thread_local! {
    /// Windows calls the hook on the thread that installed it, without any context.
    static REPORTS: RefCell<Option<Sender<KeyEvent>>> = const { RefCell::new(None) };
}

/// Reports the keys of the user interface thread while it exists.
///
/// Only modifiers go on to gpui, which would otherwise not notice when they are released.
pub(in crate::app) struct KeyboardWatch {
    hook: HHOOK,
}

impl KeyboardWatch {
    #[expect(unsafe_code, reason = "SetWindowsHookExW is a Win32 function")]
    pub(in crate::app) fn start(
        window: &Window,
        reports: Sender<KeyEvent>,
        _cx: &App,
    ) -> Option<Self> {
        // Without a window of the system, as in tests, there are no messages either.
        window_handle(window)?;

        let _ = reports.try_send(KeyEvent::Modifiers(modifiers(is_down_now)));

        REPORTS.set(Some(reports));

        // SAFETY: the procedure has the signature of a keyboard hook and lives as long as the
        // program. A hook for a thread of the same process needs no module.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD,
                Some(keyboard_procedure),
                None,
                GetCurrentThreadId(),
            )
        };

        hook.ok().map(|hook| Self { hook })
    }
}

impl Drop for KeyboardWatch {
    #[expect(unsafe_code, reason = "UnhookWindowsHookEx is a Win32 function")]
    fn drop(&mut self) {
        // The channel stays, because a newer recording may already have replaced it.
        // SAFETY: the hook was installed by this value, which removes it only once.
        let _ = unsafe { UnhookWindowsHookEx(self.hook) };
    }
}

/// What Windows calls before the thread gets a keyboard message.
///
/// # Safety
///
/// Only Windows may call it, with the arguments of a `WH_KEYBOARD` hook.
#[expect(unsafe_code, reason = "Windows calls it through a function pointer")]
unsafe extern "system" fn keyboard_procedure(action: i32, key: WPARAM, details: LPARAM) -> LRESULT {
    // Any other action is a look at a message that stays in the queue.
    if action.cast_unsigned() == HC_ACTION && take_message(key, details) {
        return LRESULT(1);
    }

    // SAFETY: the arguments are those that Windows passed in.
    unsafe { CallNextHookEx(None, action, key, details) }
}

/// Report a message. Returns whether nobody else may see it.
fn take_message(WPARAM(key): WPARAM, LPARAM(details): LPARAM) -> bool {
    let flags = KeyFlags::from_message(details);
    let key = u16::try_from(key).map_or(VIRTUAL_KEY::default(), VIRTUAL_KEY);
    let key = if key == VK_PROCESSKEY {
        // The input method wants the key, but which one it is depends only on the keyboard.
        key_of_scan_code(flags)
    } else {
        key
    };
    let is_modifier = is_modifier(key);
    let event = if is_modifier {
        KeyEvent::Modifiers(modifiers(is_down_now))
    } else {
        let modifiers = modifiers(was_down_at_message);
        let number = u32::from(key.0);
        let position = flags.position(number);
        let code = code(number, flags);

        if flags.is_release {
            KeyEvent::Up {
                key: position,
                modifiers,
                code,
            }
        } else {
            KeyEvent::Down {
                key: position,
                modifiers,
                code,
                repeated: flags.was_down,
            }
        }
    };

    REPORTS.with_borrow(|reports| {
        if let Some(reports) = reports {
            let _ = reports.try_send(event);
        }
    });

    !is_modifier
}

const fn is_modifier(key: VIRTUAL_KEY) -> bool {
    matches!(
        key,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
    )
}

fn modifiers(is_down: impl Fn(VIRTUAL_KEY) -> bool) -> Modifiers {
    [
        (VK_CONTROL, Modifiers::CONTROL),
        (VK_SHIFT, Modifiers::SHIFT),
        (VK_MENU, Modifiers::ALT),
        (VK_LWIN, Modifiers::SUPER),
        (VK_RWIN, Modifiers::SUPER),
    ]
    .into_iter()
    .filter_map(|(key, modifier)| is_down(key).then_some(modifier))
    .collect()
}

/// The message of a modifier is handled before the thread knows about its new state.
#[expect(unsafe_code, reason = "GetAsyncKeyState is a Win32 function")]
fn is_down_now(key: VIRTUAL_KEY) -> bool {
    // SAFETY: the function accepts any number and only returns one.
    unsafe { GetAsyncKeyState(key.0.into()) }.is_negative()
}

#[expect(unsafe_code, reason = "GetKeyState is a Win32 function")]
fn was_down_at_message(key: VIRTUAL_KEY) -> bool {
    // SAFETY: the function accepts any number and only returns one.
    unsafe { GetKeyState(key.0.into()) }.is_negative()
}

#[expect(unsafe_code, reason = "MapVirtualKeyW is a Win32 function")]
fn key_of_scan_code(flags: KeyFlags) -> VIRTUAL_KEY {
    let extended_prefix = if flags.is_extended { 0xe000 } else { 0 };
    let scan_code = extended_prefix | u32::from(flags.scan_code);
    // SAFETY: the function accepts any numbers and returns zero for unknown ones.
    let key = unsafe { MapVirtualKeyW(scan_code, MAPVK_VSC_TO_VK_EX) };

    u16::try_from(key).map_or(VIRTUAL_KEY::default(), VIRTUAL_KEY)
}
