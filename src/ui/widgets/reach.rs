//! Lets assistive technology use what is scrolled out of view.
//!
//! The toolkit answers a request to press a control with a press of the mouse at its middle.
//! Out of view there is something else, such as the buttons below the column, or nothing at all.
//! So a column holds back a press that can be meant for its hidden part.
//! If the release follows before anything else can happen, no hand has done it.
//! Then the column brings the place into view, and lets the press follow it there.
//!
//! Only a [`bar`] beside a column takes part in this, and it says where its own controls are.
//! Everywhere else a press goes to what can be seen, such as a question over the page.

use std::{cell::Cell, mem, rc::Rc};

use gpui_kit::{
    App, Bounds, DispatchPhase, Div, Global, Hitbox, HitboxBehavior, IntoElement, MouseDownEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, ScrollHandle, Styled as _, WeakFocusHandle, Window,
    canvas, point, px, size,
};

use super::in_view;

/// As much around the middle of a control has to come into view.
const AROUND: Pixels = px(48.);
/// The name of a page is not exactly in the middle of its tab.
const NEAR: Pixels = px(3.);

/// What the current frame knows. Only the main window has columns.
#[derive(Debug, Default)]
struct Reach {
    /// The focus of the last frame.
    focus: Option<WeakFocusHandle>,
    /// A press has come since then.
    is_pressed: bool,
    /// Goes on when the frame is there that shows its place.
    next: Option<(MouseDownEvent, MouseUpEvent)>,
    bars: Vec<Hitbox>,
    /// The middles of the controls in these bars.
    middles: Vec<Point<Pixels>>,
}

impl Global for Reach {}

/// Belongs into every frame of the main window, before everything else. It takes no room.
pub(crate) fn follow() -> impl IntoElement {
    canvas(
        |_, _, cx| {
            let reach = cx.default_global::<Reach>();

            reach.bars.clear();
            reach.middles.clear();
        },
        |_, (), window, cx| {
            if window.is_a11y_active() {
                go_on(window, cx);
            }
        },
    )
    .absolute()
    .size_0()
}

/// Belongs into a bar above or below a column, which hides content of the column.
///
/// Every group of controls in it has to be [`beside`] the column.
pub(crate) fn bar() -> impl IntoElement {
    canvas(
        |bounds, window, cx| {
            if window.is_a11y_active() {
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

                cx.default_global::<Reach>().bars.push(hitbox);
            }
        },
        |_, (), _, _| (),
    )
    .absolute()
    .inset_0()
}

/// Tell the controls of a [`bar`] from what a column hides there.
pub(crate) fn beside(controls: Div) -> Div {
    controls.on_children_prepainted(|places, window, cx| {
        if window.is_a11y_active() {
            let middles = places.iter().map(Bounds::center);

            cx.default_global::<Reach>().middles.extend(middles);
        }
    })
}

/// Look after a column. Call it while the column is painted, with what it leaves free at its edges.
pub(super) fn watch(scroll: &ScrollHandle, margin: Pixels, window: &mut Window) {
    if !window.is_a11y_active() {
        return;
    }

    let held = Rc::new(Cell::new(None));
    let is_let_through = Rc::new(Cell::new(false));

    window.on_mouse_event({
        let (scroll, held) = (scroll.clone(), Rc::clone(&held));

        move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }

            cx.default_global::<Reach>().is_pressed = true;

            if is_let_through.get() || !is_hidden(&scroll, event.position, window, cx) {
                return;
            }

            cx.stop_propagation();
            held.set(Some(event.clone()));

            let (held, is_let_through) = (Rc::clone(&held), Rc::clone(&is_let_through));

            window.defer(cx, move |window, cx| {
                // A hand still holds it down, and it means what it sees.
                if let Some(event) = held.take() {
                    is_let_through.set(true);
                    window.dispatch_event(PlatformInput::MouseDown(event), cx);
                    is_let_through.set(false);
                }
            });
        }
    });
    window.on_mouse_event({
        let scroll = scroll.clone();

        move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture
                && let Some(press) = held.take()
            {
                cx.stop_propagation();
                bring(&scroll, margin, press, event.clone(), window, cx);
            }
        }
    });
}

/// Do what the last frame could not do, because the place was hidden.
fn go_on(window: &mut Window, cx: &mut App) {
    let focus = window.focused(cx).map(|focus| focus.downgrade());
    let reach = cx.default_global::<Reach>();
    let is_pressed = mem::take(&mut reach.is_pressed);
    let has_moved = mem::replace(&mut reach.focus, focus.clone()) != focus;
    let next = reach.next.take();

    // Keys look after this themselves, and whoever presses something sees it already.
    if has_moved && !is_pressed {
        window.defer(cx, in_view::show_focus);
    }

    if let Some((press, release)) = next {
        window.defer(cx, move |window, cx| {
            window.dispatch_event(PlatformInput::MouseDown(press), cx);
            window.dispatch_event(PlatformInput::MouseUp(release), cx);
        });
    }
}

/// Scroll to the place of a press, and let the press follow it there.
fn bring(
    scroll: &ScrollHandle,
    margin: Pixels,
    mut press: MouseDownEvent,
    mut release: MouseUpEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let offset = scroll.offset();
    let place = Bounds::centered_at(press.position, size(px(0.), AROUND));
    let way = in_view::way_into(place, scroll.bounds(), margin);
    let next = (offset.y + way).clamp(-scroll.max_offset().y, px(0.));

    if next == offset.y {
        return;
    }

    press.position.y += next - offset.y;
    release.position = press.position;
    scroll.set_offset(point(offset.x, next));
    cx.default_global::<Reach>().next = Some((press, release));
    window.refresh();
}

/// Whether the column goes on unseen at this place, and nothing else is there.
fn is_hidden(scroll: &ScrollHandle, place: Point<Pixels>, window: &Window, cx: &mut App) -> bool {
    let Some(mut content) = scroll.bounds_for_item(0) else {
        return false;
    };

    content.origin += scroll.offset();

    if !content.contains(&place) || scroll.bounds().contains(&place) {
        return false;
    }

    let is_outside = !Bounds::new(Point::default(), window.viewport_size()).contains(&place);
    let reach = cx.default_global::<Reach>();

    is_outside
        || reach
            .bars
            .iter()
            .any(|bar| bar.is_hovered_at(place, window))
            && !reach
                .middles
                .iter()
                .any(|middle| (*middle - place).magnitude() < f64::from(NEAR))
}
