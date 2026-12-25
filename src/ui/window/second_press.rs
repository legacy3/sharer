//! Keeps the second press of a double click from what has just come up.
//!
//! A question opens, a menu closes or a capture is shown, and the pointer has not moved.
//! Without this the second press would delete the file, or make the capture public.

use std::{
    mem::{self, Discriminant},
    time::{Duration, Instant},
};

use gpui_kit::{App, ClickEvent, DispatchPhase, Entity, Global, MouseDownEvent, Window};

use crate::{
    app::{
        desktop::Desktop,
        state::{ConfirmedAction, Page, SettingsSection, Work},
    },
    ui::{lifetime::LinkState, widgets::popup},
};

/// Whoever still presses after this time means what lies there now, such as "Cancel".
///
/// That goes for one press. Whatever it leads to is as new as the first thing was.
const LOOK: Duration = Duration::from_secs(1);

/// Whatever decides which controls lie in the window.
#[derive(Debug, PartialEq)]
struct Scene {
    page: Page,
    section: SettingsSection,
    work: Discriminant<Work>,
    shown: i64,
    is_public: bool,
    /// One question can lead to the next one.
    question: Option<Discriminant<ConfirmedAction>>,
    /// Which of the encoder and the setup cover the page.
    covers: [bool; 2],
    commands: usize,
}

/// The last press that counted whatever the window showed.
#[derive(Debug, Default)]
struct Pressed {
    scene: Option<Scene>,
    /// When a series of presses began, until one of its later presses has counted.
    beginning: Option<Instant>,
    /// A press after it was let through, because the window looked the same.
    is_repeated: bool,
}

impl Global for Pressed {}

/// Look at every press before anything else does. Call it while the first element is painted.
pub(super) fn watch(desktop: &Entity<Desktop>, window: &mut Window) {
    let desktop = desktop.clone();

    window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }

        let scene = scene(&desktop, cx);
        let now = cx.background_executor().now();
        let first = cx.default_global::<Pressed>();
        let is_new = event.click_count < 2;

        if is_new || first.beginning.is_some_and(|time| now - time >= LOOK) {
            *first = Pressed {
                scene: Some(scene),
                beginning: is_new.then_some(now),
                is_repeated: false,
            };
        } else if first.scene.as_ref() == Some(&scene) {
            first.is_repeated = true;
        } else {
            cx.stop_propagation();
        }
    });
}

/// Whether this can be the second press for whatever was there a moment ago.
///
/// The scene does not tell everything. In the list any link can end between two presses.
/// The offer to upload that record again then comes up in the place of its button.
/// Ask for this before something gets public.
pub(in crate::ui) fn is_repeated(event: &ClickEvent, cx: &App) -> bool {
    // A key presses once, whatever the pointer did before.
    event.click_count() > 1
        && cx
            .try_global::<Pressed>()
            .is_some_and(|pressed| pressed.is_repeated)
}

fn scene(desktop: &Entity<Desktop>, cx: &App) -> Scene {
    let state = &desktop.read(cx).state;
    let receipt = &state.latest.receipt;

    Scene {
        page: state.page,
        section: state.settings.section,
        work: mem::discriminant(&state.work),
        shown: receipt.entry_id,
        is_public: LinkState::of_receipt(receipt).works(),
        question: state
            .confirmation
            .as_ref()
            .map(|question| mem::discriminant(&question.action)),
        covers: [state.encoder.is_some(), state.wizard.visible],
        commands: popup::commands(cx),
    }
}
