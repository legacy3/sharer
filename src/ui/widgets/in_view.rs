//! Keeps the focused control clear of the edges of a scrolling column.
//!
//! The kit scrolls a control that the keyboard reaches exactly to the edge.
//! There the fade covers it, and the line of help below it stays hidden.
//! So a row says what belongs to its control, and the column leaves room around that.
//! Around any other control there is still room for its ring.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    Action, App, Bounds, InteractiveElement, ParentElement, Pixels, Point, ScrollHandle,
    Styled as _, Window, canvas, point, px,
};

/// Goes from the focused control through everything around it, and is gone after that.
#[derive(Action, Clone, Debug, Default, PartialEq)]
#[action(no_json, no_register)]
struct ShowFocus(Cell<Option<Bounds<Pixels>>>);

/// These scroll the page itself, or take something back, unless they move the focus.
const ELSEWHERE: [&str; 7] = ["escape", "up", "down", "pageup", "pagedown", "home", "end"];

/// Look after every key where the focus is. Call it once.
pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let modifiers = event.keystroke.modifiers;

        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }

        let before = window.focused(cx);
        let is_elsewhere = ELSEWHERE.contains(&event.keystroke.key.as_str());

        // The key has not moved the focus yet, and the kit scrolls right after it has.
        window.defer(cx, move |window, cx| {
            window.defer(cx, move |window, cx| {
                if !is_elsewhere || window.focused(cx) != before {
                    show_focus(window, cx);
                }
            });
        });
    })
    .detach();
}

pub(super) fn show_focus(window: &mut Window, cx: &mut App) {
    if let Some(focus) = window.focused(cx) {
        focus.dispatch_action(&ShowFocus::default(), window, cx);
    }
}

/// Mark what is shown together with a control, such as its name and its help.
///
/// The element has to be `relative`. The innermost mark around the focus counts.
pub(crate) fn shown_as_a_whole<E>(element: E) -> E
where
    E: InteractiveElement + ParentElement,
{
    let place = Rc::new(Cell::new(Bounds::default()));
    let seen = Rc::clone(&place);

    element
        .child(
            canvas(move |bounds, _, _| seen.set(bounds), |_, (), _, _| {})
                .absolute()
                .inset_0(),
        )
        .on_action(move |request: &ShowFocus, _, cx| {
            if request.0.get().is_none() {
                request.0.set(Some(place.get()));
            }

            cx.propagate();
        })
}

/// Scroll until the marked element is `margin` away from both edges.
///
/// `painted` has the offset with which the last frame was drawn.
pub(super) fn answer<E>(
    column: E,
    scroll: &ScrollHandle,
    painted: Rc<Cell<Point<Pixels>>>,
    margin: Pixels,
) -> E
where
    E: InteractiveElement,
{
    let scroll = scroll.clone();

    column.on_action(move |request: &ShowFocus, window, cx| {
        cx.propagate();

        let offset = scroll.offset();
        // The kit may have scrolled since then.
        let scrolled = offset.y - painted.get().y;
        let shift = if let Some(mut element) = request.0.get() {
            element.origin.y += scrolled;

            way_into(element, scroll.bounds(), margin)
        } else if scrolled == px(0.) {
            px(0.)
        } else {
            // A control without a mark is now exactly at the edge that it came from.
            margin * scrolled.signum()
        };
        let next = (offset.y + shift).clamp(-scroll.max_offset().y, px(0.));

        if next != offset.y {
            scroll.set_offset(point(offset.x, next));
            window.refresh();
        }
    })
}

/// How far the content has to move down, or up if it is negative.
pub(super) fn way_into(element: Bounds<Pixels>, area: Bounds<Pixels>, margin: Pixels) -> Pixels {
    let above = area.top() + margin - element.top();
    let below = element.bottom() + margin - area.bottom();

    // The kit has shown the control itself, which is more than its whole row would be.
    if element.size.height + margin * 2. > area.size.height {
        px(0.)
    } else {
        above.max(px(0.)) - below.max(px(0.))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    #[test]
    fn only_what_is_near_an_edge_moves() {
        let area = bounds(100., 200.);
        let way = |top, height| way_into(bounds(top, height), area, px(20.));

        assert_eq!(way(150., 40.), px(0.));
        assert_eq!(way(250., 40.), px(-10.));
        assert_eq!(way(400., 40.), px(-160.));
        assert_eq!(way(110., 40.), px(10.));
        assert_eq!(way(110., 190.), px(0.));
    }

    fn bounds(top: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(top)), size(px(300.), px(height)))
    }
}
