//! Commands for the keyboard and the menu bar, whatever has the focus.

use gpui_kit::{App, KeyBinding, actions};

use super::{desktop::Desktop, shell};

actions!(
    sharer,
    [
        /// Show the settings in the main window, which is opened if necessary.
        OpenSettings,
        /// Close the main window as its title bar does, which may only hide it.
        CloseWindow,
        /// Leave the application, unless something is still running or not saved.
        Quit,
    ]
);

/// Bind the keys and answer the commands.
///
/// The commands need the shell, so it has to run by the time the event loop starts.
pub(super) fn install(cx: &mut App) {
    cx.bind_keys(bindings());
    cx.on_action(|_: &OpenSettings, cx| shell::act(cx, Desktop::open_settings));
    cx.on_action(|_: &CloseWindow, cx| shell::close_requested(cx));
    cx.on_action(|_: &Quit, cx| shell::act(cx, Desktop::quit_requested));

    #[cfg(target_os = "macos")]
    super::menu::install(cx);
}

/// The customary keys of the platform.
fn bindings() -> Vec<KeyBinding> {
    if cfg!(target_os = "macos") {
        return vec![
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("cmd-q", Quit, None),
        ];
    }

    let mut bindings = vec![
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-w", CloseWindow, None),
    ];

    // Windows programs have no key for this. Alt+F4 closes the window, and like under Linux
    // the system sends it as a request to close.
    if !cfg!(windows) {
        bindings.push(KeyBinding::new("ctrl-q", Quit, None));
    }

    bindings
}

#[cfg(test)]
mod tests {
    use crate::app::{
        desktop::Effect,
        state::{Page, Work},
        tests::support::Fixture,
    };

    fn open_settings(fixture: &mut Fixture) -> (Page, Vec<Effect>) {
        fixture.desktop.open_settings();

        (fixture.desktop.state.page, fixture.effects())
    }

    #[test]
    fn settings_open_in_the_main_window() {
        let (page, effects) = open_settings(&mut Fixture::new());

        assert_eq!(page, Page::Settings);
        assert!(matches!(effects.as_slice(), [Effect::ShowWindow]));
    }

    #[test]
    fn a_new_user_finishes_the_setup_first() {
        let mut fixture = Fixture::with_config(|config| {
            config.behavior.onboarding_complete = false;
        });
        let (page, effects) = open_settings(&mut fixture);

        assert_eq!(page, Page::Capture);
        assert!(fixture.desktop.state.wizard.visible);
        assert!(matches!(effects.as_slice(), [Effect::ShowWindow]));
    }

    #[test]
    fn a_question_is_answered_before_the_page_changes() {
        let mut fixture = Fixture::new();

        fixture
            .desktop
            .edit_settings(|draft| draft.behavior.completion_sound ^= true);
        fixture.desktop.quit_requested();
        fixture.desktop.show_page(Page::Capture);
        let _ = fixture.effects();
        let (page, effects) = open_settings(&mut fixture);

        assert_eq!(page, Page::Capture);
        assert!(fixture.desktop.state.confirmation.is_some());
        assert!(matches!(effects.as_slice(), [Effect::ShowWindow]));
    }

    #[test]
    fn a_capture_keeps_the_window_away() {
        let mut fixture = Fixture::new();

        fixture.desktop.state.work = Work::CapturingScreen;
        let (page, effects) = open_settings(&mut fixture);

        assert_eq!(page, Page::Capture);
        assert!(effects.is_empty());
    }

    #[cfg(feature = "driver")]
    #[gpui_kit::test]
    fn the_keys_work_without_a_focused_element(cx: &mut gpui_kit::TestAppContext) {
        use std::{cell::Cell, rc::Rc};

        use gpui_kit::Empty;

        use sharer::presentation::by_system;

        use super::{CloseWindow, OpenSettings, Quit, bindings};

        let counts = Rc::new(Cell::new([0; 3]));
        let count = |index: usize| {
            let counts = Rc::clone(&counts);

            move || {
                let mut updated = counts.get();

                updated[index] += 1;
                counts.set(updated);
            }
        };
        let (settings, close, quit) = (count(0), count(1), count(2));

        cx.update(|cx| {
            cx.bind_keys(bindings());
            cx.on_action(move |_: &OpenSettings, _| settings());
            cx.on_action(move |_: &CloseWindow, _| close());
            cx.on_action(move |_: &Quit, _| quit());
        });
        let window = cx.add_window(|_, _| Empty).into();

        cx.simulate_keystrokes(
            window,
            by_system("cmd-, cmd-w cmd-q", "ctrl-, ctrl-w ctrl-q"),
        );

        assert_eq!(counts.get(), [1, 1, i32::from(!cfg!(windows))]);
    }
}
