//! What a menu does with the keyboard, the mouse, and the focus.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    Anchor, AppContext as _, ElementId, TestAppContext, WindowHandle,
    component::{Root, button::Button},
    size,
    test::TestWindowExt as _,
};

use super::*;
use crate::ui::{self, widgets::menu::opening};

/// A button with a menu of three commands, and something else that can have the focus.
struct Page {
    elsewhere: FocusHandle,
    /// The names of the commands that were run.
    done: Rc<RefCell<Vec<&'static str>>>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let elsewhere = self.elsewhere.clone();
        let done = Rc::clone(&self.done);
        let menu = move |_: &App| {
            let elsewhere = elsewhere.clone();
            let command = |name: &'static str| {
                let done = Rc::clone(&done);

                Entry::new(name, move |_, _| done.borrow_mut().push(name))
            };

            Menu::new("Things").group([
                command("First"),
                command("Second").refused(Some("It has to wait".into())),
                Entry::new("Third", move |window, cx| elsewhere.focus(window, cx)),
            ])
        };

        v_flex()
            .child(opening(
                Button::new("things").label("Things"),
                Anchor::TopLeft,
                menu,
            ))
            .child(
                div()
                    .id("elsewhere")
                    .test_support()
                    .track_focus(&self.elsewhere)
                    .child("Something else"),
            )
    }
}

fn entry(place: usize) -> ElementId {
    ("menu-entry", place).into()
}

struct Stage<'a> {
    cx: &'a mut TestAppContext,
    window: WindowHandle<Root>,
    done: Rc<RefCell<Vec<&'static str>>>,
}

impl<'a> Stage<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        cx.update(|cx| {
            ui::init(cx);
            cx.set_reduce_motion(true);
        });
        let done = Rc::default();
        let page = |cx: &mut Context<Page>| Page {
            elsewhere: cx.focus_handle(),
            done: Rc::clone(&done),
        };
        let window = cx.open_window(size(px(400.), px(300.)), |window, cx| {
            let page = cx.new(page);

            Root::new(page, window, cx)
        });
        let mut stage = Self { cx, window, done };

        stage.with(|_, _| {});
        stage
    }

    /// Do something, and draw what comes of it.
    fn with<R>(&mut self, work: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let window = self.window.into();
        let result = self
            .cx
            .update_window(window, |_, window, cx| work(window, cx));

        self.cx.run_until_parked();
        self.cx
            .update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        self.cx.run_until_parked();

        result.unwrap()
    }

    fn click(&mut self, id: impl Into<ElementId>) {
        self.with(|window, cx| window.click(id, cx));
    }

    fn press(&mut self, key: &str) {
        self.with(|window, cx| window.press(key, cx));
    }

    fn is_open(&mut self) -> bool {
        self.with(|window, _| window.try_find("popup-menu").is_some())
    }

    fn is_elsewhere(&mut self) -> bool {
        self.with(|window, _| window.find("elsewhere").focused() == Some(true))
    }

    /// What the commands have done since the last call.
    fn done(&self) -> Vec<&'static str> {
        self.done.take()
    }
}

#[gpui_kit::test]
fn a_command_that_has_to_wait_keeps_the_menu_open(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);

    stage.click("things");
    stage.click(entry(1));
    assert!(stage.is_open(), "somebody is still reading the reason");
    stage.press("home");
    stage.press("down");
    stage.press("enter");
    assert!(stage.is_open());
    assert_eq!(stage.done(), [""; 0]);

    stage.press("up");
    stage.press("enter");
    assert!(!stage.is_open());
    assert_eq!(stage.done(), ["First"]);
}

#[gpui_kit::test]
fn a_command_can_lead_the_keyboard_to_something_else(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);

    stage.click("things");
    stage.click(entry(0));
    assert!(!stage.is_open());
    assert!(!stage.is_elsewhere());

    stage.click("things");
    stage.click(entry(2));
    assert!(!stage.is_open());
    assert!(stage.is_elsewhere());

    // Whoever closes a menu goes on where it was opened.
    stage.click("things");
    stage.press("escape");
    assert!(!stage.is_open());
    assert!(stage.is_elsewhere());
}

/// Any key hides what the pointer is on, until the pointer moves again.
#[gpui_kit::test]
fn the_arrow_keys_go_on_from_the_entry_below_the_pointer(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);

    stage.click("things");
    stage.with(|window, cx| window.hover(entry(1), cx));
    // No entry begins with this letter.
    stage.press("x");
    stage.press("up");
    stage.press("enter");
    assert_eq!(stage.done(), ["First"]);

    // The pointer has nothing to say about it once it has left the menu.
    stage.click("things");
    stage.with(|window, cx| window.hover(entry(0), cx));
    stage.with(|window, cx| window.hover("elsewhere", cx));
    stage.press("enter");
    assert_eq!(stage.done(), [""; 0]);
}
