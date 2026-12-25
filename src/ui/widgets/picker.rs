//! A field whose value is one of a few that a menu offers.
//!
//! It looks like a field for text and opens like every other menu.
//! Take [`super::segments`] or radio buttons where there is room for all of them.

use std::rc::Rc;

use gpui_kit::{
    Anchor, App, Bounds, ElementId, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Pixels, Rems, RenderOnce, Role, SharedString, Styled as _, Window,
    base::actions::{SelectDown, SelectUp},
    canvas,
    component::{Icon, button::Button, h_flex},
    div,
    prelude::FluentBuilder as _,
    px, rems,
};

use super::{
    menu_button::MenuButton,
    popup::{self, Entry, Menu},
    setting::Control,
};
use crate::ui::{
    assets::Lucide,
    theme::{Palette as _, TypeRoles as _},
};

/// Key context of the closed field, whose arrow keys open it.
pub(super) const CONTEXT: &str = "Picker";

type Choose = dyn Fn(usize, &mut Window, &mut App);

/// What a field offers.
pub(crate) struct Choices {
    /// Of the button, and of the setting that it belongs to.
    pub id: SharedString,
    /// What is chosen here. A screen reader says it in front of the value.
    pub name: SharedString,
    pub width: Rems,
    pub options: Vec<&'static str>,
    /// The place of the current one.
    pub chosen: Option<usize>,
}

/// The field with its menu.
#[derive(IntoElement)]
pub(crate) struct Picker {
    choices: Choices,
    about: Option<SharedString>,
    choose: Rc<Choose>,
}

impl Picker {
    /// `choose` gets the place of what was chosen.
    pub(crate) fn new(
        choices: Choices,
        choose: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            choices,
            about: None,
            choose: Rc::new(choose),
        }
    }
}

impl Control for Picker {
    fn described(mut self, about: SharedString) -> Self {
        self.about = Some(about);
        self
    }
}

impl RenderOnce for Picker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let Self {
            choices,
            about,
            choose,
        } = self;
        let Choices {
            id,
            name,
            width,
            options,
            chosen,
        } = choices;
        let value = chosen.and_then(|place| options.get(place).copied());
        let value = value.unwrap_or_default();
        let place = ElementId::from((ElementId::from(id.clone()), "place"));
        let place = window.use_keyed_state(place, cx, |_, _| Bounds::default());
        let anchor = side(*place.read(cx), options.len(), window);
        let measure = canvas(
            move |now, _, cx| place.update(cx, |place, _| *place = now),
            |_, (), _, _| {},
        );
        let face = h_flex()
            .size_full()
            .gap(px(4.))
            .justify_between()
            .child(div().t_body().min_w_0().text_ellipsis().child(value))
            .child(
                Icon::new(Lucide::ChevronDown)
                    .size(rems(1.))
                    .text_color(t.ink_2),
            );
        // Linux hears the value of a field for text, and of no other.
        let spoken = if cfg!(target_os = "linux") {
            format!("{name}: {value}").into()
        } else {
            name.clone()
        };
        let field = Button::new(id)
            .outline()
            .role(Role::ComboBox)
            .accessibility_label(spoken)
            .w(width)
            .h(rems(2.))
            .px(px(12.))
            .bg(t.well)
            .border_color(t.control)
            .key_context(CONTEXT)
            .child(face)
            .when_some(about, Button::described);
        let field = MenuButton::new(field, anchor, move |_| {
            let entries = options.iter().enumerate().map(|(place, words)| {
                let choose = Rc::clone(&choose);

                Entry::choice(*words, Some(place) == chosen, move |window, cx| {
                    choose(place, window, cx);
                })
            });

            Menu::new(name.clone()).width(width).group(entries)
        })
        .showing(value);

        div()
            .relative()
            .child(field)
            .child(measure.absolute().inset_0())
    }
}

/// Where the menu opens: above the field if there is only room there.
fn side(field: Bounds<Pixels>, options: usize, window: &Window) -> Anchor {
    let menu = popup::height(options, window) + popup::MARGIN;
    let below = window.viewport_size().height - field.bottom();

    if below < menu && field.top() > menu {
        Anchor::BottomLeft
    } else {
        Anchor::TopLeft
    }
}

/// Register the keys that open a field. The kit does the same for its own.
pub(super) fn bind_keys(cx: &mut App) {
    let when = Some(CONTEXT);

    cx.bind_keys([
        KeyBinding::new("down", SelectDown, when),
        KeyBinding::new("up", SelectUp, when),
        KeyBinding::new("alt-down", SelectDown, when),
        KeyBinding::new("alt-up", SelectUp, when),
    ]);
}
