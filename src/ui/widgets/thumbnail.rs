//! A small picture of a file in a frame of fixed size.
//!
//! Use it in lists and dialogs.
//! Until the picture arrives the frame shows the type of the file, unless it is awaited.
//! Then the picture fades in.
//! A picture that is there from the beginning does not fade, so coming back to a page is quiet.
//! A recording shows its first frame, and a mark says that there is more to it.

use std::{sync::Arc, time::Duration};

use gpui_kit::{
    App, BorderStyle, Div, ElementId, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, Size, Styled, Window, canvas, component::h_flex, div, fill, outline,
    prelude::FluentBuilder as _, px, size,
};

use super::{actions::icon, pose::Pose, tile::file_icon};
use crate::{
    app::picture_file::Picture,
    ui::{
        assets::Lucide,
        motion,
        number::clock,
        theme::{Palette as _, TypeRoles as _, radius, tabular},
    },
};

/// Size in list rows.
pub(crate) const ROW: Size<Pixels> = size(px(56.), px(38.));
/// A narrower picture has no room for words, like the length of a recording.
const TIMED: Pixels = px(96.);

/// The frame with its picture or with the icon of the file type.
#[derive(IntoElement)]
pub(crate) struct Thumbnail {
    id: ElementId,
    name: SharedString,
    picture: Option<Picture>,
    is_awaited: bool,
    is_away: bool,
    size: Size<Pixels>,
}

impl Thumbnail {
    /// `id` has to stand for the file, so that another one starts anew.
    ///
    /// Pass what `state.history.thumbnails` holds for the entry.
    pub(crate) fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        picture: Option<&Picture>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            picture: picture.cloned(),
            is_awaited: false,
            is_away: false,
            size: ROW,
        }
    }

    /// The picture is known to come, so the frame stays empty for this moment.
    ///
    /// An icon that is gone at once would only flicker.
    pub(crate) const fn awaited(mut self, is_awaited: bool) -> Self {
        self.is_awaited = is_awaited;
        self
    }

    /// The picture is on its way to this place, so somebody else paints it.
    pub(crate) const fn away(mut self, is_away: bool) -> Self {
        self.is_away = is_away;
        self
    }

    /// Another size than that of a list row.
    pub(crate) const fn size(mut self, size: Size<Pixels>) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Thumbnail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let has_picture = self.picture.is_some();
        let was_there = *window
            .use_keyed_state(self.id.clone(), cx, |_, _| has_picture)
            .read(cx);
        // The file can be deleted while its picture is shown.
        let shown = if was_there && has_picture {
            1.
        } else {
            let id = ElementId::NamedChild(Arc::new(self.id), "fade".into());

            motion::presence(id, has_picture, motion::REVEAL, window, cx).progress
        };
        let edge = t.ink.opacity(0.14);
        let ground = t.wash_strong;
        let is_empty = !has_picture;
        let has_time = self.size.width >= TIMED;
        let picture = self.picture.filter(|_| !self.is_away).map(|picture| {
            let mark = match picture.playtime {
                Some(playtime) => Some(play_mark(playtime, has_time, cx)),
                None => (picture.is_hdr() && has_time).then(|| corner(cx).child("HDR")),
            };
            let paint = move |bounds, (), window: &mut Window, _: &mut App| {
                let bounds = window.pixel_snap_bounds(bounds);
                let pose = Pose::thumbnail(picture.kept(), bounds);
                let line = window.pixel_snap_bounds(pose.frame);

                // What a picture leaves free looks like the frame of a file without one.
                // Dark bars beside a light picture would be louder than the picture.
                if line != bounds {
                    window.paint_quad(fill(bounds, ground));
                }

                pose.paint(&picture, window);
                window.paint_quad(outline(line, edge, BorderStyle::Solid));
            };

            div()
                .absolute()
                .inset_0()
                .opacity(shown)
                .child(canvas(|_, _, _| (), paint).size_full())
                .children(mark)
        });
        let placeholder =
            (is_empty && !self.is_awaited).then(|| icon(file_icon(&self.name)).text_color(t.ink_2));
        let frame = is_empty.then(|| div().absolute().inset_0().border_1().border_color(edge));

        let surface = if self.is_away {
            // Dark or strong frames without pictures would flicker through the whole page.
            Some(t.wash)
        } else {
            (shown < 1.).then_some(t.wash_strong)
        };

        h_flex()
            .relative()
            .flex_none()
            .w(self.size.width)
            .h(self.size.height)
            .justify_center()
            .when_some(surface, Styled::bg)
            .children(placeholder)
            .children(frame)
            .children(picture)
    }
}

/// The corner of a first frame, which says that this is a recording.
pub(crate) fn play_mark(playtime: Duration, has_time: bool, cx: &App) -> Div {
    let time = has_time.then(|| clock(playtime.as_secs().max(1)));

    corner(cx)
        .gap(px(4.))
        .when(!has_time, |mark| mark.px(px(3.5)))
        .child(icon(Lucide::Play).size(px(11.)))
        .children(time)
}

/// The ground of a mark in the corner of a picture.
///
/// It is as dark as the bench in both looks, because the picture below it can have any color.
fn corner(cx: &App) -> Div {
    let t = cx.tk();

    h_flex()
        .absolute()
        .left(px(3.))
        .bottom(px(3.))
        .h(px(18.))
        .px(px(5.))
        .rounded(radius::FLAG)
        .bg(t.bench.opacity(0.86))
        .text_color(t.bench_ink)
        .t_small()
        .font_features(tabular())
}

impl std::fmt::Debug for Thumbnail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Thumbnail")
            .field("id", &self.id)
            .field("has_picture", &self.picture.is_some())
            .finish_non_exhaustive()
    }
}
