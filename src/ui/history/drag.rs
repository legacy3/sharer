//! A record on its way into another program.
//!
//! Its file can be dropped into a mail, a chat, or a folder without looking for it there.

use std::path::PathBuf;

use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled as _, Window, component::h_flex, div, img, px, size,
};

use super::{readout::contain, record::Record};
use crate::{
    app::picture_file::Picture,
    ui::{
        theme::{Palette as _, TypeRoles as _, radius},
        widgets::{actions::icon, drag_out, tile::file_icon},
    },
};

/// Longest side of the picture below the pointer.
const SIDE: Pixels = px(120.);

/// What is seen below the pointer meanwhile.
#[derive(Clone)]
struct Dragged {
    name: SharedString,
    picture: Option<Picture>,
}

impl Render for Dragged {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tk();

        if let Some(picture) = &self.picture {
            let extent = contain(picture.kept(), size(SIDE, SIDE));
            let physical = extent.width / px(1.) * window.scale_factor();

            img(picture.for_width(physical).clone())
                .w(extent.width)
                .h(extent.height)
                .shadow(t.float_shadow())
                .opacity(0.9)
                .into_any_element()
        } else {
            let label = h_flex()
                .max_w(px(260.))
                .px(px(10.))
                .py(px(6.))
                .gap(px(8.))
                .rounded(radius::CONTROL)
                .bg(t.plate)
                .shadow(t.float_shadow());
            let name = div()
                .min_w_0()
                .text_ellipsis_middle()
                .child(self.name.clone());

            label
                .t_row()
                .text_color(t.ink)
                .child(icon(file_icon(&self.name)).text_color(t.ink_2))
                .child(name)
                .into_any_element()
        }
    }
}

/// Let the element of a record be dragged out of the window as its file.
///
/// Without a file nothing happens.
pub(super) fn draggable<E>(element: E, record: &Record, cx: &App) -> E
where
    E: StatefulInteractiveElement,
{
    if !record.row.has_local_file() {
        return element;
    }

    let dragged = Dragged {
        name: record.name.clone(),
        picture: record.picture.clone(),
    };

    let path = PathBuf::from(&record.row.local_path);

    drag_out::as_file(element, path, dragged, cx)
}
