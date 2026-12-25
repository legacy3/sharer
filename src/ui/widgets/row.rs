//! The one hover shape of rows that can be pressed or selected.
//!
//! The surface keeps 8 px of distance to the edge of its column and has round corners.
//! Use it for lists, options, and menus of a page, with everything that belongs to the row in it.

use gpui_kit::{
    App, ElementId, InteractiveElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, component::h_flex, px,
};

use crate::ui::{
    theme::{Palette as _, radius},
    widgets::{Named, focus::ring_inside, in_view::shown_as_a_whole},
};

/// Distance between the edge of the column and the surface of a row.
pub(crate) const INSET: gpui_kit::Pixels = px(8.);

/// A row that acts like a button. Its content starts 16 px from the edge of the column.
///
/// Selected and hovered is never weaker than selected.
pub(crate) fn pressable_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    is_selected: bool,
    cx: &App,
) -> Named {
    let t = cx.tk();
    let (resting, hovered) = if is_selected {
        (t.wash_strong, t.wash_strong)
    } else {
        (t.wash.opacity(0.), t.wash)
    };

    let surface = h_flex()
        .relative()
        .mx(INSET)
        .px(INSET)
        .rounded(radius::CONTROL)
        .bg(resting);

    // Nobody else scrolls to a row that the keyboard reaches.
    let surface = shown_as_a_whole(surface.id(id).test_support());

    ring_inside(surface, cx)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .hover(move |row| row.bg(hovered))
        .active(move |row| row.bg(t.wash_strong))
}
