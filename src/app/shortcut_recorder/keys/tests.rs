//! Every table is checked on every platform, because a wrong number only shows on a keyboard.

use std::collections::HashSet;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use gpui_kit::Keystroke;

use super::{
    macos::{self, MediaKey},
    names,
    windows::{self, KeyFlags},
};
use crate::hotkeys::captured_shortcut;

/// Every name that `global-hotkey` can parse, in its canonical spelling.
const ACCEPTED: &str = "
    Backquote Backslash BracketLeft BracketRight Comma Equal Minus Period Quote Semicolon Slash
    0 1 2 3 4 5 6 7 8 9 A B C D E F G H I J K L M N O P Q R S T U V W X Y Z
    Backspace CapsLock Delete End Enter Escape Home Insert PageDown PageUp Pause PrintScreen
    ScrollLock Space Tab ArrowDown ArrowLeft ArrowRight ArrowUp
    NumLock Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7 Numpad8 Numpad9
    NumpadAdd NumpadDecimal NumpadDivide NumpadEnter NumpadEqual NumpadMultiply NumpadSubtract
    F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24
    AudioVolumeDown AudioVolumeMute AudioVolumeUp
    MediaPause MediaPlay MediaPlayPause MediaStop MediaTrackNext MediaTrackPrevious";

/// Check that the keys give every accepted code but the `missing` ones, each only once, and
/// that the saved spelling leads back to the same key.
fn assert_covers(keys: impl IntoIterator<Item = Code>, missing: &[Code]) {
    let modifiers = Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::ALT | Modifiers::SUPER;
    let mut reached = HashSet::new();

    for code in keys {
        assert!(reached.insert(code), "two keys are {code}");
        let saved = captured_shortcut(modifiers, code).unwrap().unwrap();

        assert_eq!(
            saved.parse::<HotKey>().unwrap(),
            HotKey::new(Some(modifiers), code),
            "{saved} is a different key"
        );
    }

    let accepted = ACCEPTED
        .split_whitespace()
        .map(|name| name.parse::<HotKey>().unwrap().key)
        .filter(|code| !missing.contains(code))
        .collect::<HashSet<_>>();

    assert_eq!(reached, accepted);
}

/// The parameter of a key message, as Windows documents it.
const fn message(scan_code: isize, bits: &[u32]) -> isize {
    let mut parameter = 1 | (scan_code << 16);
    let mut index = 0;

    while index < bits.len() {
        parameter |= 1 << bits[index];
        index += 1;
    }

    parameter
}

#[test]
fn every_windows_shortcut_has_a_key() {
    let main_block = KeyFlags::from_message(message(0x1c, &[]));
    let number_pad = KeyFlags::from_message(message(0x1c, &[24]));

    assert_covers(
        (0..=0xff)
            .filter_map(|key| windows::code(key, main_block))
            .chain(windows::code(0x0d, number_pad)),
        &[Code::MediaPause, Code::NumpadEqual],
    );
}

#[test]
fn a_windows_message_tells_presses_repeats_and_releases_apart() {
    let pressed = KeyFlags::from_message(message(0x1e, &[]));
    let repeated = KeyFlags::from_message(message(0x1e, &[30]));
    let released = KeyFlags::from_message(message(0x1e, &[30, 31]));

    assert_eq!((pressed.was_down, pressed.is_release), (false, false));
    assert_eq!((repeated.was_down, repeated.is_release), (true, false));
    assert_eq!((released.was_down, released.is_release), (true, true));
    assert_eq!(pressed.scan_code, 0x1e);
    // The parameter is a signed number on 32-bit Windows.
    assert!(KeyFlags::from_message(-1).is_release);
}

#[test]
fn a_windows_key_keeps_its_number_when_num_lock_changes_what_it_is() {
    let (vk_numpad7, vk_home) = (0x67, 0x24);
    let number_pad = KeyFlags::from_message(message(0x47, &[]));
    let arrow_block = KeyFlags::from_message(message(0x47, &[24]));
    let simulated = KeyFlags::from_message(message(0, &[]));

    assert_eq!(
        number_pad.position(vk_numpad7),
        number_pad.position(vk_home)
    );
    assert_ne!(number_pad.position(vk_home), arrow_block.position(vk_home));
    assert_ne!(simulated.position(vk_numpad7), simulated.position(vk_home));
}

#[test]
fn every_macos_shortcut_has_a_key() {
    let media = (0..=u8::MAX).filter_map(|key| {
        let pressed = (isize::from(key) << 16) | 0x0a00;

        MediaKey::from_event(pressed)?.code
    });

    assert_covers(
        (0..=u16::MAX).filter_map(macos::code).chain(media),
        &[
            Code::F21,
            Code::F22,
            Code::F23,
            Code::F24,
            Code::MediaPause,
            Code::MediaPlay,
            Code::MediaStop,
            Code::Pause,
            Code::ScrollLock,
        ],
    );
}

#[test]
fn a_macos_media_key_reports_its_state() {
    let key = |state: isize| MediaKey::from_event((16 << 16) | state).unwrap();

    assert!(key(0x0a00).is_press && !key(0x0a00).is_repeat);
    assert!(key(0x0a01).is_press && key(0x0a01).is_repeat);
    assert!(!key(0x0b00).is_press);
    // Volume up keeps changing the volume.
    assert_eq!(MediaKey::from_event(0x0a00), None);
}

#[test]
fn a_named_key_is_only_used_when_it_is_certain() {
    let key = |key: &str, typed: Option<&str>| {
        names::code(&Keystroke {
            key: key.to_owned(),
            key_char: typed.map(str::to_owned),
            ..Keystroke::default()
        })
    };

    assert_eq!(key("z", Some("z")), Some(Code::KeyZ));
    // A Russian layout, whose keys still have their Latin names.
    assert_eq!(key("q", Some("й")), Some(Code::KeyQ));
    assert_eq!(key("7", None), Some(Code::Digit7));
    assert_eq!(key("f24", None), Some(Code::F24));
    assert_eq!(key("f25", None), None);
    assert_eq!(key("print", None), Some(Code::PrintScreen));
    assert_eq!(key("add", Some("+")), Some(Code::NumpadAdd));
    assert_eq!(key("!", Some("!")), None);
    assert_eq!(key("ISO_Level3_Latch", None), None);
}

#[cfg(target_os = "linux")]
mod linux {
    use global_hotkey::hotkey::Code;
    use gpui_kit::Keystroke;
    use xkeysym::key;

    use super::{
        super::{
            names,
            x11::{Layout, LayoutKey},
        },
        assert_covers,
    };

    /// Keys from number 8 on, each with up to three symbols.
    fn layout(keys: &[[u32; 3]]) -> Layout {
        Layout::new(8, 3, keys.concat())
    }

    #[test]
    fn every_x11_shortcut_has_a_key() {
        let symbols = (0..=0xffff).chain(key::XF86_AudioLowerVolume..=key::XF86_AudioRewind);
        let codes = symbols.filter_map(|symbol| {
            let layout = layout(&[[symbol, 0, 0]]);

            match layout.key(8) {
                LayoutKey::Modifier => None,
                LayoutKey::Other(code) => code,
            }
        });

        assert_covers(
            codes,
            &[
                Code::MediaPlayPause,
                Code::NumLock,
                Code::NumpadEnter,
                Code::NumpadEqual,
            ],
        );
    }

    #[test]
    fn a_letter_belongs_to_the_key_that_is_labeled_with_it() {
        let german = layout(&[
            [key::z, key::Z, key::leftarrow],
            [key::y, key::Y, key::guillemotright],
            [key::udiaeresis, key::Udiaeresis, key::dead_diaeresis],
            [key::ssharp, key::question, key::backslash],
            [key::KP_Home, key::KP_7, 0],
        ]);

        assert_eq!(german.key(8), LayoutKey::Other(Some(Code::KeyZ)));
        assert_eq!(german.key(9), LayoutKey::Other(Some(Code::KeyY)));
        assert_eq!(german.key(10), LayoutKey::Other(None));
        assert_eq!(german.key(11), LayoutKey::Other(Some(Code::Backslash)));
        assert_eq!(german.key(12), LayoutKey::Other(Some(Code::Numpad7)));
    }

    #[test]
    fn digits_win_over_the_characters_on_the_same_key() {
        let french = layout(&[
            [key::ampersand, key::_1, 0],
            [key::minus, key::_6, key::bar],
            [key::semicolon, key::period, 0],
        ]);

        assert_eq!(french.key(8), LayoutKey::Other(Some(Code::Digit1)));
        assert_eq!(french.key(9), LayoutKey::Other(Some(Code::Digit6)));
        assert_eq!(french.key(10), LayoutKey::Other(Some(Code::Semicolon)));
    }

    #[test]
    fn a_second_key_with_the_same_symbol_cannot_be_registered() {
        let multimedia = layout(&[
            [key::XF86_AudioPlay, key::XF86_AudioPause, 0],
            [key::XF86_AudioPause, 0, 0],
        ]);

        assert_eq!(multimedia.key(8), LayoutKey::Other(Some(Code::MediaPlay)));
        assert_eq!(multimedia.key(9), LayoutKey::Other(None));
    }

    #[test]
    fn every_key_labeled_escape_or_backspace_ends_the_recording() {
        // Number 9 is Caps Lock with the options `caps:escape_shifted_capslock` and `caps:backspace`.
        for (symbol, code) in [
            (key::Escape, Code::Escape),
            (key::BackSpace, Code::Backspace),
        ] {
            let keys = layout(&[[symbol, 0, 0], [symbol, key::Caps_Lock, 0]]);

            assert_eq!(keys.key(8), LayoutKey::Other(Some(code)));
            assert_eq!(keys.key(9), LayoutKey::Other(Some(code)));
        }
    }

    #[test]
    fn modifiers_are_recognized_by_their_first_symbol() {
        let keys = layout(&[
            [key::Shift_L, 0, 0],
            [key::Alt_L, key::Meta_L, 0],
            [key::ISO_Level3_Shift, 0, 0],
            [key::Caps_Lock, 0, 0],
            [0, 0, 0],
        ]);

        assert_eq!(keys.key(8), LayoutKey::Modifier);
        assert_eq!(keys.key(9), LayoutKey::Modifier);
        assert_eq!(keys.key(10), LayoutKey::Modifier);
        assert_eq!(keys.key(11), LayoutKey::Other(Some(Code::CapsLock)));
        assert_eq!(keys.key(12), LayoutKey::Other(None));
        // Numbers outside of the layout.
        assert_eq!(keys.key(7), LayoutKey::Other(None));
        assert_eq!(keys.key(200), LayoutKey::Other(None));
    }

    #[test]
    fn a_named_character_must_be_what_the_key_types() {
        let bracket = |typed: &str| {
            names::code(&Keystroke {
                key: "[".to_owned(),
                key_char: Some(typed.to_owned()),
                ..Keystroke::default()
            })
        };

        assert_eq!(bracket("["), Some(Code::BracketLeft));
        assert_eq!(bracket("ü"), None);
    }
}
