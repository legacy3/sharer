//! The keyboard while a new global shortcut is recorded.
//!
//! gpui reports what a key types, but global shortcuts need to know which key it is.
//! On Windows it does not even mention `PrintScreen`.
//! Each platform therefore watches the keyboard itself, next to gpui.
//! What is left to gpui is to keep the keys away from the interface.
//!
//! [`super::desktop::Desktop`] decides what a recorded key means.

pub(super) mod keys;
#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::BTreeSet, rc::Rc, time::Duration};

use async_channel::{Receiver, Sender};
use global_hotkey::hotkey::{Code, Modifiers};
use gpui_kit::{App, AppContext as _, Entity, Keystroke, Subscription, Task, Window};

use super::native::KeyboardWatch;

/// How often gpui is asked for the modifiers when nothing else reports them.
const MODIFIER_INTERVAL: Duration = Duration::from_millis(30);
/// Longer than a held key usually waits before it is repeated for the first time.
const FIRST_REPEAT: Duration = Duration::from_millis(800);
/// Longer than it waits between two repeats.
const NEXT_REPEAT: Duration = Duration::from_millis(300);

/// What the keyboard did while a shortcut is recorded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecordedKey {
    /// These modifiers are held so far, and no other key is.
    Held(Modifiers),
    /// A key was pressed and released, together with the modifiers it was pressed with.
    ///
    /// There is no code when global shortcuts cannot use the key.
    Pressed {
        modifiers: Modifiers,
        code: Option<Code>,
    },
    /// The keyboard belongs to another window now, which ends the recording.
    FocusLost,
}

/// Takes the whole keyboard until it is dropped.
///
/// The owner passes what it hears on to [`super::desktop::Desktop`]:
///
/// - [`RecordedKey::Pressed`] to `record_shortcut_key`.
/// - [`RecordedKey::FocusLost`] to `finish_shortcut_recording`.
///
/// It drops the recorder as soon as the controller no longer records.
#[must_use = "the keyboard is released when the recorder is dropped"]
pub(crate) struct ShortcutRecorder {
    events: Receiver<KeyEvent>,
    _source: Source,
    _interceptor: Subscription,
    _focus: Entity<FocusWatch>,
    _report: Task<()>,
}

/// Where the keys come from.
enum Source {
    Platform {
        _watch: KeyboardWatch,
    },
    /// Only gpui knows about the keys, and the modifiers have to be asked for.
    Names {
        _modifiers: Task<()>,
    },
}

/// Hears when the window gains or loses the keyboard. Only entities can.
struct FocusWatch {
    _activation: Subscription,
}

/// What a platform reports. Keys are told apart by any number that a key keeps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum KeyEvent {
    /// These modifiers are held now.
    Modifiers(Modifiers),
    /// Any other key went down, or `repeated` itself because it is still down.
    Down {
        key: u32,
        modifiers: Modifiers,
        code: Option<Code>,
        repeated: bool,
    },
    Up {
        key: u32,
        modifiers: Modifiers,
        code: Option<Code>,
    },
    FocusLost,
}

impl ShortcutRecorder {
    /// Take the keyboard of a window and report every key to `on_key`.
    ///
    /// A key is only reported once it is released.
    /// Until then its repeats could act on the interface once the recording is over.
    /// They would also trigger the shortcuts that become active again.
    pub(crate) fn start(
        window: &mut Window,
        cx: &mut App,
        on_key: impl Fn(RecordedKey, &mut Window, &mut App) + 'static,
    ) -> Self {
        let (reports, events) = async_channel::unbounded();
        let watch = KeyboardWatch::start(window, reports.clone(), cx);
        let names = watch.is_none().then(|| reports.clone());
        let source = watch.map_or_else(
            || Source::Names {
                _modifiers: watch_modifiers(window, cx, reports.clone()),
            },
            |watch| Source::Platform { _watch: watch },
        );
        let focus = cx.new(|cx| FocusWatch {
            _activation: cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    let _ = reports.try_send(KeyEvent::FocusLost);
                }
            }),
        });

        Self {
            events: events.clone(),
            _source: source,
            _interceptor: intercept(window, cx, names),
            _focus: focus,
            _report: report(window, cx, events, on_key),
        }
    }
}

impl Drop for ShortcutRecorder {
    fn drop(&mut self) {
        // The callback may be the one that drops the recorder. It must not be called again
        // for keys that are already waiting.
        self.events.close();
    }
}

/// Keep every key of the window away from key bindings and text fields.
fn intercept(window: &Window, cx: &mut App, names: Option<Sender<KeyEvent>>) -> Subscription {
    let recording = window.window_handle().window_id();

    cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle().window_id() != recording {
            return;
        }

        if let Some(reports) = &names
            && !event.keystroke.is_modifier_key()
        {
            for event in named_key(&event.keystroke, window.modifiers()) {
                let _ = reports.try_send(event);
            }

            swallow_repeats(&event.keystroke, window, cx);
        }

        cx.stop_propagation();
    })
}

/// Keep a key away from the interface while it is held, even after the recording.
///
/// gpui only mentions its release to the focused element.
/// A key that is held no longer is therefore one that is not repeated any more.
fn swallow_repeats(held: &Keystroke, window: &Window, cx: &mut App) {
    let recording = window.window_handle().window_id();
    let held = held.clone();
    let repeated = Rc::new(Cell::new(false));
    let was_repeated = Rc::clone(&repeated);
    let interceptor = cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle().window_id() == recording && event.keystroke == held {
            repeated.set(true);
            cx.stop_propagation();
        }
    });

    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_REPEAT).await;

        while was_repeated.take() {
            cx.background_executor().timer(NEXT_REPEAT).await;
        }

        drop(interceptor);
    })
    .detach();
}

/// Tell the owner what happened, outside of the event that made it happen.
fn report(
    window: &Window,
    cx: &App,
    events: Receiver<KeyEvent>,
    on_key: impl Fn(RecordedKey, &mut Window, &mut App) + 'static,
) -> Task<()> {
    window.spawn(cx, async move |cx| {
        let mut keys = Keys::default();

        loop {
            let Ok(event) = events.recv().await else {
                break;
            };

            if events.is_closed() {
                break;
            }

            if let Some(recorded) = keys.handle(event)
                && cx
                    .update(|window, cx| on_key(recorded, window, cx))
                    .is_err()
            {
                break;
            }
        }
    })
}

/// Which keys are down.
#[derive(Debug, Default)]
struct Keys {
    /// Down since before the recording. Neither their repeats nor their release count.
    ignored: BTreeSet<u32>,
    /// The key that will be reported once it is released.
    pressed: Option<(u32, RecordedKey)>,
    modifiers: Modifiers,
}

impl Keys {
    fn handle(&mut self, event: KeyEvent) -> Option<RecordedKey> {
        match event {
            KeyEvent::Modifiers(modifiers) => {
                let changed = std::mem::replace(&mut self.modifiers, modifiers) != modifiers;

                // They are released one after the other, before or after the key itself.
                (changed && self.pressed.is_none()).then_some(RecordedKey::Held(modifiers))
            }

            KeyEvent::Down {
                key,
                modifiers,
                code,
                repeated,
            } => {
                if self.pressed.is_none() {
                    if repeated {
                        self.ignored.insert(key);
                    } else if !self.ignored.contains(&key) {
                        self.pressed = Some((key, RecordedKey::Pressed { modifiers, code }));
                    }
                }

                None
            }

            KeyEvent::Up {
                key,
                modifiers,
                code,
            } => {
                if self.ignored.remove(&key) {
                    return None;
                }

                match self.pressed {
                    Some((pressed, recorded)) => (pressed == key).then(|| {
                        self.pressed = None;

                        recorded
                    }),

                    // Windows only reports that this key was released.
                    None => (code == Some(Code::PrintScreen))
                        .then_some(RecordedKey::Pressed { modifiers, code }),
                }
            }

            KeyEvent::FocusLost => {
                // Whatever is released from now on is reported to somebody else.
                *self = Self::default();

                Some(RecordedKey::FocusLost)
            }
        }
    }
}

/// Make a key of the name that gpui gives it.
///
/// The recorder does not hear when the key is released, so it is released at once.
/// The key that started the recording is up by then, because gpui clicks on its release.
fn named_key(keystroke: &Keystroke, held: gpui_kit::Modifiers) -> [KeyEvent; 2] {
    // Every key is released before the next one is pressed, so one number does for all.
    const KEY: u32 = 0;

    let modifiers = global_modifiers(held) | global_modifiers(keystroke.modifiers);
    let code = keys::names::code(keystroke);

    [
        KeyEvent::Down {
            key: KEY,
            modifiers,
            code,
            repeated: false,
        },
        KeyEvent::Up {
            key: KEY,
            modifiers,
            code,
        },
    ]
}

fn watch_modifiers(window: &Window, cx: &App, reports: Sender<KeyEvent>) -> Task<()> {
    window.spawn(cx, async move |cx| {
        let mut last = Modifiers::empty();

        while let Ok(held) = cx.update(|window, _| global_modifiers(window.modifiers())) {
            // Only changes, so that modifiers from before the focus was lost stay forgotten.
            if held != last {
                last = held;
                let _ = reports.try_send(KeyEvent::Modifiers(held));
            }

            cx.background_executor().timer(MODIFIER_INTERVAL).await;
        }
    })
}

fn global_modifiers(held: gpui_kit::Modifiers) -> Modifiers {
    [
        (held.control, Modifiers::CONTROL),
        (held.shift, Modifiers::SHIFT),
        (held.alt, Modifiers::ALT),
        (held.platform, Modifiers::SUPER),
    ]
    .into_iter()
    .filter_map(|(is_held, modifier)| is_held.then_some(modifier))
    .collect()
}
