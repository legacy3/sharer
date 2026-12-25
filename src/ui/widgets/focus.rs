//! The ring around whatever has the keyboard focus.
//!
//! The controls of the kit have theirs outside.
//! Rows and options lie in areas that would cut it off, so theirs is inside.
//! Both are the same band, and only the keyboard shows them.

use gpui_kit::{App, FocusHandle, StatefulInteractiveElement, Styled as _, Window};

use crate::ui::theme::{self, Palette as _};

/// Draw the ring along the inside of an element while that has the focus.
pub(crate) fn ring_inside<E>(element: E, cx: &App) -> E
where
    E: StatefulInteractiveElement,
{
    let ring = theme::focus_inside(&cx.tk());

    element.focus_visible(move |element| element.shadow(ring))
}

/// Whether an element shows its ring, for those that draw the one of the kit.
pub(crate) fn is_ringed(focus: &FocusHandle, window: &Window) -> bool {
    focus.is_focused(window) && window.last_input_was_keyboard()
}
