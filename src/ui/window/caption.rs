//! The buttons of the window on Windows, in the size and colors of the system.
//!
//! The kit draws narrow ones, which stand out beside every other window.
//! Windows itself reacts to them, see [`WindowControlArea`].
//! That also offers the snap layouts above the middle button.

use gpui_kit::{
    App, Hsla, InteractiveElement as _, IntoElement, ParentElement, Pixels, Point, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, WindowControlArea,
    base::{POPUP_PRIORITY, TOP_PRIORITY},
    component::{Icon, IconName, h_flex},
    deferred,
    prelude::FluentBuilder as _,
    px, white,
};

use crate::ui::{
    number::float,
    theme::{Palette as _, layout, system},
};

/// The width of one button in every window of Windows.
const BUTTON: Pixels = px(46.);
/// The shape in it fills two thirds of its picture, which makes ten pixels.
const PICTURE: Pixels = px(15.);

/// Room that the bar has to leave for all of them.
pub(super) const WIDTH: Pixels = px(3. * 46.);

/// Above dialogs, which darken the page but not the window.
///
/// A dialog of a page must not keep anybody from minimizing or closing the window.
const LAYER: usize = TOP_PRIORITY - POPUP_PRIORITY;

/// How one of the buttons looks.
///
/// A style for the hover state would stay when the pointer leaves the window over a button.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    /// The pointer is on it.
    Pointed,
    Rest,
    /// Another window is in use. This one steps back with everything on its frame.
    Background,
}

/// Minimize, maximize or restore, and close, in the upper right corner of the window.
pub(super) fn buttons(window: &Window, cx: &App) -> impl IntoElement + use<> {
    let (size, size_icon) = if window.is_maximized() {
        ("Restore", IconName::WindowRestore)
    } else {
        ("Maximize", IconName::WindowMaximize)
    };
    let looks = [
        ("Minimize", IconName::WindowMinimize, WindowControlArea::Min),
        (size, size_icon, WindowControlArea::Max),
        ("Close", IconName::WindowClose, WindowControlArea::Close),
    ];
    let bar = layout::bar_height(window);
    let pointed = window
        .is_window_hovered()
        .then(|| below(window.mouse_position(), window.viewport_size().width, bar))
        .flatten();
    let at_rest = if window.is_window_active() {
        State::Rest
    } else {
        State::Background
    };
    let group = h_flex()
        .id("window-buttons")
        .test_support()
        // The bar below them would move the window.
        .occlude()
        .absolute()
        .top_0()
        .right_0()
        .w(WIDTH)
        .h(bar)
        .children(
            looks
                .into_iter()
                .enumerate()
                .map(|(place, (name, icon, area))| {
                    let state = if pointed == Some(place) {
                        State::Pointed
                    } else {
                        at_rest
                    };
                    let color = ink(area, state, cx);

                    button(name, area, state, cx)
                        .child(Icon::new(icon).size(PICTURE).text_color(color))
                }),
        );

    deferred(group).with_priority(LAYER)
}

fn button(
    name: &'static str,
    area: WindowControlArea,
    state: State,
    cx: &App,
) -> impl IntoElement + ParentElement + use<> {
    let t = cx.tk();
    let (hovered, pressed) = if area == WindowControlArea::Close {
        (system::close(), system::close_pressed())
    } else {
        (t.wash_strong, t.wash)
    };

    let place = h_flex().flex_none().justify_center().w(BUTTON).h_full();

    place
        .id(name)
        .test_support()
        .role(Role::Button)
        .aria_label(name)
        .when(state == State::Pointed, |button| button.bg(hovered))
        // Only with such a style gpui draws again when the pointer comes or goes.
        .hover(|button| button)
        .active(|button| button.bg(pressed))
        .window_control_area(area)
}

/// The color of the shape in a button.
fn ink(area: WindowControlArea, state: State, cx: &App) -> Hsla {
    let t = cx.tk();

    match state {
        State::Pointed if area == WindowControlArea::Close => white(),
        State::Pointed | State::Rest => t.ink,
        State::Background => t.ink_2.opacity(0.7),
    }
}

/// Which of the buttons is below the pointer, counted from the left.
fn below(pointer: Point<Pixels>, window: Pixels, bar: Pixels) -> Option<usize> {
    let start = window - WIDTH;

    (0..3).find(|place| {
        let left = start + BUTTON * float(*place);

        pointer.y >= px(0.) && pointer.y < bar && pointer.x >= left && pointer.x < left + BUTTON
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::point;

    use super::*;

    #[test]
    fn the_pointer_is_over_one_button_at_most() {
        let at = |x, y| below(point(px(x), px(y)), px(1000.), px(44.));

        assert_eq!(at(861., 10.), None);
        assert_eq!(at(862., 10.), Some(0));
        assert_eq!(at(930., 0.), Some(1));
        assert_eq!(at(999., 43.), Some(2));
        assert_eq!(at(1000., 10.), None);
        assert_eq!(at(999., 44.), None);
        assert_eq!(at(999., -1.), None);
    }
}
