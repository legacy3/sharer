//! What a menu shows, for the mouse, the keyboard, and assistive technology.
//!
//! The menu of the kit keeps to itself which entry the arrow keys are on.
//! A screen reader would stay silent between the first and the last of them.
//! This one tells it, marks the entry with a ring, and never gets taller than the window.

use std::rc::Rc;

use gpui_kit::{
    Action, App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, ParentElement as _, Pixels, Rems,
    Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement, Styled as _,
    TestSupportExt as _, Toggled, Window, actions,
    base::{
        A11yDisabledExt as _,
        actions::{Cancel, Confirm, SelectDown, SelectFirst, SelectLast, SelectUp},
    },
    component::{Icon, h_flex, kbd::Kbd, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, rems, transparent_black,
};

use super::actions::icon;
use crate::ui::{
    assets::Lucide,
    number::float,
    theme::{self, Palette as _, TypeRoles as _, radius},
};

/// Key context of an open menu. The kit has bound Enter, Escape, and the arrow keys for it.
pub(crate) const CONTEXT: &str = "PopupMenu";
/// Where the commands of a menu have their keys.
const COMMANDS: &str = "ShareR Records";

/// Between the edge of a menu and its entries.
const INSET: Pixels = px(4.);
/// Between two entries.
const GAP: Pixels = px(2.);
/// Height of an entry with one line.
const ENTRY: Rems = rems(1.625);
/// The least distance to the edge of the window.
pub(super) const MARGIN: Pixels = px(8.);

actions!(
    menu,
    [
        /// Close the menu and go on to what follows its button.
        GoOn,
        /// Close the menu and go back to what precedes its button.
        GoBack,
    ]
);

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// The entries of a menu, which are named anew every time that it opens.
pub(crate) struct Menu {
    name: SharedString,
    width: Rems,
    entries: Vec<Entry>,
}

impl Menu {
    /// `name` says what the menu is about. Only a screen reader tells it.
    pub(crate) fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            width: rems(8.),
            entries: Vec::new(),
        }
    }

    /// Be at least this wide.
    pub(crate) const fn width(mut self, width: Rems) -> Self {
        self.width = width;
        self
    }

    /// Add entries, below a line if there are others. A group without entries has no line.
    pub(crate) fn group(mut self, entries: impl IntoIterator<Item = Entry>) -> Self {
        let first = self.entries.len();

        self.entries.extend(entries);

        if let Some(entry) = self.entries.get_mut(first) {
            entry.is_below_line = first > 0;
        }

        self
    }
}

/// One line of a menu.
pub(crate) struct Entry {
    label: SharedString,
    /// Why it has to wait. It can be read, but not be run.
    reason: Option<SharedString>,
    icon: Option<Icon>,
    /// Whether it is the current one of several, if it is one of several.
    is_chosen: Option<bool>,
    is_dangerous: bool,
    is_below_line: bool,
    key: Option<Box<dyn Action>>,
    run: Run,
}

impl Entry {
    pub(crate) fn new(
        label: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            reason: None,
            icon: None,
            is_chosen: None,
            is_dangerous: false,
            is_below_line: false,
            key: None,
            run: Rc::new(run),
        }
    }

    /// One of several things, of which one is chosen. That one has a check mark.
    pub(crate) fn choice(
        label: impl Into<SharedString>,
        is_chosen: bool,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            icon: is_chosen.then(|| icon(Lucide::Check)),
            is_chosen: Some(is_chosen),
            ..Self::new(label, run)
        }
    }

    pub(crate) fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Show the key that does the same without the menu.
    pub(crate) fn key(mut self, action: Option<Box<dyn Action>>) -> Self {
        self.key = action;
        self
    }

    /// Mark what cannot be undone.
    pub(crate) const fn danger(mut self, is_dangerous: bool) -> Self {
        self.is_dangerous = is_dangerous;
        self
    }

    /// Say below the name why it has to wait, if it has to.
    pub(crate) fn refused(mut self, reason: Option<SharedString>) -> Self {
        self.reason = reason;
        self
    }

    fn spoken(&self) -> SharedString {
        match &self.reason {
            Some(reason) => format!("{}. {reason}", self.label).into(),
            None => self.label.clone(),
        }
    }
}

/// How many commands of menus have run. After each of them something else lies there.
#[derive(Debug, Default)]
struct Commands(usize);

impl Global for Commands {}

pub(crate) fn commands(cx: &App) -> usize {
    cx.try_global::<Commands>().map_or(0, |commands| commands.0)
}

/// An open menu.
pub(crate) struct Popup {
    menu: Menu,
    /// The entry below the pointer or the one that the arrow keys have reached.
    current: Option<usize>,
    focus: FocusHandle,
    /// What gets the focus when the menu closes.
    back: Option<FocusHandle>,
    scroll: ScrollHandle,
}

impl Popup {
    /// If a key has opened the menu, Enter runs the first command at once.
    pub(super) fn new(
        menu: Menu,
        back: Option<FocusHandle>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Self {
        let first = if menu.entries.is_empty() {
            None
        } else {
            menu.entries
                .iter()
                .position(|entry| entry.is_chosen == Some(true))
                .or(Some(0))
        };

        Self {
            current: first.filter(|_| window.last_input_was_keyboard()),
            menu,
            focus: cx.focus_handle(),
            back,
            scroll: ScrollHandle::new(),
        }
    }

    fn go_to(&mut self, place: usize, cx: &mut Context<Self>) {
        cx.stop_propagation();

        if place < self.menu.entries.len() {
            self.current = Some(place);
            self.scroll.scroll_to_item(place);
            cx.notify();
        }
    }

    fn up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.menu.entries.len().saturating_sub(1);
        let before = self.current.and_then(|current| current.checked_sub(1));

        self.go_to(before.unwrap_or(last), cx);
    }

    fn down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        let after = self.current.map_or(0, |current| current + 1);

        self.go_to(after % self.menu.entries.len().max(1), cx);
    }

    /// Go to the next entry that begins with the letter of a key.
    fn typed(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let letter = key.key_char.as_deref().unwrap_or(&key.key).to_lowercase();
        let begins = |entry: &Entry| entry.label.to_lowercase().starts_with(&letter);

        // Its name is longer than one letter if a key writes nothing.
        if key.modifiers.modified() || letter.chars().count() != 1 {
            return;
        }

        let count = self.menu.entries.len();
        let after = self.current.map_or(0, |current| current + 1);
        let next = (after..after + count)
            .map(|place| place % count)
            .find(|place| begins(&self.menu.entries[*place]));

        if let Some(place) = next {
            self.go_to(place, cx);
        }
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();

        if let Some(place) = self.current {
            self.run(place, window, cx);
        }
    }

    /// Do what an entry says, and close the menu. One that has to wait keeps it open.
    fn run(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.menu.entries.get(place) else {
            return;
        };

        if entry.reason.is_none() {
            let run = Rc::clone(&entry.run);

            cx.default_global::<Commands>().0 += 1;

            run(window, cx);
            self.close(window, cx);
        }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);

        // A command can have moved the focus to something else, such as a dialog.
        let is_here = window.focused(cx).is_none() || self.focus.contains_focused(window, cx);

        if let Some(back) = self.back.as_ref().filter(|_| is_here) {
            back.focus(window, cx);
        }
    }

    fn point_at(&mut self, place: usize, is_there: bool, window: &Window, cx: &mut Context<Self>) {
        if is_there {
            self.current = Some(place);
        } else if self.current == Some(place) && !window.last_input_was_keyboard() {
            // A key takes the pointer away as well, and goes on from the entry below it.
            self.current = None;
        }

        cx.notify();
    }

    fn entry(&self, place: usize, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tk();
        let entry = &self.menu.entries[place];
        let is_current = self.current == Some(place);
        let is_waiting = entry.reason.is_some();
        let has_icons = |entry: &Entry| entry.icon.is_some() || entry.is_chosen.is_some();
        let is_indented = self.menu.entries.iter().any(has_icons);
        let (surface, ink) = match (is_current, is_waiting) {
            (_, true) => (transparent_black(), t.ink_2),
            (true, false) => t.entry(entry.is_dangerous),
            (false, false) if entry.is_dangerous => (transparent_black(), t.danger),
            (false, false) => (transparent_black(), t.ink),
        };
        let role = if entry.is_chosen.is_some() {
            Role::MenuItemRadio
        } else {
            Role::MenuItem
        };
        let icon = entry
            .icon
            .clone()
            .unwrap_or_else(|| Icon::empty().size(rems(1.)));
        let words = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(entry.label.clone());
        let words = match entry.reason.clone() {
            Some(reason) => v_flex()
                .py(px(3.))
                .max_w(rems(15.5))
                .child(words)
                .child(div().t_small().child(reason)),

            None => words,
        };
        let key = entry
            .key
            .as_ref()
            .and_then(|key| Kbd::binding_for_action(key.as_ref(), Some(COMMANDS), window))
            .map(|key| {
                key.p_0()
                    .flex_nowrap()
                    .border_0()
                    .bg(transparent_black())
                    .text_color(if is_current { ink } else { t.ink_2 })
            });

        let row = h_flex()
            .id(("menu-entry", place))
            .test_support()
            .role(role)
            .aria_label(entry.spoken())
            .aria_position_in_set(place)
            .when_some(entry.is_chosen, |row, is_chosen| {
                row.aria_toggled(Toggled::from(is_chosen))
            })
            .when(
                is_current,
                StatefulInteractiveElement::aria_active_descendant,
            );
        let row = row
            .min_h(ENTRY)
            .px(rems(0.5))
            .gap(px(8.))
            .rounded(radius::CONTROL - INSET)
            .t_body()
            .bg(surface)
            .text_color(ink)
            .when(is_current && window.last_input_was_keyboard(), |row| {
                row.shadow(theme::ring(t.focus))
            });

        row.on_hover(cx.listener(move |popup, is_there: &bool, window, cx| {
            popup.point_at(place, *is_there, window, cx);
        }))
        .on_click(cx.listener(move |popup, _, window, cx| {
            cx.stop_propagation();
            popup.run(place, window, cx);
        }))
        .when(is_indented, |row| row.child(icon.flex_none()))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(12.))
                .justify_between()
                .child(words)
                .children(key),
        )
        .a11y_disabled(is_waiting)
    }

    /// Let the menu answer to the keys that have a name.
    fn answer<E>(menu: E, cx: &Context<Self>) -> E
    where
        E: InteractiveElement,
    {
        let menu = menu
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(|popup, _: &SelectFirst, _, cx| popup.go_to(0, cx)))
            .on_action(cx.listener(|popup, _: &SelectLast, _, cx| {
                popup.go_to(popup.menu.entries.len().saturating_sub(1), cx);
            }));

        menu.on_action(cx.listener(|popup, _: &Cancel, window, cx| popup.close(window, cx)))
            .on_action(cx.listener(|popup, _: &GoOn, window, cx| {
                popup.close(window, cx);
                window.focus_next(cx);
            }))
            .on_action(cx.listener(|popup, _: &GoBack, window, cx| {
                popup.close(window, cx);
                window.focus_prev(cx);
            }))
    }
}

impl EventEmitter<DismissEvent> for Popup {}

impl Focusable for Popup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tk();
        let entries = (0..self.menu.entries.len()).map(|place| {
            let line = self.menu.entries[place].is_below_line.then(|| {
                div()
                    .h(px(1.))
                    .mx(-INSET)
                    .mt(px(2.))
                    .mb(px(4.))
                    .bg(t.hairline)
            });

            // Each is one child, which is what the scroll position counts.
            v_flex()
                .flex_none()
                .children(line)
                .child(self.entry(place, window, cx))
        });
        let entries = v_flex()
            .id("menu-entries")
            .p(INSET)
            .gap(GAP)
            .min_w(self.menu.width)
            .max_w(rems(31.25))
            .max_h(window.viewport_size().height - MARGIN * 2.)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(entries.collect::<Vec<_>>());

        let menu = div()
            .id("popup-menu")
            .test_support()
            .role(Role::Menu)
            .aria_label(self.menu.name.clone())
            .aria_size_of_set(self.menu.entries.len())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .occlude()
            .rounded(radius::CONTROL)
            .bg(t.popover)
            .shadow(t.menu_shadow());

        Self::answer(menu, cx)
            .on_key_down(cx.listener(|popup, event, _, cx| popup.typed(event, cx)))
            .on_mouse_down_out(cx.listener(|popup, _, window, cx| popup.close(window, cx)))
            .child(entries)
    }
}

/// How tall a menu with so many entries in one group is.
pub(super) fn height(entries: usize, window: &Window) -> Pixels {
    let entry = ENTRY.to_pixels(window.rem_size()) + GAP;

    entry * float(entries) - GAP + INSET * 2.
}

/// Register the keys that the kit does not bind in a menu.
pub(super) fn bind_keys(cx: &mut App) {
    let when = Some(CONTEXT);

    cx.bind_keys([
        KeyBinding::new("space", Confirm { secondary: false }, when),
        KeyBinding::new("home", SelectFirst, when),
        KeyBinding::new("end", SelectLast, when),
        KeyBinding::new("tab", GoOn, when),
        KeyBinding::new("shift-tab", GoBack, when),
    ]);
}

#[cfg(all(test, feature = "driver"))]
mod tests;
