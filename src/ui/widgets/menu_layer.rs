//! How a menu comes to its place, and the menu of a right click.
//!
//! The kit shows and hides its menus from one frame to the next.
//! Here a menu comes out of the thing that it belongs to, in a tenth of a second.
//! It goes at once, because what somebody has chosen is already on its way.

use std::rc::Rc;

use gpui_kit::{
    App, AppContext as _, Bounds, DismissEvent, Div, ElementId, Entity, Focusable as _,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    RenderOnce, SharedString, Styled, Subscription, Window, anchored,
    base::{POPUP_PRIORITY, layer_priority},
    canvas,
    component::menu::ShowContextMenu,
    deferred, div, point, px,
};

use super::popup::{MARGIN, Menu, Popup};
use crate::ui::motion;

/// Fills a menu, whenever it is opened.
pub(super) type Fill = dyn Fn(&App) -> Menu;

/// How far a menu moves while it appears.
const WAY: Pixels = px(4.);

/// Let an open menu come to its place, from above.
pub(super) fn arriving(menu: Entity<Popup>, window: &mut Window, cx: &mut App) -> Div {
    let id = ElementId::from(("menu", menu.entity_id().as_u64()));
    let share = motion::presence(id, true, motion::FAST, window, cx).progress;

    div()
        .relative()
        .top(WAY * (share - 1.))
        .opacity(share)
        .child(menu)
}

/// An element whose menu opens where it is clicked with the right button.
///
/// The menu key and Shift+F10 open it at the lower corner of the element.
#[derive(IntoElement)]
pub(super) struct RightClick<E>
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    element: E,
    fill: Rc<Fill>,
}

impl<E> RightClick<E>
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    /// Take an element with an id that nothing else has beside it.
    pub(super) fn new(element: E, fill: impl Fn(&App) -> Menu + 'static) -> Self {
        Self {
            element,
            fill: Rc::new(fill),
        }
    }
}

impl<E> RenderOnce for RightClick<E>
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { mut element, fill } = self;
        let id = ElementId::from(SharedString::from(format!(
            "menu-of:{:?}",
            element.interactivity().element_id
        )));
        let hanging = window.use_keyed_state(id, cx, |_, _| Hanging::default());
        let layer = hanging
            .read(cx)
            .open
            .as_ref()
            .map(|open| (open.menu.clone(), open.at))
            .map(|(menu, at)| layer(menu, at, window, cx));
        let by_mouse = {
            let (hanging, fill) = (hanging.clone(), Rc::clone(&fill));

            // A line around the element can have the same menu.
            move |press: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                open(&hanging, press.position, &fill, window, cx);
            }
        };
        let by_key = {
            let hanging = hanging.clone();

            move |_: &ShowContextMenu, window: &mut Window, cx: &mut App| {
                let place = hanging.read(cx).place;

                open(&hanging, place.bottom_left(), &fill, window, cx);
            }
        };
        let measure = canvas(
            move |place, _, cx| hanging.update(cx, |hanging, _| hanging.place = place),
            |_, (), _, _| {},
        );

        element
            .on_mouse_down(MouseButton::Right, by_mouse)
            .on_action(by_key)
            .child(measure.absolute().inset_0())
            .children(layer)
    }
}

/// What an element remembers about its menu.
#[derive(Default)]
struct Hanging {
    place: Bounds<Pixels>,
    open: Option<Open>,
}

struct Open {
    menu: Entity<Popup>,
    at: Point<Pixels>,
    _closing: Subscription,
}

/// Open a menu once the press that asked for it has moved the focus.
fn open(
    hanging: &Entity<Hanging>,
    at: Point<Pixels>,
    fill: &Rc<Fill>,
    window: &mut Window,
    cx: &mut App,
) {
    let (hanging, fill) = (hanging.downgrade(), Rc::clone(fill));

    window.defer(cx, move |window, cx| {
        let before = window.focused(cx);
        let menu = fill(cx);
        let menu = cx.new(|cx| Popup::new(menu, before, window, cx));
        let focus = menu.focus_handle(cx);
        let same = hanging.clone();
        // Nothing here holds the menu itself, or it would outlive the element.
        let closing = window.subscribe(&menu, cx, move |menu, _: &DismissEvent, window, cx| {
            // It returns the focus itself, if something had it before.
            if menu.focus_handle(cx).contains_focused(window, cx) {
                window.blur(cx);
            }

            _ = same.update(cx, |hanging, cx| {
                hanging.open = None;
                cx.notify();
            });
        });
        let is_there = hanging
            .update(cx, |hanging, cx| {
                hanging.open = Some(Open {
                    menu,
                    at,
                    _closing: closing,
                });
                cx.notify();
            })
            .is_ok();

        if is_there {
            focus.focus(window, cx);
        }
    });
}

/// The menu above everything else. What lies behind it does not scroll meanwhile.
fn layer(
    menu: Entity<Popup>,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let size = window.viewport_size();
    let hold = div()
        .w(size.width)
        .h(size.height)
        .on_scroll(|_, _, cx| cx.stop_propagation());
    let menu = anchored()
        .position(at)
        .snap_to_window_with_margin(MARGIN)
        .child(arriving(menu, window, cx));

    deferred(
        anchored()
            .position(point(px(0.), px(0.)))
            .child(hold.child(menu)),
    )
    .with_priority(layer_priority(POPUP_PRIORITY))
}
