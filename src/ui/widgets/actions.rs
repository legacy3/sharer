//! Buttons in the few roles of the product.
//!
//! All are gpui-kit buttons, so keyboard, focus ring, and disabled state come from there.
//! Only surface and shadow are set here. A view has one [`primary`] at most.

use gpui_kit::{
    App, ClickEvent, ElementId, InteractiveElement, Interactivity, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement, StyleRefinement, Styled, Window,
    component::{
        Disableable as _, Icon, Selectable, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
    },
    div, px, rems,
};

use crate::ui::{
    assets::Lucide,
    theme::{Palette as _, TypeRoles as _, layout},
};

/// A button that can be told whatever any other element can, such as a description.
///
/// The button of the kit keeps that to itself. A popover tells it whether its menu is open.
pub(crate) struct WholeButton(pub Button);

impl IntoElement for WholeButton {
    type Element = <Button as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.0.into_element()
    }
}

impl Styled for WholeButton {
    fn style(&mut self) -> &mut StyleRefinement {
        self.0.style()
    }
}

impl InteractiveElement for WholeButton {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}

impl StatefulInteractiveElement for WholeButton {}

impl Selectable for WholeButton {
    fn selected(self, selected: bool) -> Self {
        Self(self.0.selected(selected))
    }

    fn is_selected(&self) -> bool {
        self.0.is_selected()
    }

    fn open(self, open: bool) -> Self {
        Self(self.0.open(open).aria_expanded(open))
    }

    fn is_open(&self) -> bool {
        self.0.is_open()
    }
}

/// An icon in the size of the text beside it.
pub(crate) fn icon(name: Lucide) -> Icon {
    Icon::new(name).size(rems(1.))
}

/// The one default action of a view.
pub(crate) fn primary(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    lead(Button::new(id).label(label), cx)
}

/// Give a button the surface and the light of a [`primary`] one.
pub(crate) fn lead(button: Button, cx: &App) -> Button {
    button
        .primary()
        .shadow(cx.tk().primary_shadow())
        .active(|style| style.shadow(Vec::new()))
}

/// A raised, quiet button: every action beside the default one, also "Cancel".
pub(crate) fn plate(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    raise(Button::new(id).secondary().label(label), cx)
}

/// A [`plate`] that takes something away, but is not the default action.
///
/// The words are colored themselves, because the kit gives the button another color on hover.
pub(crate) fn danger_plate(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let label = label.into();
    let words = div()
        .text_color(cx.tk().danger)
        .whitespace_nowrap()
        .child(label.clone());

    raise(
        Button::new(id)
            .secondary()
            .accessibility_label(label)
            .child(words),
        cx,
    )
}

/// Give a button the surface and the shadow of a [`plate`].
pub(crate) fn raise(button: Button, cx: &App) -> Button {
    button
        .shadow(cx.tk().key_shadow())
        .active(|style| style.shadow(Vec::new()))
}

/// Lay a button flat while there is a reason why it cannot be pressed.
///
/// The tooltip tells the reason. Without one the button stays as it is.
pub(crate) fn refuse(button: Button, reason: Option<impl Into<SharedString>>) -> Button {
    match reason {
        Some(reason) => button
            .ghost()
            .shadow(Vec::new())
            .disabled(true)
            .tooltip(reason),

        None => button,
    }
}

/// The words for the tooltip of a button whose explanation changes.
///
/// The kit keeps showing what a tooltip said when it came up, for as long as the pointer rests.
/// It only lets go of a button without one, so there is none for the frame of a change.
pub(crate) fn current_hint(
    id: impl Into<ElementId>,
    words: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Option<SharedString> {
    let id = ElementId::from((id.into(), "hint"));
    let shown = window.use_keyed_state(id, cx, |_, _| words.clone());

    if *shown.read(cx) == words {
        return words;
    }

    shown.update(cx, |shown, _| *shown = words);
    window.request_animation_frame();

    None
}

/// An icon without a surface. Its name is the tooltip and the accessible label.
pub(crate) fn quiet_icon(
    id: impl Into<ElementId>,
    name: Lucide,
    label: impl Into<SharedString>,
) -> Button {
    // The kit reads a tooltip as the name where there is none. With both it would say it twice.
    Button::new(id)
        .ghost()
        .small()
        .icon(icon(name))
        .tooltip(label)
}

/// A quiet action on a line of its own, for what is rarely needed.
///
/// Its surface reaches [`layout::OUTSET`] beyond the text.
/// A margin of `-layout::OUTSET` puts the icon on the edge of the column.
pub(crate) fn quiet_line(
    id: impl Into<ElementId>,
    name: Lucide,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    let face = h_flex()
        .size_full()
        .gap(px(8.))
        .child(icon(name))
        .child(div().t_body().child(label.clone()));

    Button::new(id)
        .ghost()
        .small()
        .h(rems(1.75))
        .px(layout::OUTSET)
        .accessibility_label(label)
        .child(face)
}

/// Whether this is not the second half of a double click.
///
/// Ask it where something comes to lie below the pointer after a click.
pub(crate) fn is_single(event: &ClickEvent) -> bool {
    event.click_count() <= 1
}
