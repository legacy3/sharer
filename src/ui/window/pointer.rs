//! What happens when the pointer leaves the window.
//!
//! gpui 0.3 goes on with the last place that it had inside.
//! The next frame would light up again whatever lies there.

use gpui_kit::{
    App, DispatchPhase, Entity, FileDropEvent, IntoElement, Modifiers, MouseExitEvent,
    MouseMoveEvent, Pixels, PlatformInput, Point, Styled as _, Window, canvas, point, px,
};

use super::second_press;
use crate::app::desktop::Desktop;

/// Windows sends no event, and has to be asked where the pointer is.
///
/// A window of a test always denies it, so tests go the way of the other systems.
const HAS_NO_EVENT: bool = cfg!(all(target_os = "windows", not(test)));
/// No element is there.
const OUTSIDE: Point<Pixels> = point(px(-1000.), px(-1000.));

/// Belongs into every frame of a window. It takes no room.
pub(in crate::ui) fn follow_exit(desktop: &Entity<Desktop>) -> impl IntoElement {
    let desktop = desktop.clone();

    canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            second_press::watch(&desktop, window);

            if HAS_NO_EVENT
                && !window.is_window_hovered()
                && window.mouse_position() != OUTSIDE
                && !cx.has_active_drag()
            {
                leave(Modifiers::default(), window, cx);
            }

            window.on_mouse_event(|event: &MouseExitEvent, phase, window, cx| {
                // What is being dragged stays in the hand.
                let is_dragging = event.pressed_button.is_some() || cx.has_active_drag();

                if phase == DispatchPhase::Bubble && !is_dragging {
                    leave(event.modifiers, window, cx);
                }
            });
            window.on_mouse_event(|event: &FileDropEvent, phase, window, cx| {
                // Files of another program were carried away again, and the pointer with them.
                if phase == DispatchPhase::Bubble && matches!(event, FileDropEvent::Exited) {
                    leave(Modifiers::default(), window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn leave(modifiers: Modifiers, window: &Window, cx: &mut App) {
    let elsewhere = PlatformInput::MouseMove(MouseMoveEvent {
        position: OUTSIDE,
        pressed_button: None,
        modifiers,
    });

    window.defer(cx, |window, cx| {
        let is_back = HAS_NO_EVENT && window.is_window_hovered();

        if !is_back {
            window.dispatch_event(elsewhere, cx);
        }
    });
}
