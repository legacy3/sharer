//! A text field with its label above, and help or an error below.
//!
//! The line below is always there once a field has help, so an error moves nothing.
//! The view owns the `InputState` and passes the element that draws it.

use gpui_kit::{
    AnyElement, App, Entity, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window,
    component::{
        h_flex,
        input::{Input, InputState},
        v_flex,
    },
    div, px,
};

use super::{
    actions::icon,
    in_view::shown_as_a_whole,
    setting::{Control, Described, change_mark, repeated},
};
use crate::ui::{
    assets::Lucide,
    theme::{Palette as _, TypeRoles as _},
};

/// Use it for every value that is typed.
#[derive(IntoElement)]
pub(crate) struct Field {
    label: SharedString,
    help: Option<SharedString>,
    error: Option<SharedString>,
    control: Held,
    /// What stands beside the text, such as a button that fills it in.
    beside: Vec<AnyElement>,
    is_changed: bool,
    is_named_by_heading: bool,
}

enum Held {
    Text(Box<Input>),
    Other(Described),
}

impl Field {
    /// A single line of text. `adjust` sets what only this field needs, such as a mask.
    pub(crate) fn text(
        label: impl Into<SharedString>,
        state: &Entity<InputState>,
        adjust: impl FnOnce(Input) -> Input,
    ) -> Self {
        let label = label.into();
        let input = adjust(Input::new(state).aria_label(label.clone()));

        Self::around(label, Held::Text(Box::new(input)))
    }

    /// Label, help, and error for any other control, for example a select.
    pub(crate) fn new(label: impl Into<SharedString>, control: impl Control + 'static) -> Self {
        Self::around(label.into(), Held::Other(Described::new(control)))
    }

    const fn around(label: SharedString, control: Held) -> Self {
        Self {
            label,
            help: None,
            error: None,
            control,
            beside: Vec::new(),
            is_changed: false,
            is_named_by_heading: false,
        }
    }

    /// Put a button behind the text.
    pub(crate) fn beside(mut self, button: impl IntoElement) -> Self {
        self.beside.push(button.into_any_element());
        self
    }

    /// Leave the name out where the heading right above says the same.
    ///
    /// A screen reader still hears it together with the control.
    pub(crate) const fn named_by_heading(mut self) -> Self {
        self.is_named_by_heading = true;
        self
    }

    /// Say what to type, or what it is used for.
    pub(crate) fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// Replace the help by what is wrong with the value.
    pub(crate) fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    /// Mark the field in the margin while saving would change it.
    pub(crate) const fn changed(mut self, is_changed: bool) -> Self {
        self.is_changed = is_changed;
        self
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let is_wrong = self.error.is_some();
        let mark = change_mark(&self.label, self.is_changed, window, cx).map(|mark| {
            // It stands beside the name, wherever that is.
            let top = if self.is_named_by_heading {
                px(-20.)
            } else {
                px(0.)
            };

            div().absolute().left_0().top(top).child(mark)
        });

        let name =
            (!self.is_named_by_heading).then(|| div().t_row().pb(px(5.)).child(self.label.clone()));
        let about = self.error.or(self.help);
        let (control, line) = match self.control {
            Held::Text(input) => {
                // The input of the kit has a name and nothing else, so the line is a part of it.
                let input = match &about {
                    Some(about) => input.aria_label(format!("{}. {about}", self.label)),
                    None => *input,
                };
                let input = input.bg(t.well);
                let input = if is_wrong {
                    input.border_color(t.danger)
                } else {
                    input
                };
                let line = about.map(|about| repeated(&self.label, about, is_wrong, cx));

                (input.into_any_element(), line)
            }

            Held::Other(control) => control.with(&self.label, about, is_wrong, cx),
        };
        let below = line.map(|line| {
            let mark =
                is_wrong.then(|| icon(Lucide::CircleAlert).text_color(t.danger).size(px(14.)));

            h_flex().mt(px(4.)).gap(px(6.)).children(mark).child(line)
        });
        let control = if self.beside.is_empty() {
            control
        } else {
            h_flex()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(control))
                .children(self.beside)
                .into_any_element()
        };

        shown_as_a_whole(v_flex())
            .relative()
            .items_stretch()
            .w_full()
            .children(mark)
            .children(name)
            .child(control)
            .children(below)
    }
}

impl std::fmt::Debug for Field {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The value is not mentioned: it can be a credential.
        formatter
            .debug_struct("Field")
            .field("label", &self.label)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}
