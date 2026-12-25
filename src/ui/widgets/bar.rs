//! The bar at the lower edge that holds the decision about a whole page.
//!
//! Settings and setup use it for Save, Discard, Continue, and Back.
//! It is as high as the compact key bank, so the lower edge stays put between pages.

use gpui_kit::{
    App, ElementId, InteractiveElement as _, ParentElement as _, Styled as _, TestSupportExt as _,
    component::h_flex, px, rems,
};

use crate::ui::{
    theme::{Palette as _, layout},
    widgets::{Named, reach},
};

/// Put the explanation first with `flex_1`, and the default action last.
pub(crate) fn action_bar(id: impl Into<ElementId>, cx: &App) -> Named {
    let t = cx.tk();

    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .w_full()
        .h(rems(3.5))
        .px(layout::EDGE)
        .gap(px(8.))
        .border_t_1()
        .border_color(t.hairline)
        .bg(t.chassis)
        .child(reach::bar())
}
