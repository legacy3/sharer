use global_hotkey::hotkey::{Code, Modifiers};

use super::{KeyEvent, Keys, RecordedKey};

const CONTROL: Modifiers = Modifiers::CONTROL;

const fn down(key: u32, code: Code) -> KeyEvent {
    KeyEvent::Down {
        key,
        modifiers: CONTROL,
        code: Some(code),
        repeated: false,
    }
}

const fn repeat(key: u32) -> KeyEvent {
    KeyEvent::Down {
        key,
        modifiers: Modifiers::empty(),
        code: None,
        repeated: true,
    }
}

const fn up(key: u32, code: Code) -> KeyEvent {
    KeyEvent::Up {
        key,
        modifiers: Modifiers::empty(),
        code: Some(code),
    }
}

const fn pressed(modifiers: Modifiers, code: Code) -> RecordedKey {
    RecordedKey::Pressed {
        modifiers,
        code: Some(code),
    }
}

fn record(events: impl IntoIterator<Item = KeyEvent>) -> Vec<RecordedKey> {
    let mut keys = Keys::default();

    events
        .into_iter()
        .filter_map(|event| keys.handle(event))
        .collect()
}

#[test]
fn a_key_is_reported_with_the_modifiers_of_its_press() {
    assert_eq!(
        record([
            KeyEvent::Modifiers(CONTROL),
            KeyEvent::Modifiers(CONTROL),
            down(1, Code::KeyA),
            repeat(1),
            down(2, Code::KeyB),
            KeyEvent::Modifiers(Modifiers::empty()),
            up(2, Code::KeyB),
            up(1, Code::KeyA),
        ]),
        [RecordedKey::Held(CONTROL), pressed(CONTROL, Code::KeyA)]
    );
}

#[test]
fn the_key_that_started_the_recording_is_ignored_until_it_is_released() {
    assert_eq!(
        record([
            repeat(1),
            // The X server does not mark repeats.
            down(1, Code::Enter),
            up(1, Code::Enter),
        ]),
        []
    );
    assert_eq!(
        record([
            repeat(1),
            up(1, Code::Enter),
            down(1, Code::Enter),
            up(1, Code::Enter),
        ]),
        [pressed(CONTROL, Code::Enter)]
    );
}

#[test]
fn print_screen_is_accepted_when_it_is_released() {
    assert_eq!(
        record([up(1, Code::PrintScreen)]),
        [pressed(Modifiers::empty(), Code::PrintScreen)]
    );
    assert_eq!(
        record([down(1, Code::PrintScreen), up(1, Code::PrintScreen)]),
        [pressed(CONTROL, Code::PrintScreen)]
    );
    assert_eq!(record([up(1, Code::KeyA)]), []);
}

#[test]
fn nothing_stays_held_when_the_window_loses_the_keyboard() {
    assert_eq!(
        record([
            KeyEvent::Modifiers(CONTROL),
            down(1, Code::KeyA),
            KeyEvent::FocusLost,
            KeyEvent::Modifiers(CONTROL),
            up(1, Code::KeyA),
        ]),
        [
            RecordedKey::Held(CONTROL),
            RecordedKey::FocusLost,
            RecordedKey::Held(CONTROL)
        ]
    );
}

#[cfg(feature = "driver")]
mod window {
    //! The recorder in a window of the test platform, where only gpui knows about the keys.

    use std::{cell::RefCell, rc::Rc};

    use global_hotkey::hotkey::{Code, Modifiers};
    use gpui_kit::{
        AnyWindowHandle, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
        KeyBinding, ParentElement as _, Render, Styled as _, TestAppContext, Window, actions, div,
    };

    use super::{
        super::{FIRST_REPEAT, MODIFIER_INTERVAL, NEXT_REPEAT, RecordedKey, ShortcutRecorder},
        pressed,
    };

    actions!(recorder_test, [Escaped]);

    type Seen<T> = Rc<RefCell<Vec<T>>>;

    /// Stands for the settings page.
    struct Page {
        focus: FocusHandle,
        escaped: Seen<()>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let escaped = Rc::clone(&self.escaped);

            div()
                .size_full()
                .track_focus(&self.focus)
                .on_action(move |_: &Escaped, _, _| escaped.borrow_mut().push(()))
                .child("page")
        }
    }

    fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Seen<()>) {
        let escaped = Seen::default();
        let window = cx.add_window(|window, cx| {
            let focus = cx.focus_handle();

            window.focus(&focus, cx);
            window.activate_window();

            Page {
                focus,
                escaped: Rc::clone(&escaped),
            }
        });

        cx.update(|cx| cx.bind_keys([KeyBinding::new("escape", Escaped, None)]));
        cx.run_until_parked();

        (window.into(), escaped)
    }

    fn start(
        window: AnyWindowHandle,
        cx: &mut TestAppContext,
        on_key: impl Fn(RecordedKey, &mut Window, &mut App) + 'static,
    ) -> ShortcutRecorder {
        window
            .update(cx, |_, window, cx| {
                ShortcutRecorder::start(window, cx, on_key)
            })
            .unwrap()
    }

    #[gpui_kit::test]
    fn keys_only_reach_the_page_after_the_recording(cx: &mut TestAppContext) {
        let (window, escaped) = open(cx);
        let seen = Seen::default();
        let reports = Rc::clone(&seen);
        let recorder = start(window, cx, move |key, _, _| reports.borrow_mut().push(key));

        cx.simulate_keystrokes(window, "escape ctrl-shift-a");
        cx.run_until_parked();

        assert_eq!(
            *seen.borrow(),
            [
                pressed(Modifiers::empty(), Code::Escape),
                pressed(Modifiers::CONTROL | Modifiers::SHIFT, Code::KeyA),
            ]
        );
        assert!(escaped.borrow().is_empty());

        drop(recorder);
        cx.executor().advance_clock(FIRST_REPEAT);
        cx.simulate_keystrokes(window, "escape");

        assert_eq!(escaped.borrow().len(), 1);
    }

    #[gpui_kit::test]
    fn a_key_that_is_still_held_after_the_recording_does_nothing(cx: &mut TestAppContext) {
        let (window, escaped) = open(cx);
        let recorder = start(window, cx, |_, _, _| {});

        cx.simulate_keystrokes(window, "escape");
        drop(recorder);

        for pause in [
            FIRST_REPEAT / 2,
            FIRST_REPEAT / 3,
            NEXT_REPEAT,
            NEXT_REPEAT / 5,
        ] {
            cx.executor().advance_clock(pause);
            cx.simulate_keystrokes(window, "escape");
        }

        assert!(escaped.borrow().is_empty());

        cx.executor().advance_clock(NEXT_REPEAT * 2);
        cx.simulate_keystrokes(window, "escape");

        assert_eq!(escaped.borrow().len(), 1);
    }

    #[gpui_kit::test]
    fn only_the_newest_recorder_reports(cx: &mut TestAppContext) {
        let (window, _) = open(cx);
        let (first, second) = (Seen::default(), Seen::default());
        let reports = Rc::clone(&first);
        let mut recorder = start(window, cx, move |key, _, _| reports.borrow_mut().push(key));
        let reports = Rc::clone(&second);
        // The new one takes over before the old one is dropped.
        let newer = start(window, cx, move |key, _, _| reports.borrow_mut().push(key));

        drop(std::mem::replace(&mut recorder, newer));
        cx.simulate_keystrokes(window, "f13");
        cx.run_until_parked();

        assert!(first.borrow().is_empty());
        assert_eq!(*second.borrow(), [pressed(Modifiers::empty(), Code::F13)]);
    }

    #[gpui_kit::test]
    fn a_recorder_may_outlive_its_window(cx: &mut TestAppContext) {
        let (window, _) = open(cx);
        let seen = Seen::default();
        let reports = Rc::clone(&seen);
        let recorder = start(window, cx, move |key, _, _| reports.borrow_mut().push(key));

        cx.simulate_keystrokes(window, "f13");
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.executor().advance_clock(FIRST_REPEAT);
        cx.run_until_parked();

        assert_eq!(*seen.borrow(), [pressed(Modifiers::empty(), Code::F13)]);
        drop(recorder);
    }

    #[gpui_kit::test]
    fn the_key_that_started_the_recording_can_be_recorded(cx: &mut TestAppContext) {
        let (window, _) = open(cx);
        let seen = Seen::default();
        let reports = Rc::clone(&seen);

        cx.simulate_keystrokes(window, "enter");
        let _recorder = start(window, cx, move |key, _, _| reports.borrow_mut().push(key));

        cx.simulate_keystrokes(window, "enter");
        cx.run_until_parked();

        assert_eq!(*seen.borrow(), [pressed(Modifiers::empty(), Code::Enter)]);
    }

    #[gpui_kit::test]
    fn the_callback_may_drop_the_recorder(cx: &mut TestAppContext) {
        let (window, _) = open(cx);
        let slot = Rc::new(RefCell::new(None));
        let seen = Seen::default();
        let (owner, reports) = (Rc::clone(&slot), Rc::clone(&seen));

        *slot.borrow_mut() = Some(start(window, cx, move |key, _, _| {
            reports.borrow_mut().push(key);
            owner.borrow_mut().take();
        }));
        cx.simulate_keystrokes(window, "f13 f14");
        cx.run_until_parked();

        assert_eq!(*seen.borrow(), [pressed(Modifiers::empty(), Code::F13)]);
        assert!(slot.borrow().is_none());
    }

    #[gpui_kit::test]
    fn held_modifiers_are_shown_and_forgotten_with_the_focus(cx: &mut TestAppContext) {
        let (window, _) = open(cx);
        let seen = Seen::default();
        let reports = Rc::clone(&seen);
        let _recorder = start(window, cx, move |key, _, _| reports.borrow_mut().push(key));
        let mut window = gpui_kit::VisualTestContext::from_window(window, cx);

        window.simulate_modifiers_change(gpui_kit::Modifiers::control());
        window.executor().advance_clock(MODIFIER_INTERVAL);
        window.run_until_parked();
        window.deactivate_window();
        window.executor().advance_clock(MODIFIER_INTERVAL);
        window.run_until_parked();

        assert_eq!(
            *seen.borrow(),
            [
                RecordedKey::Held(Modifiers::CONTROL),
                RecordedKey::FocusLost
            ]
        );
    }
}
