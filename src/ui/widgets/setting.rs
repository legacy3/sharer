//! One setting on a line: its name on the left, its control on the right.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    Rems, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
    component::{button::Button, h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, rems,
};

use super::{
    Named,
    actions::WholeButton,
    heading::group_heading,
    in_view::shown_as_a_whole,
    spoken::{Spoken as _, text},
};
use crate::ui::{
    motion,
    theme::{Palette as _, TypeRoles as _, layout},
};

type Press = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a row or a field holds.
pub(crate) trait Control: IntoElement + Sized {
    /// Whether a screen reader hears the line about the setting together with this control.
    const IS_DESCRIBED: bool = true;

    /// Say `about` after the name and the state of the control.
    #[must_use]
    fn described(self, about: SharedString) -> Self;
}

/// Several controls, or one that says everything itself. The line stands beside them as text.
impl Control for Div {
    const IS_DESCRIBED: bool = false;

    fn described(self, _: SharedString) -> Self {
        self
    }
}

impl Control for Button {
    fn described(self, about: SharedString) -> Self {
        WholeButton(self).aria_description(about).0
    }
}

/// A [`Control`] that waits for the line about it.
pub(super) struct Described {
    build: Box<dyn FnOnce(Option<SharedString>) -> AnyElement>,
    is_described: bool,
}

impl Described {
    pub(super) fn new<C>(control: C) -> Self
    where
        C: Control + 'static,
    {
        Self {
            build: Box::new(|about| match about {
                Some(about) => control.described(about).into_any_element(),
                None => control.into_any_element(),
            }),
            is_described: C::IS_DESCRIBED,
        }
    }

    /// The control, and the line about it if there is one.
    pub(super) fn with(
        self,
        label: &SharedString,
        words: Option<SharedString>,
        is_wrong: bool,
        cx: &App,
    ) -> (AnyElement, Option<Named>) {
        let line = if self.is_described {
            repeated
        } else {
            explanation
        };
        let line = words.clone().map(|words| line(label, words, is_wrong, cx));

        ((self.build)(words), line)
    }
}

/// The words never get narrower than this. A control without room beside them goes below.
const WORDS: Rems = rems(10.);

/// Use it for every setting whose control fits beside its name.
/// A text field that needs the whole width goes into a [`super::field::Field`] instead.
#[derive(IntoElement)]
pub(crate) struct SettingRow {
    label: SharedString,
    help: Option<SharedString>,
    error: Option<SharedString>,
    control: Option<Described>,
    is_first: bool,
    is_changed: bool,
    press: Option<Press>,
    behind: Option<AnyElement>,
}

impl SettingRow {
    /// Give the control the same accessible label as the row.
    pub(crate) fn new(label: impl Into<SharedString>, control: impl Control + 'static) -> Self {
        Self::around(label.into(), Some(Described::new(control)))
    }

    /// The same line above fields that belong together, which need its whole width.
    pub(crate) fn above_fields(label: impl Into<SharedString>) -> Self {
        Self::around(label.into(), None)
    }

    const fn around(label: SharedString, control: Option<Described>) -> Self {
        Self {
            label,
            help: None,
            error: None,
            control,
            is_first: false,
            is_changed: false,
            press: None,
            behind: None,
        }
    }

    /// Explain the consequence of the setting, not its name.
    pub(crate) fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// Replace the help by what is wrong with the value.
    pub(crate) fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    /// Leave out the line above the first row of a group.
    pub(crate) const fn first(mut self) -> Self {
        self.is_first = true;
        self
    }

    /// Mark the setting in the margin while saving would change it.
    pub(crate) const fn changed(mut self, is_changed: bool) -> Self {
        self.is_changed = is_changed;
        self
    }

    /// Let the whole row do what its control does, as with a switch.
    ///
    /// The control has to keep its own clicks to itself.
    pub(crate) fn on_press(mut self, press: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.press = Some(Rc::new(press));
        self
    }

    /// Lay something under the whole row, for example an element that learns where it is.
    pub(crate) fn behind(mut self, element: Option<impl IntoElement>) -> Self {
        self.behind = element.map(IntoElement::into_any_element);
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tk();
        let is_wrong = self.error.is_some();
        let mark = change_mark(&self.label, self.is_changed, window, cx);
        let about = self.error.or(self.help);
        let (control, below) = match self.control {
            Some(control) => {
                let (control, line) = control.with(&self.label, about, is_wrong, cx);

                (Some(control), line)
            }

            None => (
                None,
                about.map(|about| explanation(&self.label, about, is_wrong, cx)),
            ),
        };
        // The control says its name itself.
        let name = if control.is_some() {
            div().child(self.label.clone())
        } else {
            div().child(text(self.label.clone()))
        };
        let words = v_flex()
            .relative()
            .items_stretch()
            .flex_1()
            .min_w(WORDS)
            .id(ElementId::from((
                ElementId::from("words"),
                self.label.clone(),
            )))
            .test_support()
            .children(mark)
            .child(name.t_row())
            .children(below);

        let row = shown_as_a_whole(h_flex())
            .id(ElementId::from((
                ElementId::from("row"),
                self.label.clone(),
            )))
            .when_some(self.press, |row, press| {
                row.on_click(move |_, window, cx| press(window, cx))
            });

        row.relative()
            .flex_wrap()
            .justify_between()
            .gap_x(px(24.))
            .gap_y(px(8.))
            .min_h(rems(2.75))
            .py(px(9.))
            .when(!self.is_first, |row| {
                row.border_t_1().border_color(t.hairline)
            })
            .children(self.behind)
            .child(words)
            .children(control.map(|control| div().flex_none().child(control)))
    }
}

impl std::fmt::Debug for SettingRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SettingRow")
            .field("label", &self.label)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

/// A line about one setting that its control does not say. A mistake is announced.
pub(crate) fn explanation(
    label: &SharedString,
    words: SharedString,
    is_wrong: bool,
    cx: &App,
) -> Named {
    let line = repeated(label, words.clone(), is_wrong, cx);

    if is_wrong { line } else { line.spoken(words) }
}

/// The same line where its control says it as well. Nobody hears it twice.
pub(super) fn repeated(
    label: &SharedString,
    words: SharedString,
    is_wrong: bool,
    cx: &App,
) -> Named {
    let line = div()
        .id(ElementId::from((
            ElementId::from("explanation"),
            label.clone(),
        )))
        .test_support()
        .min_w_0()
        .t_small()
        .text_color(cx.tk().ink_2)
        .child(words.clone());

    if is_wrong {
        line.role(Role::Alert)
            .aria_label(words)
            .text_color(cx.tk().danger)
    } else {
        line
    }
}

/// A dot in the margin, at the height of the first line. The parent has to be `relative`.
pub(super) fn change_mark(
    label: &SharedString,
    is_changed: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    let id = ElementId::from((ElementId::from("changed"), label.clone()));
    let share = if is_changed { 1. } else { 0. };
    // A mark that was there before the page was left is there again at once.
    let share = motion::ease(id, share, motion::QUICK, window, cx);

    (share > 0.).then(|| {
        div()
            .absolute()
            .left(px(-12.))
            .top(px(7.))
            .size(px(6.))
            .rounded_full()
            .bg(cx.tk().ink)
            .opacity(share)
    })
}

/// A titled run of settings. Children are [`SettingRow`]s and fields.
///
/// It is never wider than a form may be, so that a label stays near its control.
pub(crate) fn setting_group(id: &'static str, title: impl Into<SharedString>) -> Div {
    v_flex()
        .items_stretch()
        .w_full()
        .max_w(layout::FORM)
        .child(group_heading(id, title).pb(px(4.)))
}
