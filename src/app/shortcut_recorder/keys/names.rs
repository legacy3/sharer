//! Keys by the names gpui gives them.
//!
//! They are all there is where the keyboard cannot be watched, above all under Wayland.
//! A name tells what a key types and not which key it is.
//! The digits of the number pad look like the others.
//! A digit together with Shift is the character above it.

use global_hotkey::hotkey::Code;
use gpui_kit::Keystroke;

#[cfg(target_os = "linux")]
use super::PUNCTUATION;
use super::{alphanumeric, function_key, named};

const NAMED: [(&str, Code); 32] = [
    ("space", Code::Space),
    ("enter", Code::Enter),
    ("tab", Code::Tab),
    ("backspace", Code::Backspace),
    ("delete", Code::Delete),
    ("escape", Code::Escape),
    ("insert", Code::Insert),
    ("home", Code::Home),
    ("end", Code::End),
    ("pageup", Code::PageUp),
    ("pagedown", Code::PageDown),
    ("left", Code::ArrowLeft),
    ("up", Code::ArrowUp),
    ("right", Code::ArrowRight),
    ("down", Code::ArrowDown),
    ("print", Code::PrintScreen),
    // What the PrintScreen key becomes together with Alt.
    ("sys_req", Code::PrintScreen),
    ("pause", Code::Pause),
    ("scroll_lock", Code::ScrollLock),
    ("caps_lock", Code::CapsLock),
    ("add", Code::NumpadAdd),
    ("subtract", Code::NumpadSubtract),
    ("multiply", Code::NumpadMultiply),
    ("divide", Code::NumpadDivide),
    ("decimal", Code::NumpadDecimal),
    ("xf86audiolowervolume", Code::AudioVolumeDown),
    ("xf86audioraisevolume", Code::AudioVolumeUp),
    ("xf86audiomute", Code::AudioVolumeMute),
    ("xf86audioplay", Code::MediaPlay),
    ("xf86audiostop", Code::MediaStop),
    ("xf86audionext", Code::MediaTrackNext),
    ("xf86audioprev", Code::MediaTrackPrevious),
];

/// The code of a key, if it is clear and usable in global shortcuts.
pub(in crate::app::shortcut_recorder) fn code(keystroke: &Keystroke) -> Option<Code> {
    let name = keystroke.key.as_str();
    let mut characters = name.chars();

    if let (Some(character), None) = (characters.next(), characters.next()) {
        return alphanumeric(character).or_else(|| punctuation(character, keystroke));
    }

    named(&NAMED, name).or_else(|| {
        name.strip_prefix('f')
            .and_then(|number| number.parse().ok())
            .and_then(function_key)
    })
}

/// The code of a punctuation key that types its own name.
///
/// gpui names some keys after their place on a US keyboard, whatever they type.
/// Global shortcuts would listen to a different key then.
#[cfg(target_os = "linux")]
fn punctuation(character: char, keystroke: &Keystroke) -> Option<Code> {
    keystroke
        .key_char
        .as_ref()
        .is_none_or(|typed| *typed == keystroke.key)
        .then(|| named(&PUNCTUATION, character))
        .flatten()
}

/// Windows and macOS watch the keyboard themselves and never need the characters.
#[cfg(not(target_os = "linux"))]
const fn punctuation(_character: char, _keystroke: &Keystroke) -> Option<Code> {
    None
}
