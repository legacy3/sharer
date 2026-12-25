//! Virtual keys of Windows.
//!
//! `global-hotkey` registers virtual keys, which follow the layout.
//! On a German keyboard the key labeled Z is `VK_Z`, wherever it is.

use global_hotkey::hotkey::Code;

use super::{alphanumeric, function_key, named, numpad_digit};

const VK_RETURN: u32 = 0x0d;

/// Virtual keys that do not belong to a range. The names are those of `winuser.h`.
///
/// `global-hotkey` also accepts `MediaPause`, which is the key of `Pause` to it.
/// For `NumpadEqual` it would listen to the letter E.
const NAMED: [(u32, Code); 44] = [
    (0x08, Code::Backspace),
    (0x09, Code::Tab),
    (VK_RETURN, Code::Enter),
    (0x13, Code::Pause),
    (0x14, Code::CapsLock),
    (0x1b, Code::Escape),
    (0x20, Code::Space),
    (0x21, Code::PageUp),
    (0x22, Code::PageDown),
    (0x23, Code::End),
    (0x24, Code::Home),
    (0x25, Code::ArrowLeft),
    (0x26, Code::ArrowUp),
    (0x27, Code::ArrowRight),
    (0x28, Code::ArrowDown),
    (0x2c, Code::PrintScreen),
    (0x2d, Code::Insert),
    (0x2e, Code::Delete),
    (0x6a, Code::NumpadMultiply),
    (0x6b, Code::NumpadAdd),
    (0x6d, Code::NumpadSubtract),
    (0x6e, Code::NumpadDecimal),
    (0x6f, Code::NumpadDivide),
    (0x90, Code::NumLock),
    (0x91, Code::ScrollLock),
    (0xad, Code::AudioVolumeMute),
    (0xae, Code::AudioVolumeDown),
    (0xaf, Code::AudioVolumeUp),
    (0xb0, Code::MediaTrackNext),
    (0xb1, Code::MediaTrackPrevious),
    (0xb2, Code::MediaStop),
    (0xb3, Code::MediaPlayPause),
    // The rest of the main block, which is labeled differently on every layout.
    (0xba, Code::Semicolon),
    (0xbb, Code::Equal),
    (0xbc, Code::Comma),
    (0xbd, Code::Minus),
    (0xbe, Code::Period),
    (0xbf, Code::Slash),
    (0xc0, Code::Backquote),
    (0xdb, Code::BracketLeft),
    (0xdc, Code::Backslash),
    (0xdd, Code::BracketRight),
    (0xde, Code::Quote),
    (0xfa, Code::MediaPlay),
];

/// The code of a virtual key, if global shortcuts can use it.
pub(in crate::app) fn code(key: u32, flags: KeyFlags) -> Option<Code> {
    match key {
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(key).and_then(alphanumeric),
        0x60..=0x69 => numpad_digit(key - 0x60),
        0x70..=0x87 => function_key(key - 0x6f),
        // Windows has one number for both keys; a shortcut with one reacts to the other as well.
        VK_RETURN if flags.is_extended => Some(Code::NumpadEnter),
        _ => named(&NAMED, key),
    }
}

/// What Windows packs into the second parameter of a keyboard message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) struct KeyFlags {
    pub scan_code: u8,
    /// Sent by a key added to later keyboards, such as Enter on the number pad.
    pub is_extended: bool,
    /// The key was already down before the message.
    pub was_down: bool,
    pub is_release: bool,
}

impl KeyFlags {
    pub(in crate::app) const fn from_message(parameter: isize) -> Self {
        // The first two bytes count repeats, and Windows only uses the first four.
        let [_, _, scan_code, flags, ..] = parameter.to_le_bytes();

        Self {
            scan_code,
            is_extended: flags & 0x01 != 0,
            was_down: flags & 0x40 != 0,
            is_release: flags & 0x80 != 0,
        }
    }

    /// Tell keys apart by their position, because the virtual key changes with Num Lock.
    pub(in crate::app) fn position(self, key: u32) -> u32 {
        match self.scan_code {
            // Programs that simulate keys may leave it out.
            0 => key | 0x1_0000,
            scan_code => u32::from(scan_code) | (u32::from(self.is_extended) << 8),
        }
    }
}
