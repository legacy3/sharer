//! The button on the first picture of a recording.

use std::time::Duration;

use gpui_kit::{
    Bounds, Context, IntoElement, ParentElement as _, Pixels, Point, Size, Styled as _,
    component::{
        button::{Button, ButtonVariants as _},
        h_flex,
    },
    div, point, px, rems,
};

use super::{Bench, Pressed};
use crate::ui::{
    assets::Lucide,
    number::clock,
    theme::{Palette as _, TypeRoles as _, tabular},
    widgets::actions::icon,
};

/// Room between the button and the edges of a picture that it stands on.
const AIR: Pixels = px(12.);

/// Says that the picture moves, for how long, and opens the file.
pub(super) fn button(playtime: Duration, clarity: f32, cx: &Context<Bench>) -> impl IntoElement {
    let t = cx.tk();
    // Less than a second is still something to see.
    let time = clock(playtime.as_secs().max(1));
    let face = h_flex()
        .gap(px(8.))
        .child(icon(Lucide::Play))
        .child(div().t_row().font_features(tabular()).child(time.clone()));

    Button::new("bench-play")
        .secondary()
        .h(rems(2.5))
        .pl(px(14.))
        .pr(px(16.))
        .rounded_full()
        .shadow(t.float_shadow())
        .opacity(clarity)
        .tooltip("Play in the default app")
        .accessibility_label(format!("Play recording, {time}"))
        .child(face)
        .on_click(cx.listener(|_, _, _, cx| {
            cx.stop_propagation();
            cx.emit(Pressed::Play);
        }))
}

/// In the middle of the picture, or below one that it would cover.
pub(super) fn place(picture: Bounds<Pixels>, button: Size<Pixels>) -> Point<Pixels> {
    let left = picture.center().x - button.width / 2.;
    let has_room = picture.size.width >= button.width + AIR * 2.
        && picture.size.height >= button.height + AIR * 2.;

    if has_room {
        point(left, picture.center().y - button.height / 2.)
    } else {
        point(left, picture.bottom() + AIR)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    #[test]
    fn a_small_picture_stays_in_view() {
        let button = size(px(80.), px(40.));
        let picture =
            |width, height| Bounds::new(point(px(100.), px(100.)), size(px(width), px(height)));

        assert_eq!(
            place(picture(300., 200.), button),
            point(px(210.), px(180.))
        );
        assert_eq!(place(picture(300., 50.), button), point(px(210.), px(162.)));
        assert_eq!(place(picture(60., 200.), button), point(px(90.), px(312.)));
    }
}
