//! Global shortcut registration and event mapping.

#[cfg(all(test, target_os = "linux"))]
mod x11_tests;

use std::collections::BTreeMap;

use anyhow::{Result, anyhow, bail};
use global_hotkey::{
    Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use sharer::{
    config::ShortcutConfig,
    presentation::{by_system, display_shortcut},
};

use crate::app::state::{DeadShortcut, ShortcutSlot};

const ADD_CTRL_OR_ALT: &str = by_system("Add Ctrl or Option.", "Add Ctrl or Alt.");
const ADD_CTRL_AND_ALT: &str = by_system("Add Ctrl and Option.", "Add Ctrl and Alt.");
const ADD_SHIFT_OR_ALT: &str = by_system("Add Shift or Option.", "Add Shift or Alt.");

/// Owns registered global shortcuts for the application's lifetime.
///
/// Each of them stands for itself: one that cannot be registered does not cost the others.
pub(super) struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    working: Vec<Shortcut>,
    /// They may be free later, for example when another app has ended.
    refused: Vec<Shortcut>,
    dead: BTreeMap<ShortcutSlot, DeadShortcut>,
}

/// A combination and what it is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Shortcut {
    slot: ShortcutSlot,
    keys: HotKey,
}

impl Hotkeys {
    /// Nothing, for a desktop that would never tell about pressed keys.
    pub(super) const fn none() -> Self {
        Self {
            manager: None,
            working: Vec::new(),
            refused: Vec::new(),
            dead: BTreeMap::new(),
        }
    }

    /// Register the configured global shortcuts, as many of them as possible.
    pub(super) fn register(config: &ShortcutConfig) -> Self {
        let mut hotkeys = Self::none();
        let mut wanted: Vec<Shortcut> = Vec::new();

        for slot in ShortcutSlot::ALL {
            let keys = match parse_shortcut("saved", slot.get(config)) {
                Ok(None) => continue,

                Ok(Some(keys)) => keys,

                Err(_) => {
                    hotkeys.dead.insert(slot, DeadShortcut::Unusable);
                    continue;
                }
            };

            if wanted.iter().any(|other| other.keys.id() == keys.id()) {
                hotkeys.dead.insert(slot, DeadShortcut::Repeated);
            } else {
                wanted.push(Shortcut { slot, keys });
            }
        }

        hotkeys.claim(&wanted);
        hotkeys
    }

    /// Ask once more for the shortcuts that were refused.
    ///
    /// Returns whether one of them works now, or fails for another reason.
    pub(super) fn retry(&mut self) -> bool {
        let refused = std::mem::take(&mut self.refused);
        let before = self.dead.clone();

        if cfg!(target_os = "linux") {
            // The window waits for every request to X11, and one for all of them together would
            // only fail again as long as one key is taken.
            for shortcut in refused {
                self.claim_alone(shortcut);
            }
        } else {
            self.claim(&refused);
        }

        self.dead != before
    }

    /// Why a combination would do nothing, asked before it is saved.
    ///
    /// The system is asked for it, and gets it back at once.
    /// Nothing is said against it where nobody can be asked.
    pub(super) fn trial(&mut self, shortcut: &str) -> Option<DeadShortcut> {
        let keys = parse_shortcut("new", shortcut).ok().flatten()?;

        // A second request for the own keys would be refused.
        if self
            .working
            .iter()
            .any(|other| other.keys.id() == keys.id())
        {
            return None;
        }

        let manager = self.manager()?;

        match manager.register(keys) {
            Ok(()) => {
                // On X11 the first request stays in a buffer until a second one needs an answer,
                // and no other app could have the keys before that.
                const REQUESTS: usize = if cfg!(target_os = "linux") { 2 } else { 1 };

                // They are registered again when the settings are saved.
                let _ = manager.unregister_all(&[keys; REQUESTS]);

                None
            }

            Err(Error::AlreadyRegistered(_)) => Some(taken(keys, windows_keeps_print_screen())),

            Err(_) => Some(DeadShortcut::Unusable),
        }
    }

    /// Whether any key starts something.
    pub(super) const fn are_active(&self) -> bool {
        !self.working.is_empty()
    }

    /// Why a shortcut does nothing, for each one that was asked for in vain.
    pub(super) const fn dead(&self) -> &BTreeMap<ShortcutSlot, DeadShortcut> {
        &self.dead
    }

    /// The action behind the identifier of a pressed shortcut.
    #[must_use]
    pub(super) fn action(&self, id: u32) -> Option<ShortcutSlot> {
        self.working
            .iter()
            .find(|shortcut| shortcut.keys.id() == id)
            .map(|shortcut| shortcut.slot)
    }

    /// Register each shortcut that is free, and remember why the others do nothing.
    fn claim(&mut self, wanted: &[Shortcut]) {
        if wanted.is_empty() {
            return;
        }

        // On X11 every request takes a while, so all of them go together as long as that works.
        let is_done = self.manager().is_some_and(|manager| {
            let keys = keys_of(wanted);
            let is_done = manager.register_all(&keys).is_ok();

            // It does not tell which one failed, and nobody can ask for the others twice.
            // `global-hotkey` also keeps a media key that macOS did not let it watch, and would
            // call it taken from then on.
            if !is_done {
                for keys in keys {
                    let _ = manager.unregister(keys);
                }
            }

            is_done
        });

        if is_done {
            for shortcut in wanted {
                self.dead.remove(&shortcut.slot);
            }

            self.working.extend(wanted);
        } else {
            for shortcut in wanted {
                self.claim_alone(*shortcut);
            }
        }
    }

    /// Register one shortcut if it is free, and remember otherwise why it does nothing.
    fn claim_alone(&mut self, shortcut: Shortcut) {
        let answer = self.manager().map_or(Err(None), |manager| {
            manager.register(shortcut.keys).map_err(Some)
        });
        let reason = match answer {
            Ok(()) => {
                self.dead.remove(&shortcut.slot);
                self.working.push(shortcut);

                return;
            }

            Err(Some(Error::AlreadyRegistered(_))) => {
                taken(shortcut.keys, windows_keeps_print_screen())
            }

            Err(_) => DeadShortcut::Unusable,
        };

        self.dead.insert(shortcut.slot, reason);
        self.refused.push(shortcut);
    }

    /// The connection to the system, which is made for the first request.
    fn manager(&mut self) -> Option<&GlobalHotKeyManager> {
        if self.manager.is_none() {
            self.manager = connect();
        }

        self.manager.as_ref()
    }
}

/// The connection to the system, unless this is a test.
///
/// Tests run side by side, and would take the keys away from each other and from the desktop.
fn connect() -> Option<GlobalHotKeyManager> {
    (!cfg!(test)).then(GlobalHotKeyManager::new)?.ok()
}

/// On X11 a dropped manager only ends when its thread wakes up.
/// Until then its shortcuts are still taken, and registering any of them again fails.
#[cfg(target_os = "linux")]
impl Drop for Hotkeys {
    fn drop(&mut self) {
        let mut enabled = keys_of(&self.working);

        // The last request stays in a buffer until another one needs an answer, which removing
        // a shortcut for the second time does.
        enabled.extend(enabled.first().copied());

        if let Some(manager) = &self.manager {
            let _ = manager.unregister_all(&enabled);
        }
    }
}

impl std::fmt::Debug for Hotkeys {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Hotkeys")
            .field("working", &self.working)
            .field("dead", &self.dead)
            .finish_non_exhaustive()
    }
}

/// Who is most likely to have the keys.
fn taken(keys: HotKey, windows_keeps_print_screen: bool) -> DeadShortcut {
    if windows_keeps_print_screen && keys.key == Code::PrintScreen && keys.mods.is_empty() {
        DeadShortcut::TakenByWindows
    } else {
        DeadShortcut::Taken
    }
}

/// Windows 11 opens its own screenshots with this key until somebody turns that off.
///
/// After that another program has the key, and nothing in Windows gives it back.
#[cfg(windows)]
fn windows_keeps_print_screen() -> bool {
    windows_registry::CURRENT_USER
        .open(r"Control Panel\Keyboard")
        .and_then(|keyboard| keyboard.get_u32("PrintScreenKeyForSnippingEnabled"))
        != Ok(0)
}

#[cfg(not(windows))]
const fn windows_keeps_print_screen() -> bool {
    false
}

/// What helps against all shortcuts that do nothing.
pub(super) fn remedy(dead: &BTreeMap<ShortcutSlot, DeadShortcut>) -> &'static str {
    let is_of_windows = |why: &DeadShortcut| *why == DeadShortcut::TakenByWindows;

    if !dead.values().any(is_of_windows) {
        "Choose other keys for them. ShareR also tries again whenever you return to this window."
    } else if dead.values().all(is_of_windows) {
        "Windows 11 opens its own screenshots with the Print Screen key, unless you turn that off \
         there. ShareR tries again when you return."
    } else {
        "Windows 11 opens its own screenshots with the Print Screen key, unless you turn that off \
         there. Choose other keys for the rest. ShareR tries again when you return."
    }
}

fn keys_of(shortcuts: &[Shortcut]) -> Vec<HotKey> {
    shortcuts.iter().map(|shortcut| shortcut.keys).collect()
}

/// Call `pressed` with the identifier of every registered shortcut that is pressed.
///
/// Call it once, before the first shortcut is registered.
/// The handler can only be set once per process, and events without one pile up in a queue.
pub(super) fn forward_presses(pressed: impl Fn(u32) + Send + Sync + 'static) {
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Pressed {
            pressed(event.id);
        }
    }));
}

pub(super) fn validate_shortcuts(config: &ShortcutConfig) -> Result<()> {
    let _ = parse_shortcuts(config)?;

    Ok(())
}

fn parse_shortcuts(config: &ShortcutConfig) -> Result<[Option<HotKey>; 4]> {
    let region = parse_shortcut("region", &config.region)?;
    let recording = parse_shortcut("recording", &config.recording)?;
    let screenshot = parse_shortcut("entire-screen", &config.screen)?;
    let clipboard = parse_shortcut("clipboard", &config.clipboard)?;

    let named_shortcuts = [
        ("region", region),
        ("recording", recording),
        ("entire-screen", screenshot),
        ("clipboard", clipboard),
    ];

    for (index, (name, shortcut)) in named_shortcuts.iter().enumerate() {
        if let Some((other_name, _)) = shortcut.and_then(|shortcut| {
            named_shortcuts[..index].iter().find(|(_, other_shortcut)| {
                other_shortcut.is_some_and(|other| other.id() == shortcut.id())
            })
        }) {
            bail!("{name} shortcut duplicates the {other_name} shortcut");
        }
    }

    Ok([region, recording, screenshot, clipboard])
}

fn parse_shortcut(name: &str, value: &str) -> Result<Option<HotKey>> {
    let value = value.trim();

    if value.is_empty() {
        return Ok(None);
    }

    value
        .parse()
        .map(|shortcut| Some(on_keyboard(shortcut, cfg!(target_os = "macos"))))
        .map_err(|source| anyhow!("invalid {name} shortcut: {source}"))
}

/// The key labeled Print Screen on other keyboards is F13 to macOS.
///
/// Older versions had it in their defaults there, so nothing happened.
fn on_keyboard(shortcut: HotKey, is_macos: bool) -> HotKey {
    if is_macos && shortcut.key == Code::PrintScreen {
        HotKey::new(Some(shortcut.mods), Code::F13)
    } else {
        shortcut
    }
}

/// The saved spelling of a pressed key, or `None` for a modifier on its own.
pub(super) fn captured_shortcut(modifiers: Modifiers, code: Code) -> Result<Option<String>> {
    if matches!(
        code,
        Code::AltLeft
            | Code::AltRight
            | Code::ControlLeft
            | Code::ControlRight
            | Code::ShiftLeft
            | Code::ShiftRight
            | Code::MetaLeft
            | Code::MetaRight
    ) {
        return Ok(None);
    }

    let mut shortcut = String::new();

    for (modifier, name) in [
        (Modifiers::CONTROL, "control+"),
        (Modifiers::SHIFT, "shift+"),
        (Modifiers::ALT, "alt+"),
        (Modifiers::META, "super+"),
    ] {
        if modifiers.contains(modifier) {
            shortcut.push_str(name);
        }
    }

    let code = format!("{code:?}");
    let display_code = code
        .strip_prefix("Key")
        .or_else(|| code.strip_prefix("Digit"))
        .unwrap_or(&code);

    shortcut.push_str(display_code);

    let _ = shortcut
        .parse::<HotKey>()
        .map_err(|source| anyhow!("unsupported shortcut: {source}"))?;

    Ok(Some(shortcut))
}

/// Why a combination would do harm as a global shortcut, if it would.
///
/// A global shortcut is taken away from every other program.
/// A letter on its own could not be typed any more, and Ctrl+C could not copy.
/// Only the recorder asks: a combination that was saved before keeps working.
pub(super) fn harmful_shortcut(modifiers: Modifiers, code: Code) -> Option<String> {
    let shortcut = captured_shortcut(modifiers, code).ok().flatten()?;
    let shortcut = display_shortcut(&shortcut);

    if belongs_to_system(modifiers, code) {
        return Some(format!(
            "{shortcut} belongs to the system. Choose other keys."
        ));
    }

    if let Some((command, way_out)) = common_command(modifiers, code) {
        return Some(format!("{shortcut} is {command} in most apps. {way_out}"));
    }

    let has_command_key =
        modifiers.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
    let (purpose, way_out) = if matches!(code, Code::Backspace | Code::Delete) {
        ("deleting text", "Choose other keys.")
    } else if moves_cursor(code) && !modifiers.contains(Modifiers::CONTROL | Modifiers::ALT) {
        ("moving the cursor", ADD_CTRL_AND_ALT)
    } else if types_text(code) && !has_command_key {
        ("typing", ADD_CTRL_OR_ALT)
    } else {
        return None;
    };

    Some(format!("{shortcut} is needed for {purpose}. {way_out}"))
}

/// What is lost with a combination that can be used, if something is.
///
/// With one command key it may be a command or a menu of any other program.
pub(super) fn price_of_shortcut(shortcut: &str) -> Option<String> {
    let parsed = parse_shortcut("", shortcut).ok().flatten()?;
    let is_common = [Modifiers::CONTROL, Modifiers::ALT, Modifiers::META].contains(&parsed.mods)
        && types_text(parsed.key);

    is_common.then(|| {
        let shortcut = display_shortcut(shortcut);

        format!("{shortcut} will no longer reach other apps.")
    })
}

/// Switching between windows and leaving a program has to work everywhere.
fn belongs_to_system(modifiers: Modifiers, code: Code) -> bool {
    let without_shift = modifiers.difference(Modifiers::SHIFT);

    match code {
        _ if cfg!(target_os = "macos") && takes_picture_of_macos(modifiers, code) => true,
        Code::Escape => true,
        Code::Delete => modifiers.contains(Modifiers::CONTROL | Modifiers::ALT),
        Code::Tab | Code::Space if cfg!(target_os = "macos") => without_shift == Modifiers::META,
        Code::Tab | Code::Space | Code::F4 => without_shift == Modifiers::ALT,
        _ => false,
    }
}

/// The screenshots of macOS itself. With Ctrl they go to the clipboard.
fn takes_picture_of_macos(modifiers: Modifiers, code: Code) -> bool {
    modifiers.difference(Modifiers::CONTROL) == Modifiers::META | Modifiers::SHIFT
        && matches!(
            code,
            Code::Digit3 | Code::Digit4 | Code::Digit5 | Code::Digit6
        )
}

/// What nearly every program does on Ctrl, or Command on macOS, and one more key.
const COMMON_COMMANDS: [(Code, &str); 17] = [
    (Code::KeyA, "Select all"),
    (Code::KeyC, "Copy"),
    (Code::KeyF, "Find"),
    (Code::KeyN, "New"),
    (Code::KeyO, "Open"),
    (Code::KeyP, "Print"),
    (Code::KeyQ, "Quit"),
    (Code::KeyR, "Reload"),
    (Code::KeyS, "Save"),
    (Code::KeyT, "New tab"),
    (Code::KeyV, "Paste"),
    (Code::KeyW, "Close"),
    (Code::KeyX, "Cut"),
    (Code::KeyY, "Redo"),
    (Code::KeyZ, "Undo"),
    (Code::Enter, "Send"),
    (Code::F4, "Close"),
];

/// The command that nearly every program has on these keys, and what to press instead.
fn common_command(modifiers: Modifiers, code: Code) -> Option<(&'static str, &'static str)> {
    const COMMAND: Modifiers = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };

    if modifiers.is_empty() {
        let command = match code {
            Code::F1 => "Help",
            Code::F5 => "Reload",
            _ => return None,
        };

        return Some((command, ADD_CTRL_OR_ALT));
    }

    if code == Code::Tab && modifiers.difference(Modifiers::SHIFT) == Modifiers::CONTROL {
        let command = if modifiers.contains(Modifiers::SHIFT) {
            "Previous tab"
        } else {
            "Next tab"
        };

        return Some((command, "Choose other keys."));
    }

    if modifiers != COMMAND {
        return None;
    }

    let of_macos: &[_] = if cfg!(target_os = "macos") {
        &[(Code::KeyH, "Hide"), (Code::KeyM, "Minimize")]
    } else {
        &[]
    };

    COMMON_COMMANDS
        .iter()
        .chain(of_macos)
        .find(|(key, _)| *key == code)
        .map(|(_, command)| (*command, ADD_SHIFT_OR_ALT))
}

const fn moves_cursor(code: Code) -> bool {
    matches!(
        code,
        Code::ArrowDown
            | Code::ArrowLeft
            | Code::ArrowRight
            | Code::ArrowUp
            | Code::End
            | Code::Home
            | Code::PageDown
            | Code::PageUp
    )
}

fn types_text(code: Code) -> bool {
    let name = format!("{code:?}");

    // `KeyA`, `Digit1`, and `Numpad1` each name a whole group.
    ["Key", "Digit", "Numpad", "Bracket", "Intl"]
        .iter()
        .any(|group| name.starts_with(group))
        || matches!(
            code,
            Code::Backquote
                | Code::Backslash
                | Code::Comma
                | Code::Enter
                | Code::Equal
                | Code::Minus
                | Code::Period
                | Code::Quote
                | Code::Semicolon
                | Code::Slash
                | Code::Space
                | Code::Tab
        )
}

/// Whether two spellings name the same combination. Shortcuts that are off never do.
pub(super) fn is_same_shortcut(one: &str, other: &str) -> bool {
    let id = |shortcut| {
        parse_shortcut("", shortcut)
            .ok()
            .flatten()
            .map(|shortcut| shortcut.id())
    };

    id(one).is_some_and(|one| id(other) == Some(one))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_print_screen_key_on_its_own_can_belong_to_windows() {
        // A Mac has F13 in the place of this key, and nothing there belongs to Windows.
        let who = |keys: &str, windows_keeps_it| taken(keys.parse().unwrap(), windows_keeps_it);

        assert_eq!(who("PrintScreen", true), DeadShortcut::TakenByWindows);
        assert_eq!(who("PrintScreen", false), DeadShortcut::Taken);
        assert_eq!(who("control+PrintScreen", true), DeadShortcut::Taken);
        assert_eq!(who("control+shift+R", true), DeadShortcut::Taken);
    }

    #[test]
    fn every_dead_shortcut_gets_advice_that_helps() {
        let advice = |reasons: &[DeadShortcut]| {
            let slots = [ShortcutSlot::Screen, ShortcutSlot::Region];

            remedy(&slots.into_iter().zip(reasons.iter().copied()).collect())
        };
        let (mine, others) = (DeadShortcut::TakenByWindows, DeadShortcut::Taken);

        for (reasons, names_windows, names_keys) in [
            (&[mine][..], true, false),
            (&[mine, others], true, true),
            (&[others], false, true),
        ] {
            let advice = advice(reasons);

            assert_eq!(advice.contains("Windows"), names_windows, "{advice}");
            assert_eq!(advice.contains("other keys"), names_keys, "{advice}");
        }
    }

    #[test]
    fn duplicate_shortcuts_name_both_conflicting_actions() {
        let mut config = ShortcutConfig::default();

        config.clipboard.clone_from(&config.screen);
        let error = parse_shortcuts(&config).unwrap_err();

        assert_eq!(
            error.to_string(),
            "clipboard shortcut duplicates the entire-screen shortcut"
        );
    }

    #[test]
    fn empty_shortcuts_are_disabled_and_do_not_conflict() {
        let config = ShortcutConfig {
            region: String::new(),
            recording: "  ".to_owned(),
            screen: String::new(),
            clipboard: String::new(),
        };

        assert_eq!(parse_shortcuts(&config).unwrap(), [None; 4]);
        assert!(!Hotkeys::register(&config).are_active());
    }

    #[test]
    fn captured_shortcuts_are_canonical_and_ignore_modifier_only_presses() {
        let modifiers = Modifiers::CONTROL | Modifiers::SHIFT;

        assert_eq!(
            captured_shortcut(modifiers, Code::KeyV).unwrap(),
            Some("control+shift+V".to_owned())
        );
        assert_eq!(
            captured_shortcut(modifiers, Code::ControlLeft).unwrap(),
            None
        );
        assert_eq!(
            captured_shortcut(Modifiers::empty(), Code::PrintScreen).unwrap(),
            Some("PrintScreen".to_owned())
        );
    }

    #[test]
    fn the_key_of_the_system_keeps_its_saved_name() {
        let held = Modifiers::META | Modifiers::SHIFT;
        let saved = captured_shortcut(held, Code::Digit2).unwrap().unwrap();

        assert_eq!(saved, "shift+super+2");

        // Settings of every version have the first one, and `global-hotkey` writes the second one.
        for spelling in ["super+shift+2", "meta+shift+2", "command+shift+2"] {
            assert!(is_same_shortcut(&saved, spelling), "{spelling}");
        }

        assert!(price_of_shortcut("super+K").is_some());
    }

    #[test]
    fn keys_for_typing_are_refused_until_a_command_key_joins_them() {
        let refused = |modifiers, code| harmful_shortcut(modifiers, code);

        assert_eq!(
            refused(Modifiers::SHIFT, Code::KeyA).as_deref(),
            Some(format!("Shift+A is needed for typing. {ADD_CTRL_OR_ALT}").as_str())
        );
        assert_eq!(
            refused(Modifiers::empty(), Code::Home).as_deref(),
            Some(format!("Home is needed for moving the cursor. {ADD_CTRL_AND_ALT}").as_str())
        );

        for code in [Code::Digit4, Code::Numpad4, Code::Comma, Code::BracketLeft] {
            assert!(refused(Modifiers::empty(), code).is_some());
            assert_eq!(refused(Modifiers::ALT, code), None);
        }

        for code in [Code::PrintScreen, Code::F9, Code::Pause, Code::ScrollLock] {
            assert_eq!(refused(Modifiers::empty(), code), None);
        }
    }

    #[test]
    fn editing_commands_of_other_programs_are_refused() {
        let command = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };

        for (code, name) in [
            (Code::KeyA, "Select all"),
            (Code::KeyC, "Copy"),
            (Code::KeyF, "Find"),
            (Code::KeyN, "New"),
            (Code::KeyP, "Print"),
            (Code::KeyR, "Reload"),
            (Code::KeyS, "Save"),
            (Code::KeyT, "New tab"),
            (Code::KeyV, "Paste"),
            (Code::KeyW, "Close"),
            (Code::KeyX, "Cut"),
            (Code::KeyZ, "Undo"),
            (Code::Enter, "Send"),
        ] {
            let reason = harmful_shortcut(command, code).unwrap();

            assert!(reason.contains(name) && reason.ends_with(ADD_SHIFT_OR_ALT));
            assert_eq!(harmful_shortcut(command | Modifiers::SHIFT, code), None);
        }

        for (modifiers, code) in [
            (Modifiers::empty(), Code::F5),
            (Modifiers::CONTROL, Code::Tab),
            (Modifiers::CONTROL | Modifiers::SHIFT, Code::Tab),
            (Modifiers::CONTROL, Code::ArrowLeft),
            (Modifiers::ALT, Code::ArrowLeft),
            (Modifiers::CONTROL, Code::Backspace),
            (Modifiers::SHIFT, Code::Delete),
        ] {
            assert!(
                harmful_shortcut(modifiers, code).is_some(),
                "{modifiers:?} {code:?}"
            );
        }

        assert_eq!(harmful_shortcut(command, Code::KeyK), None);
    }

    #[test]
    fn keys_of_the_system_cannot_be_taken() {
        const COMMAND: Modifiers = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::ALT
        };

        for (modifiers, code) in [
            (COMMAND, Code::Tab),
            (COMMAND | Modifiers::SHIFT, Code::Tab),
            (COMMAND, Code::Space),
            (Modifiers::CONTROL | Modifiers::ALT, Code::Delete),
            (Modifiers::CONTROL | Modifiers::SHIFT, Code::Escape),
        ] {
            let reason = harmful_shortcut(modifiers, code).unwrap_or_default();

            assert!(reason.contains("belongs to the system"), "{code:?}");
        }
    }

    #[test]
    fn print_screen_is_the_key_that_macos_reports_for_it() {
        let saved = "control+PrintScreen".parse::<HotKey>().unwrap();

        assert_eq!(
            on_keyboard(saved, true),
            HotKey::new(Some(Modifiers::CONTROL), Code::F13)
        );
        assert_eq!(on_keyboard(saved, false), saved);
    }

    #[test]
    fn the_screenshots_of_macos_stay_with_macos() {
        const BOTH: Modifiers = Modifiers::META.union(Modifiers::SHIFT);

        for code in [Code::Digit3, Code::Digit4, Code::Digit5, Code::Digit6] {
            assert!(takes_picture_of_macos(BOTH, code));
            assert!(takes_picture_of_macos(BOTH | Modifiers::CONTROL, code));
            assert!(!takes_picture_of_macos(Modifiers::META, code));
        }

        // The defaults of ShareR lie beside them.
        for code in [Code::Digit1, Code::Digit2, Code::Digit7] {
            assert!(!takes_picture_of_macos(BOTH, code));
        }
    }

    #[test]
    fn a_common_combination_has_a_price() {
        let price = price_of_shortcut("control+K").unwrap();

        assert!(price.ends_with("K will no longer reach other apps."));
        assert!(price_of_shortcut("alt+F").is_some());

        for quiet in ["control+shift+K", "control+F9", "PrintScreen", ""] {
            assert_eq!(price_of_shortcut(quiet), None, "{quiet}");
        }
    }

    #[test]
    fn spellings_of_one_combination_are_the_same_shortcut() {
        assert!(is_same_shortcut("control+shift+V", "Shift+Ctrl+KeyV"));
        assert!(!is_same_shortcut("control+shift+V", "control+V"));
        assert!(!is_same_shortcut("", ""));
    }
}
