//! Every key event of the application, before the menu bar and gpui get it.
//!
//! A local monitor only sees what is sent to `ShareR` itself, and needs no permission.

use std::ptr::{NonNull, null_mut};

use async_channel::Sender;
use block2::RcBlock;
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{App, Window};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventSubtype, NSEventType};

use super::view;
use crate::app::shortcut_recorder::{
    KeyEvent,
    keys::macos::{CAPS_LOCK, MediaKey, code},
};

/// The subtype of a system event that carries a media key. `AppKit` only names its other meaning.
const MEDIA_KEY: NSEventSubtype = NSEventSubtype::ScreenChanged;

/// Reports the keys of the application while it exists.
///
/// Only modifiers go on to gpui, which would otherwise not notice when they are released.
pub(in crate::app) struct KeyboardWatch {
    monitor: Retained<AnyObject>,
}

impl KeyboardWatch {
    #[expect(unsafe_code, reason = "the monitor passes events as raw pointers")]
    pub(in crate::app) fn start(
        window: &Window,
        reports: Sender<KeyEvent>,
        _cx: &App,
    ) -> Option<Self> {
        // Without a window of the system, as in tests, there are no events either.
        view(window)?;

        let _ = reports.try_send(KeyEvent::Modifiers(global_modifiers(
            NSEvent::modifierFlags_class(),
        )));
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit passes an event that is valid during the call.
            if take_event(unsafe { event.as_ref() }, &reports) {
                null_mut()
            } else {
                event.as_ptr()
            }
        });
        let events = NSEventMask::KeyDown
            | NSEventMask::KeyUp
            | NSEventMask::FlagsChanged
            | NSEventMask::SystemDefined;

        // SAFETY: the block returns either the event it was given or null.
        unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(events, &handler) }
            .map(|monitor| Self { monitor })
    }
}

impl Drop for KeyboardWatch {
    #[expect(unsafe_code, reason = "any object could be passed as a monitor")]
    fn drop(&mut self) {
        // SAFETY: AppKit returned this object as a monitor, and it is removed only once.
        unsafe { NSEvent::removeMonitor(&self.monitor) };
    }
}

/// Report an event. Returns whether nobody else may see it.
fn take_event(event: &NSEvent, reports: &Sender<KeyEvent>) -> bool {
    let modifiers = global_modifiers(event.modifierFlags());

    match event.r#type() {
        NSEventType::KeyDown => {
            let key = event.keyCode();
            let _ = reports.try_send(KeyEvent::Down {
                key: key.into(),
                modifiers,
                code: code(key),
                repeated: event.isARepeat(),
            });

            true
        }

        NSEventType::KeyUp => {
            release(event.keyCode(), modifiers, reports);

            true
        }

        NSEventType::FlagsChanged => {
            let key = event.keyCode();

            if key == CAPS_LOCK {
                // It only says that it was pressed.
                let _ = reports.try_send(KeyEvent::Down {
                    key: key.into(),
                    modifiers,
                    code: code(key),
                    repeated: false,
                });

                release(key, modifiers, reports);
            } else {
                let _ = reports.try_send(KeyEvent::Modifiers(modifiers));
            }

            false
        }

        NSEventType::SystemDefined if event.subtype() == MEDIA_KEY => {
            let Some(media) = MediaKey::from_event(event.data1()) else {
                return false;
            };
            let _ = reports.try_send(if media.is_press {
                KeyEvent::Down {
                    key: media.key,
                    modifiers,
                    code: media.code,
                    repeated: media.is_repeat,
                }
            } else {
                KeyEvent::Up {
                    key: media.key,
                    modifiers,
                    code: media.code,
                }
            });

            true
        }

        _ => false,
    }
}

fn release(key: u16, modifiers: Modifiers, reports: &Sender<KeyEvent>) {
    let _ = reports.try_send(KeyEvent::Up {
        key: key.into(),
        modifiers,
        code: code(key),
    });
}

fn global_modifiers(flags: NSEventModifierFlags) -> Modifiers {
    [
        (NSEventModifierFlags::Control, Modifiers::CONTROL),
        (NSEventModifierFlags::Shift, Modifiers::SHIFT),
        (NSEventModifierFlags::Option, Modifiers::ALT),
        (NSEventModifierFlags::Command, Modifiers::SUPER),
    ]
    .into_iter()
    .filter_map(|(flag, modifier)| flags.contains(flag).then_some(modifier))
    .collect()
}
