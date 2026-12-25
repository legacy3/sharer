//! Titles that a screen reader can jump between.

use gpui_kit::{
    ElementId, InteractiveElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, TestSupportExt as _, div,
};

use crate::ui::{theme::TypeRoles as _, widgets::Named};

/// Title of a page or a dialog. A page has one.
pub(crate) fn page_heading(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Named {
    heading(id, title).t_page()
}

/// Title of a group inside a page.
pub(crate) fn section_heading(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Named {
    heading(id, title).t_section()
}

/// Title of a group of settings, which leads through a long page.
pub(crate) fn group_heading(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Named {
    heading(id, title).t_group()
}

/// What goes on right now, or the file that it is about.
pub(crate) fn state_heading(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Named {
    heading(id, title).t_title()
}

fn heading(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Named {
    let title = title.into();

    div()
        .id(id)
        .test_support()
        .role(Role::Heading)
        .aria_label(title.clone())
        .child(title)
}
