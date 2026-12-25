//! A button that opens a menu, for the mouse, the keyboard, and assistive technology.
//!
//! It opens on a press of the mouse or on a key.
//! The button says whether its menu is open, and it can be asked to open it.

use std::mem;

use gpui_kit::{
    AccessibleAction, Anchor, App, AppContext as _, Context, DismissEvent, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Window,
    base::actions::{Confirm, SelectDown, SelectUp},
    component::{
        button::Button,
        popover::{Popover, PopoverState},
    },
};

use super::{
    actions::WholeButton,
    menu_layer::{Fill, arriving},
    popup::{Menu, Popup},
};

/// A button with its menu.
#[derive(IntoElement)]
pub(crate) struct MenuButton {
    trigger: WholeButton,
    anchor: Anchor,
    fill: Box<Fill>,
    /// What was chosen, if the button is a field that shows it.
    value: Option<SharedString>,
}

impl MenuButton {
    pub(crate) fn new(
        button: Button,
        anchor: Anchor,
        fill: impl Fn(&App) -> Menu + 'static,
    ) -> Self {
        Self {
            trigger: WholeButton(button),
            anchor,
            fill: Box::new(fill),
            value: None,
        }
    }

    /// Be a field with this value, which the arrow keys open as well.
    ///
    /// The button needs a key context that binds them.
    pub(crate) fn showing(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }
}

impl RenderOnce for MenuButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            mut trigger,
            anchor,
            fill,
            value,
        } = self;
        let id = trigger.interactivity().element_id.clone();
        let key = SharedString::from(format!("menu-button:{id:?}"));
        let focus = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx).clone();
        let key = SharedString::from(format!("menu-of-button:{id:?}"));
        let open = window.use_keyed_state(key.clone(), cx, |_, _| Open::default());
        let trigger = WholeButton(trigger.0.track_focus(&focus)).capture_any_mouse_down({
            let open = open.clone();

            move |_, window, cx| {
                let before = window.focused(cx);

                open.update(cx, |open, _| open.remember(before));
            }
        });

        // On Windows a button with a menu gets the two others instead of a click.
        let trigger = [
            AccessibleAction::Click,
            AccessibleAction::Expand,
            AccessibleAction::Collapse,
        ]
        .into_iter()
        .fold(trigger, |trigger, action| {
            let focus = focus.clone();

            trigger.on_a11y_action(action, move |_, window, cx| press(&focus, window, cx))
        });

        let trigger = match value {
            Some(value) => {
                let (up, down) = (focus.clone(), focus.clone());

                trigger
                    .aria_value(value)
                    .on_action(move |_: &SelectUp, window, cx| press(&up, window, cx))
                    .on_action(move |_: &SelectDown, window, cx| press(&down, window, cx))
            }

            None => trigger,
        };

        Popover::new(SharedString::from(format!("popover:{key}")))
            .appearance(false)
            .overlay_closable(false)
            .trigger(trigger)
            .anchor(anchor)
            .content(move |_, window, cx| {
                let menu = open.read(cx).menu.clone();
                let menu = menu.unwrap_or_else(|| hang(&open, &focus, &fill, window, cx));

                arriving(menu, window, cx)
            })
    }
}

/// The menu of a button, which is filled again every time that it opens.
#[derive(Default)]
struct Open {
    menu: Option<Entity<Popup>>,
    /// What had the focus when the mouse pressed the button. A key leaves it on the button.
    before: Option<FocusHandle>,
}

impl Open {
    fn remember(&mut self, before: Option<FocusHandle>) {
        // A press that closes the menu finds the focus in there.
        if self.menu.is_none() {
            self.before = before;
        }
    }
}

/// Fill the menu of a popover, and close the popover together with it.
fn hang(
    open: &Entity<Open>,
    button: &FocusHandle,
    fill: &Fill,
    window: &mut Window,
    cx: &mut Context<PopoverState>,
) -> Entity<Popup> {
    let menu = fill(cx);
    let menu = cx.new(|cx| Popup::new(menu, Some(button.clone()), window, cx));

    open.update(cx, |open, _| open.menu = Some(menu.clone()));
    menu.focus_handle(cx).focus(window, cx);

    // Nothing here holds the menu itself, or it would outlive the button.
    let popover = cx.entity().downgrade();
    let button = button.downgrade();
    let open = open.downgrade();

    window
        .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
            _ = popover.update(cx, |popover, cx| popover.dismiss(window, cx));

            let Ok(Open { before, .. }) = open.update(cx, |open, _| mem::take(open)) else {
                return;
            };
            let is_back = button
                .upgrade()
                .is_some_and(|button| button.is_focused(window));

            // A command can have moved the focus to something else.
            if let Some(before) = before.filter(|_| is_back) {
                before.focus(window, cx);
            }
        })
        .detach();

    menu
}

/// Do what Enter does on the button. The focus returns there after the menu has closed.
fn press(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    focus.focus(window, cx);
    focus.dispatch_action(&Confirm { secondary: false }, window, cx);
}
