//! Which `global-hotkey` code the key numbers of each platform stand for.
//!
//! These tables reverse the ones in `global-hotkey` and do not describe the hardware.
//! A recorded shortcut has to be triggered by the key that was pressed for it.

#[cfg(any(test, target_os = "macos"))]
pub(in crate::app) mod macos;
pub(super) mod names;
#[cfg(test)]
mod tests;
#[cfg(any(test, windows))]
pub(in crate::app) mod windows;
#[cfg(target_os = "linux")]
pub(in crate::app) mod x11;

use global_hotkey::hotkey::Code;

/// Punctuation keys by the character that `global-hotkey` looks for.
///
/// The quote key is missing because the Linux backend asks for a character no layout has.
#[cfg(target_os = "linux")]
const PUNCTUATION: [(char, Code); 10] = [
    ('`', Code::Backquote),
    ('\\', Code::Backslash),
    ('[', Code::BracketLeft),
    (']', Code::BracketRight),
    (',', Code::Comma),
    ('=', Code::Equal),
    ('-', Code::Minus),
    ('.', Code::Period),
    (';', Code::Semicolon),
    ('/', Code::Slash),
];

/// The code of the key that is labeled with an unaccented letter or a digit.
fn alphanumeric(label: char) -> Option<Code> {
    let name = match label {
        'a'..='z' | 'A'..='Z' => format!("Key{}", label.to_ascii_uppercase()),
        '0'..='9' => format!("Digit{label}"),
        _ => return None,
    };

    name.parse().ok()
}

#[cfg(any(test, not(target_os = "macos")))]
fn numpad_digit(digit: u32) -> Option<Code> {
    format!("Numpad{digit}").parse().ok()
}

/// `global-hotkey` knows F1 to F24.
fn function_key(number: u32) -> Option<Code> {
    (1..=24)
        .contains(&number)
        .then(|| format!("F{number}").parse().ok())
        .flatten()
}

/// Look up one of the keys that follow no pattern.
fn named<K>(table: &[(K, Code)], key: K) -> Option<Code>
where
    K: Copy + PartialEq,
{
    table
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, code)| *code)
}
