//! The keyboard layout of an X server.
//!
//! `global-hotkey` turns a code into a symbol.
//! It then grabs the first key that has this symbol on any of its levels.
//! A key can therefore only be used when it is the first one with a symbol that has a code.

use std::ops::RangeInclusive;

use global_hotkey::hotkey::Code;
use xkeysym::key;

use super::{PUNCTUATION, alphanumeric, function_key, named, numpad_digit};

/// Symbols that are not characters.
const NAMED: [(u32, Code); 35] = [
    (key::BackSpace, Code::Backspace),
    (key::Tab, Code::Tab),
    (key::space, Code::Space),
    (key::Return, Code::Enter),
    (key::Escape, Code::Escape),
    (key::Delete, Code::Delete),
    (key::Insert, Code::Insert),
    (key::Home, Code::Home),
    (key::End, Code::End),
    (key::Page_Up, Code::PageUp),
    (key::Page_Down, Code::PageDown),
    (key::Left, Code::ArrowLeft),
    (key::Up, Code::ArrowUp),
    (key::Right, Code::ArrowRight),
    (key::Down, Code::ArrowDown),
    (key::Print, Code::PrintScreen),
    (key::Pause, Code::Pause),
    (key::Scroll_Lock, Code::ScrollLock),
    (key::Caps_Lock, Code::CapsLock),
    (key::Num_Lock, Code::NumLock),
    (key::KP_Add, Code::NumpadAdd),
    (key::KP_Subtract, Code::NumpadSubtract),
    (key::KP_Multiply, Code::NumpadMultiply),
    (key::KP_Divide, Code::NumpadDivide),
    (key::KP_Decimal, Code::NumpadDecimal),
    (key::KP_Enter, Code::NumpadEnter),
    (key::KP_Equal, Code::NumpadEqual),
    (key::XF86_AudioLowerVolume, Code::AudioVolumeDown),
    (key::XF86_AudioRaiseVolume, Code::AudioVolumeUp),
    (key::XF86_AudioMute, Code::AudioVolumeMute),
    (key::XF86_AudioPlay, Code::MediaPlay),
    (key::XF86_AudioPause, Code::MediaPause),
    (key::XF86_AudioStop, Code::MediaStop),
    (key::XF86_AudioNext, Code::MediaTrackNext),
    (key::XF86_AudioPrev, Code::MediaTrackPrevious),
];

/// What the keys of the current layout are.
pub(in crate::app) struct Layout {
    first_key: u8,
    symbols_per_key: usize,
    symbols: Vec<u32>,
}

/// What a single key is good for in a shortcut.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum LayoutKey {
    /// Only counts together with another key.
    Modifier,
    /// Completes a shortcut, unless global shortcuts cannot use it.
    Other(Option<Code>),
}

impl Layout {
    /// Take over the answer to a request for the keyboard mapping.
    pub(in crate::app) fn new(first_key: u8, symbols_per_key: u8, symbols: Vec<u32>) -> Self {
        Self {
            first_key,
            symbols_per_key: usize::from(symbols_per_key).max(1),
            symbols,
        }
    }

    pub(in crate::app) fn key(&self, key: u8) -> LayoutKey {
        let symbols = self.symbols(key);

        match symbols.first() {
            Some(symbol) if is_modifier(*symbol) => return LayoutKey::Modifier,

            // These never become a shortcut, so it does not matter whether another key has them first.
            // Caps Lock is often turned into a second one.
            Some(&(key::Escape | key::BackSpace | key::Delete)) => {
                return LayoutKey::Other(code(symbols[0]));
            }

            _ => {}
        }

        let codes = || {
            symbols
                .iter()
                .filter(|symbol| self.first_key_with(**symbol) == Some(key))
                .filter_map(|symbol| code(*symbol))
        };

        // A French keyboard has its digits on the second level.
        LayoutKey::Other(
            codes()
                .find(|code| is_alphanumeric(*code))
                .or_else(|| codes().next()),
        )
    }

    /// What a key stands for without a modifier.
    pub(in crate::app) fn symbol(&self, key: u8) -> Option<u32> {
        self.symbols(key).first().copied()
    }

    fn symbols(&self, key: u8) -> &[u32] {
        key.checked_sub(self.first_key)
            .and_then(|index| {
                self.symbols
                    .chunks(self.symbols_per_key)
                    .nth(usize::from(index))
            })
            .unwrap_or_default()
    }

    fn first_key_with(&self, symbol: u32) -> Option<u8> {
        self.symbols
            .chunks(self.symbols_per_key)
            .position(|symbols| symbols.contains(&symbol))
            .and_then(|index| u8::try_from(index).ok())
            .and_then(|index| self.first_key.checked_add(index))
    }
}

fn is_alphanumeric(code: Code) -> bool {
    let name = code.to_string();

    name.starts_with("Key") || name.starts_with("Digit")
}

fn is_modifier(symbol: u32) -> bool {
    const BOTH_SHIFT_AND_CONTROL: RangeInclusive<u32> = key::Shift_L..=key::Control_R;
    const META_TO_HYPER: RangeInclusive<u32> = key::Meta_L..=key::Hyper_R;

    BOTH_SHIFT_AND_CONTROL.contains(&symbol)
        || META_TO_HYPER.contains(&symbol)
        || matches!(
            symbol,
            key::ISO_Level3_Shift | key::ISO_Level5_Shift | key::Mode_switch
        )
}

/// The code that makes `global-hotkey` look for this symbol.
fn code(symbol: u32) -> Option<Code> {
    match symbol {
        key::KP_0..=key::KP_9 => numpad_digit(symbol - key::KP_0),

        key::F1..=key::F24 => function_key(symbol - key::F1 + 1),

        // Unlike the other tables, `global-hotkey` looks for capital letters here.
        key::a..=key::z => None,

        _ => char::from_u32(symbol)
            .and_then(|character| {
                alphanumeric(character).or_else(|| named(&PUNCTUATION, character))
            })
            .or_else(|| named(&NAMED, symbol)),
    }
}
