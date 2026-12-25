//! A column that scrolls and says so.
//!
//! Use it wherever content can be higher than its area.
//! A short fade at the lower or upper edge shows that there is more.
//! The scrollbar of the kit shows how much.

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::{
    App, AvailableSpace, Bounds, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, canvas, component::scroll::ScrollableElement as _, div, fill,
    linear_color_stop, linear_gradient, point, px, size,
};

use super::{in_view, reach, wheel::Wheel};
use crate::ui::theme::Palette as _;

/// Short, because over a dark picture a longer one looks like fog.
const FADE: Pixels = px(8.);

/// The distance from both edges of a focused control, or of a part that opened.
pub(crate) const CLEAR: Pixels = px(28.);

/// Fill the area with a scrolling column. The view keeps `scroll` between renders.
///
/// The fade has the color of the window, so it belongs on the chassis and not on a plate.
pub(crate) fn scrolling_column(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    content: impl IntoElement,
    cx: &App,
) -> Div {
    let color = cx.tk().chassis;
    let handle = scroll.clone();
    let painted = Rc::new(Cell::new(scroll.offset()));
    let seen = Rc::clone(&painted);
    let fades = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            // The content was laid out just before, so both values are those of this frame.
            let above = -handle.offset().y;
            let below = handle.max_offset().y - above;

            seen.set(handle.offset());

            paint_fade(bounds, above, 0., color, window);
            paint_fade(bounds, below, 180., color, window);
            reach::watch(&handle, CLEAR, window);
        },
    )
    .absolute()
    .inset_0();

    let id = id.into();
    let wheel = Wheel {
        id: ElementId::NamedChild(Arc::new(id.clone()), "wheel".into()),
        scroll: scroll.clone(),
    };

    in_view::answer(div(), scroll, painted, CLEAR)
        .relative()
        .size_full()
        .child(
            div()
                .id(id)
                .test_support()
                .size_full()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .child(content),
        )
        .child(fades)
        .child(wheel)
        .vertical_scrollbar(scroll)
}

/// Something at the lower edge of a [`scrolling_column`], if there is room for it.
///
/// Give the column this as a child, with the same `scroll`.
/// It never moves the content of the column, and it is the first that goes in a low window.
/// Nothing is built for the screen reader or the keyboard while it does not fit.
pub(crate) fn below_if_it_fits(scroll: &ScrollHandle, extra: impl IntoElement) -> impl IntoElement {
    let scroll = scroll.clone();
    let mut extra = extra.into_any_element();

    canvas(
        move |area, window, cx| {
            let content = scroll.bounds_for_item(0)?;
            let room = size(
                AvailableSpace::Definite(area.size.width),
                AvailableSpace::MinContent,
            );
            let height = extra.layout_as_root(room, window, cx).height;

            if content.bottom() + height > area.bottom() {
                return None;
            }

            let origin = point(area.left(), area.bottom() - height);

            extra.prepaint_at(window.pixel_snap_point(origin), window, cx);

            Some(extra)
        },
        |_, extra, window, cx| {
            if let Some(mut extra) = extra {
                extra.paint(window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Where a key leads that scrolls, from an `offset`. Other keys are left to somebody else.
pub(crate) fn after_key(key: &str, offset: Pixels, scroll: &ScrollHandle) -> Option<Pixels> {
    const LINE: Pixels = px(40.);

    let page = (scroll.bounds().size.height - LINE).max(LINE);
    let lowest = -scroll.max_offset().y;
    let offset = match key {
        "up" => offset + LINE,
        "down" => offset - LINE,
        "pageup" => offset + page,
        "pagedown" => offset - page,
        "home" => px(0.),
        "end" => lowest,
        _ => return None,
    };

    Some(offset.clamp(lowest, px(0.)))
}

/// `hidden` is how much content lies beyond this edge.
fn paint_fade(
    bounds: Bounds<Pixels>,
    hidden: Pixels,
    angle: f32,
    color: gpui_kit::Hsla,
    window: &mut Window,
) {
    if hidden < px(1.) {
        return;
    }

    let mut area = bounds;

    area.size.height = FADE;

    // At an angle of zero the gradient starts at the lower edge.
    if angle > 0. {
        area.origin.y = bounds.bottom() - FADE;
    }

    let strength = (hidden / FADE).min(1.);

    window.paint_quad(fill(
        area,
        linear_gradient(
            angle,
            linear_color_stop(color.opacity(0.), 0.),
            linear_color_stop(color.opacity(strength), 1.),
        ),
    ));
}
