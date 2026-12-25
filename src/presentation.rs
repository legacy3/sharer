//! How text from outside, sizes, and keys are written for people.

use std::borrow::Cow;

const MAX_DISPLAY_CHARACTERS: usize = 4_096;

/// What people call their computer, for sentences such as "Saved on this PC".
pub const COMPUTER: &str = by_system("Mac", "PC");
/// Where the icon of a running program lives.
pub const TRAY: &str = by_system("menu bar", "tray");
/// The name of the key that confirms.
pub const ENTER: &str = by_system(MACOS_KEYS.enter, WINDOWS_KEYS.enter);

/// One of two texts: the one for macOS, or the one for all other systems.
#[must_use]
pub const fn by_system(macos: &'static str, others: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        macos
    } else {
        others
    }
}

/// Escape controls and direction overrides, retaining ordinary Unicode text.
///
/// Display at most 4,096 input characters, followed by an ellipsis if truncated.
/// Use the original value for storage, structured output, copying, and opening.
#[must_use]
pub fn safe_text(value: &str) -> Cow<'_, str> {
    let mut characters = value.char_indices();
    let mut escaped = false;
    let mut end = value.len();

    for index in 0..=MAX_DISPLAY_CHARACTERS {
        let Some((offset, character)) = characters.next() else {
            break;
        };

        if index == MAX_DISPLAY_CHARACTERS {
            end = offset;
            break;
        }

        escaped |= requires_escape(character);
    }

    if !escaped && end == value.len() {
        return Cow::Borrowed(value);
    }

    let mut display = String::with_capacity(end);

    for character in value[..end].chars() {
        if requires_escape(character) {
            display.extend(character.escape_default());
        } else {
            display.push(character);
        }
    }

    if end != value.len() {
        display.push('\u{2026}');
    }

    Cow::Owned(display)
}

fn requires_escape(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}'
        )
}

/// The size of a file as the file manager of this platform would write it.
///
/// Windows counts 1024 bytes as one KB, all others count 1000.
#[must_use]
pub fn format_size(bytes: u64) -> String {
    const KB: u64 = if cfg!(windows) { 1024 } else { 1000 };
    const MB: u64 = KB * KB;
    const GB: u64 = MB * KB;

    if bytes >= GB {
        format_decimal_size(bytes, GB, "GB")
    } else if bytes >= MB {
        format_decimal_size(bytes, MB, "MB")
    } else if bytes >= KB {
        format_decimal_size(bytes, KB, "KB")
    } else {
        format!("{bytes} B")
    }
}

fn format_decimal_size(bytes: u64, unit: u64, suffix: &str) -> String {
    let whole = bytes / unit;
    let decimal = (bytes % unit) * 10 / unit;

    format!("{whole}.{decimal} {suffix}")
}

/// The keys that the keyboards of the platforms call by different names.
struct KeyNames {
    system: &'static str,
    alt: &'static str,
    enter: &'static str,
    backspace: &'static str,
    delete: &'static str,
    print_screen: &'static str,
}

const MACOS_KEYS: KeyNames = KeyNames {
    system: "Cmd",
    alt: "Option",
    enter: "Return",
    backspace: "Delete",
    delete: "Forward Delete",
    // What macOS receives from the key in this place on the keyboards of others.
    print_screen: "F13",
};
const WINDOWS_KEYS: KeyNames = KeyNames {
    system: "Win",
    alt: "Alt",
    enter: "Enter",
    backspace: "Backspace",
    delete: "Delete",
    print_screen: "PrtSc",
};
const LINUX_KEYS: KeyNames = KeyNames {
    system: "Super",
    ..WINDOWS_KEYS
};

/// Format a saved shortcut for compact display in action cards and fields.
///
/// The keys have the names that stand on the keyboards of this platform.
#[must_use]
pub fn display_shortcut(value: &str) -> String {
    let names = if cfg!(target_os = "macos") {
        &MACOS_KEYS
    } else if cfg!(windows) {
        &WINDOWS_KEYS
    } else {
        &LINUX_KEYS
    };

    display_shortcut_with(names, value)
}

fn display_shortcut_with(names: &KeyNames, value: &str) -> String {
    if value.trim().is_empty() {
        return "No shortcut".to_owned();
    }

    value
        .split('+')
        .map(|key| display_key(names, key.trim()))
        .collect::<Vec<_>>()
        .join("+")
}

fn display_key(names: &KeyNames, key: &str) -> String {
    let name = match key.to_ascii_lowercase().as_str() {
        "control" | "ctrl" => "Ctrl",
        "shift" => "Shift",
        "alt" | "option" => names.alt,
        "super" | "meta" | "command" | "cmd" => names.system,
        "printscreen" | "print" => names.print_screen,
        "return" | "enter" => names.enter,
        "escape" | "esc" => "Esc",
        "backspace" => names.backspace,
        "delete" => names.delete,
        "arrowup" => "Up",
        "arrowdown" => "Down",
        "arrowleft" => "Left",
        "arrowright" => "Right",
        "backquote" => "`",
        "minus" => "-",
        "equal" => "=",
        "bracketleft" => "[",
        "bracketright" => "]",
        "backslash" => "\\",
        "semicolon" => ";",
        "quote" => "'",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        _ => return spaced_key(key),
    };

    name.to_owned()
}

/// Letters look like their key, and longer names get their spaces: "Page Up", "Numpad 5".
fn spaced_key(key: &str) -> String {
    let key = key
        .strip_prefix("Key")
        .or_else(|| key.strip_prefix("Digit"))
        .filter(|cap| cap.len() == 1)
        .unwrap_or(key);
    let mut letters = key.chars();

    if let (Some(letter), None) = (letters.next(), letters.next()) {
        return letter.to_uppercase().collect();
    }

    let mut name = String::with_capacity(key.len() + 2);
    let mut previous = None;

    for letter in key.chars() {
        let is_word = letter.is_ascii_uppercase()
            || (letter.is_ascii_digit()
                && previous.is_some_and(|previous: char| previous.is_lowercase()));

        if is_word && previous.is_some() {
            name.push(' ');
        }

        name.push(letter);
        previous = Some(letter);
    }

    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_terminal_commands_line_breaks_and_direction_overrides() {
        let text = "image\u{1b}]52;c;payload\u{7}\r\n\t\u{85}\u{2028}\u{202e}gnp.exe\u{2069}";

        assert_eq!(
            safe_text(text),
            "image\\u{1b}]52;c;payload\\u{7}\\r\\n\\t\\u{85}\\u{2028}\\u{202e}gnp.exe\\u{2069}"
        );
    }

    #[test]
    fn ordinary_unicode_is_borrowed_without_changing_its_spelling() {
        let text = "Urlaub – 東京 – שלום – صورة.png";

        assert!(matches!(safe_text(text), Cow::Borrowed(value) if value == text));
    }

    #[test]
    fn long_unicode_is_truncated_at_a_character_boundary() {
        let text = "é".repeat(MAX_DISPLAY_CHARACTERS + 1);
        let display = safe_text(&text);

        assert_eq!(display.chars().count(), MAX_DISPLAY_CHARACTERS + 1);
        assert!(display.ends_with('\u{2026}'));
        assert!(matches!(
            safe_text(&"x".repeat(MAX_DISPLAY_CHARACTERS)),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn sizes_are_compact_and_readable() {
        let unit = if cfg!(windows) { 1024 } else { 1000 };

        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(unit * 3 / 2), "1.5 KB");
        assert_eq!(format_size(5 * unit * unit), "5.0 MB");
        assert_eq!(format_size(3 * unit * unit * unit), "3.0 GB");
    }

    #[test]
    fn shortcuts_are_compact_but_keep_unknown_keys() {
        assert_eq!(display_shortcut(""), "No shortcut");
        assert_eq!(display_shortcut("control+shift+v"), "Ctrl+Shift+V");
        assert_eq!(display_shortcut("Hyper"), "Hyper");
    }

    /// Other tests take their words from here, so they do not notice a wrong one.
    #[test]
    fn every_system_has_its_own_words() {
        let words = [COMPUTER, TRAY, ENTER];

        if cfg!(target_os = "macos") {
            assert_eq!(words, ["Mac", "menu bar", "Return"]);
        } else {
            assert_eq!(words, ["PC", "tray", "Enter"]);
        }
    }

    #[test]
    fn every_platform_reads_the_names_of_its_own_keyboard() {
        let everywhere = |value| {
            [MACOS_KEYS, WINDOWS_KEYS, LINUX_KEYS].map(|names| display_shortcut_with(&names, value))
        };

        assert_eq!(
            everywhere("super+shift+V"),
            ["Cmd+Shift+V", "Win+Shift+V", "Super+Shift+V"]
        );
        assert_eq!(
            everywhere("control+alt+Enter"),
            ["Ctrl+Option+Return", "Ctrl+Alt+Enter", "Ctrl+Alt+Enter"]
        );
        assert_eq!(
            everywhere("cmd + Backspace"),
            ["Cmd+Delete", "Win+Backspace", "Super+Backspace"]
        );
        assert_eq!(
            everywhere("control+shift+PrintScreen"),
            ["Ctrl+Shift+F13", "Ctrl+Shift+PrtSc", "Ctrl+Shift+PrtSc"]
        );
    }

    #[test]
    fn recorded_keys_are_named_like_their_caps() {
        for (saved, shown) in [
            ("ArrowUp", "Up"),
            ("BracketLeft", "["),
            ("Backslash", "\\"),
            ("PageDown", "Page Down"),
            ("CapsLock", "Caps Lock"),
            ("Numpad5", "Numpad 5"),
            ("NumpadAdd", "Numpad Add"),
            ("MediaPlayPause", "Media Play Pause"),
            ("F12", "F12"),
            ("KeyV", "V"),
            ("Digit4", "4"),
            ("5", "5"),
        ] {
            assert_eq!(display_shortcut(saved), shown);
        }
    }
}
