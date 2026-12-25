//! The keys of a window, straight from the X server.
//!
//! X11 lets several clients ask for the keys of the same window.
//! This one gets the key numbers, while gpui keeps receiving what it always does.
//! A grab of the keyboard would look to gpui as if the window lost the focus.

use std::time::Duration;

use anyhow::Result;
use async_channel::Sender;
use global_hotkey::hotkey::{Code, Modifiers};
use gpui_kit::{App, Task, Window};
use x11rb::{
    connection::Connection as _,
    protocol::{
        Event,
        xkb::{self, ConnectionExt as _},
        xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask, KeyButMask},
    },
    rust_connection::RustConnection,
};
use xkeysym::key;

use super::x11_window_id;
use crate::app::shortcut_recorder::{
    KeyEvent,
    keys::x11::{Layout, LayoutKey},
};

const POLL_INTERVAL: Duration = Duration::from_millis(15);

/// Reports the keys of a window while it exists.
///
/// There is none for a Wayland window.
/// Wayland only tells the connection that owns the window, and that one belongs to gpui.
pub(in crate::app) struct KeyboardWatch {
    _poll: Task<()>,
}

impl KeyboardWatch {
    pub(in crate::app) fn start(
        window: &Window,
        reports: Sender<KeyEvent>,
        cx: &App,
    ) -> Option<Self> {
        let keyboard = Keyboard::listen(x11_window_id(window)?).ok()?;
        let held = keyboard.held().ok()?;

        for event in held {
            let _ = reports.try_send(event);
        }

        Some(Self {
            _poll: cx.spawn(async move |cx| {
                loop {
                    let events = keyboard.events();

                    // gpui gets the same keys through its own connection. It has to swallow
                    // them before a report can end the recording.
                    cx.background_executor().timer(POLL_INTERVAL).await;

                    // Without the server there is nothing left to record.
                    let is_alive = events.is_ok();

                    for event in events.unwrap_or_else(|_| vec![KeyEvent::FocusLost]) {
                        let _ = reports.try_send(event);
                    }

                    if !is_alive {
                        break;
                    }
                }
            }),
        })
    }
}

/// The keys of a region selection that were down before this window got the keyboard.
///
/// They may belong to another program. The server repeats one like a new press all the same.
pub(in crate::app) fn held_keys(window: &Window) -> Vec<&'static str> {
    let read = || {
        x11_window_id(window)?;

        let keyboard = Keyboard::connect().ok()?;
        let layout = keyboard.layout().ok()?;

        Some(selection_keys(&layout, keyboard.pressed().ok()?))
    };

    read().unwrap_or_default()
}

/// Those of the pressed keys that a region selection knows, by the names from gpui.
fn selection_keys(layout: &Layout, pressed: impl Iterator<Item = u8>) -> Vec<&'static str> {
    pressed
        .filter_map(|key| match layout.symbol(key)? {
            key::Return | key::KP_Enter => Some("enter"),
            key::Escape => Some("escape"),
            key::space => Some("space"),
            key::c => Some("c"),
            _ => None,
        })
        .collect()
}

/// A connection that only receives the keys of one window.
struct Keyboard {
    connection: RustConnection,
    root: u32,
}

impl Keyboard {
    fn connect() -> Result<Self> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;

        Ok(Self { connection, root })
    }

    fn listen(window: u32) -> Result<Self> {
        let keyboard = Self::connect()?;
        let connection = &keyboard.connection;
        let repeats = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let unchanged = xkb::BoolCtrl::default();

        // Otherwise a repeated key looks as if it was released and pressed again.
        connection.xkb_use_extension(1, 0)?.reply()?;
        connection
            .xkb_per_client_flags(
                xkb::ID::USE_CORE_KBD.into(),
                repeats,
                repeats,
                unchanged,
                unchanged,
                unchanged,
            )?
            .reply()?;
        connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE),
            )?
            .check()?;

        Ok(keyboard)
    }

    /// The numbers of all keys that are down at this moment.
    fn pressed(&self) -> Result<impl Iterator<Item = u8>> {
        let pressed = self.connection.query_keymap()?.reply()?.keys;

        Ok((0..=u8::MAX).filter(move |key| pressed[usize::from(key / 8)] & (1 << (key % 8)) != 0))
    }

    /// The keys that were already down before anybody listened.
    fn held(&self) -> Result<Vec<KeyEvent>> {
        let layout = self.layout()?;
        let modifiers = self.modifiers()?;
        let mut events = vec![KeyEvent::Modifiers(modifiers)];

        events.extend(
            self.pressed()?
                .filter(|key| layout.key(*key) != LayoutKey::Modifier)
                .map(|key| KeyEvent::Down {
                    key: key.into(),
                    modifiers,
                    code: None,
                    repeated: true,
                }),
        );

        Ok(events)
    }

    /// Everything that happened since the last call.
    fn events(&self) -> Result<Vec<KeyEvent>> {
        let mut events = Vec::new();

        while let Some(event) = self.connection.poll_for_event()? {
            let (key, is_press) = match event {
                Event::KeyPress(key) => (key, true),
                Event::KeyRelease(key) => (key, false),
                _ => continue,
            };

            // The layout may have changed since the last key.
            events.push(match self.layout()?.key(key.detail) {
                LayoutKey::Modifier => KeyEvent::Modifiers(self.modifiers()?),
                LayoutKey::Other(code) => key_event(key.detail, key.state, code, is_press),
            });
        }

        Ok(events)
    }

    fn layout(&self) -> Result<Layout> {
        let setup = self.connection.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let mapping = self
            .connection
            .get_keyboard_mapping(first, last - first + 1)?
            .reply()?;

        Ok(Layout::new(
            first,
            mapping.keysyms_per_keycode,
            mapping.keysyms,
        ))
    }

    /// The modifiers that are held at this moment.
    ///
    /// The event of a modifier only knows those that were held before it.
    fn modifiers(&self) -> Result<Modifiers> {
        let pointer = self.connection.query_pointer(self.root)?.reply()?;

        Ok(global_modifiers(pointer.mask))
    }
}

fn key_event(key: u8, state: KeyButMask, code: Option<Code>, is_press: bool) -> KeyEvent {
    let key = key.into();
    let modifiers = global_modifiers(state);
    // Global shortcuts ignore AltGr, so this one would react to the key without it as well.
    let code = code.filter(|_| !state.contains(KeyButMask::MOD5));

    if is_press {
        KeyEvent::Down {
            key,
            modifiers,
            code,
            repeated: false,
        }
    } else {
        KeyEvent::Up {
            key,
            modifiers,
            code,
        }
    }
}

/// `global-hotkey` compares these four and nothing else.
fn global_modifiers(state: KeyButMask) -> Modifiers {
    [
        (KeyButMask::CONTROL, Modifiers::CONTROL),
        (KeyButMask::SHIFT, Modifiers::SHIFT),
        (KeyButMask::MOD1, Modifiers::ALT),
        (KeyButMask::MOD4, Modifiers::SUPER),
    ]
    .into_iter()
    .filter_map(|(mask, modifier)| state.contains(mask).then_some(modifier))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The server repeats only one of them, and does not say which one it will be.
    #[test]
    fn every_held_key_of_a_selection_is_found() {
        let symbols = vec![key::Escape, key::a, key::Return, key::c, key::space];
        let layout = Layout::new(9, 1, symbols);

        assert_eq!(selection_keys(&layout, 9..=11), ["escape", "enter"]);
        assert_eq!(selection_keys(&layout, 10..=13), ["enter", "c", "space"]);
    }
}
