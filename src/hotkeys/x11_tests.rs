//! What an X server gives to `ShareR`, and what is left for another app.

use std::time::{Duration, Instant};

use x11rb::{
    connection::Connection as _,
    protocol::xproto::{ConnectionExt as _, GrabMode, ModMask},
    rust_connection::RustConnection,
};
use xkeysym::key;

use super::*;

/// Another app that wants the same keys.
struct OtherApp {
    connection: RustConnection,
    root: u32,
}

impl OtherApp {
    fn start() -> Self {
        let (connection, screen) = x11rb::connect(None).unwrap();
        let root = connection.setup().roots[screen].root;

        Self { connection, root }
    }

    /// Ask for a key. With any modifier it only gets one that nobody else has with any of them.
    fn takes(&self, symbol: u32, modifiers: ModMask) -> bool {
        self.connection
            .grab_key(
                false,
                self.root,
                modifiers,
                self.key(symbol),
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .unwrap()
            .check()
            .is_ok()
    }

    fn gives_back(&self, symbol: u32) {
        self.connection
            .ungrab_key(self.key(symbol), self.root, ModMask::ANY)
            .unwrap()
            .check()
            .unwrap();
    }

    fn key(&self, symbol: u32) -> u8 {
        let setup = self.connection.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let mapping = self
            .connection
            .get_keyboard_mapping(first, last - first + 1)
            .unwrap()
            .reply()
            .unwrap();
        let index = mapping
            .keysyms
            .chunks(mapping.keysyms_per_keycode.into())
            .position(|symbols| symbols.contains(&symbol))
            .unwrap();

        first + u8::try_from(index).unwrap()
    }
}

/// Shortcuts that reach the X server, which those of the other tests do not.
fn hotkeys(shortcuts: &[(ShortcutSlot, &str)]) -> Hotkeys {
    let wanted = shortcuts
        .iter()
        .map(|(slot, keys)| Shortcut {
            slot: *slot,
            keys: keys.parse().unwrap(),
        })
        .collect::<Vec<_>>();
    let mut hotkeys = Hotkeys::none();

    hotkeys.manager = GlobalHotKeyManager::new().ok();
    hotkeys.claim(&wanted);
    hotkeys
}

#[test]
#[ignore = "requires an X server"]
fn keys_that_were_only_tried_are_free_at_once() {
    let other = OtherApp::start();
    let mut hotkeys = hotkeys(&[(ShortcutSlot::Region, "control+shift+Backslash")]);

    assert_eq!(hotkeys.trial("control+shift+F7"), None);
    assert!(other.takes(key::F7, ModMask::ANY));
    assert_eq!(hotkeys.trial("control+shift+F7"), Some(DeadShortcut::Taken));

    // The keys are free as long as Caps Lock is off.
    let with_caps_lock = ModMask::CONTROL | ModMask::SHIFT | ModMask::LOCK;

    assert!(other.takes(key::F8, with_caps_lock));
    assert_eq!(hotkeys.trial("control+shift+F8"), Some(DeadShortcut::Taken));
    other.gives_back(key::F8);
    assert_eq!(hotkeys.trial("control+shift+F8"), None);
    assert!(other.takes(key::F8, ModMask::ANY));

    // Another name for the keys that work already, which have to survive that.
    assert_eq!(
        hotkeys.trial("control+shift+IntlBackslash"),
        Some(DeadShortcut::Taken)
    );
    assert!(hotkeys.are_active());
    assert!(!other.takes(key::backslash, ModMask::ANY));
}

#[test]
#[ignore = "requires an X server"]
fn refused_shortcuts_are_asked_for_once_each() {
    let other = OtherApp::start();

    for symbol in [key::F9, key::F10, key::F11] {
        assert!(other.takes(symbol, ModMask::ANY));
    }

    let mut hotkeys = hotkeys(&[
        (ShortcutSlot::Region, "control+shift+F9"),
        (ShortcutSlot::Recording, "control+shift+F10"),
        (ShortcutSlot::Screen, "control+shift+F11"),
    ]);

    assert_eq!(hotkeys.dead().len(), 3);

    // The window waits for that whenever it comes back, and every request takes 50 ms.
    let fastest = (0..5)
        .map(|_| {
            let start = Instant::now();

            assert!(!hotkeys.retry());

            start.elapsed()
        })
        .min()
        .unwrap();

    assert!(fastest < Duration::from_millis(250), "{fastest:?}");

    other.gives_back(key::F10);
    assert!(hotkeys.retry());
    assert_eq!(
        *hotkeys.dead(),
        BTreeMap::from([
            (ShortcutSlot::Region, DeadShortcut::Taken),
            (ShortcutSlot::Screen, DeadShortcut::Taken),
        ])
    );
    assert!(!other.takes(key::F10, ModMask::ANY));

    // Windows and macOS are asked for the rest together, which has to clear the reasons as well.
    other.gives_back(key::F9);
    other.gives_back(key::F11);

    let refused = std::mem::take(&mut hotkeys.refused);

    hotkeys.claim(&refused);
    assert!(hotkeys.dead().is_empty());
    assert_eq!(hotkeys.working.len(), 3);
}
