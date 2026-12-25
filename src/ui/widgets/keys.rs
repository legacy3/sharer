//! The keys of the deck below the bench: the large buttons that start something.
//!
//! A key says what it does and, below, its shortcut or its consequence.
//! It keeps its place and its width in every state.

use gpui_kit::{
    App, Div, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, black,
    component::{
        Disableable as _,
        button::{Button, ButtonCustomVariant, ButtonVariants as _},
        h_flex, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems, white,
};

use super::{
    actions::{current_hint, icon, lead},
    place::Place,
};
use crate::ui::{
    assets::Lucide,
    motion,
    theme::{Palette as _, TypeRoles as _, radius},
};

/// What a key is at the moment.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum KeyRole {
    #[default]
    Normal,
    /// The one default action of the page.
    Main,
    /// Something runs, and this key ends it.
    Live,
}

/// What a key stands for, apart from its state.
#[derive(Clone, Debug)]
pub(crate) struct KeyFace {
    pub id: &'static str,
    pub label: SharedString,
    /// The shortcut, or what the outside world will get.
    pub second: SharedString,
    pub icon: Lucide,
    /// Where the result goes. Only a public result colors the icon.
    pub place: Place,
}

type OnPress = Box<dyn Fn(&mut Window, &mut App)>;
type OnHover = Box<dyn Fn(bool, &mut Window, &mut App)>;

/// One key. Collect them in a row of equal height.
#[derive(IntoElement)]
pub(crate) struct Key {
    face: KeyFace,
    role: KeyRole,
    is_compact: bool,
    is_wide: bool,
    /// Why the key cannot be pressed. A pressable key has none.
    refusal: Option<SharedString>,
    focus: Option<FocusHandle>,
    on_press: OnPress,
    on_hover: Option<OnHover>,
}

impl Key {
    /// A key that runs `on_press`.
    pub(crate) fn new(face: KeyFace, on_press: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            face,
            role: KeyRole::Normal,
            is_compact: false,
            is_wide: false,
            refusal: None,
            focus: None,
            on_press: Box::new(on_press),
            on_hover: None,
        }
    }

    /// Make it the default action, or the one that ends what runs.
    pub(crate) const fn role(mut self, role: KeyRole) -> Self {
        self.role = role;
        self
    }

    /// For small windows: the second line becomes the tooltip.
    pub(crate) const fn compact(mut self, is_compact: bool) -> Self {
        self.is_compact = is_compact;
        self
    }

    /// Let it take more room, for a second line with a name of any length.
    pub(crate) const fn wide(mut self) -> Self {
        self.is_wide = true;
        self
    }

    /// Lay the key flat and say why in its tooltip.
    pub(crate) fn refuse(mut self, reason: Option<impl Into<SharedString>>) -> Self {
        self.refusal = reason.map(Into::into);
        self
    }

    /// Let the page know when the key has the focus.
    pub(crate) fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Tell when the pointer comes and goes, to show what the key would do.
    pub(crate) fn on_hover(mut self, act: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(act));
        self
    }

    fn engraving(&self, cx: &App) -> Div {
        let t = cx.tk();
        let is_public = self.face.place != Place::Here;
        let (glyph, first, second) = match self.role {
            _ if self.refusal.is_some() => (
                t.ink_2.opacity(0.6),
                t.ink_2.opacity(0.85),
                t.ink_2.opacity(0.7),
            ),

            KeyRole::Live => (t.on_fill, t.on_fill, t.on_fill),

            KeyRole::Main => (t.on_primary, t.on_primary, t.on_primary_2),

            KeyRole::Normal if is_public => (t.public, t.ink, t.ink_2),

            KeyRole::Normal => (t.ink, t.ink, t.ink_2),
        };
        let icon = icon(self.face.icon).size(px(18.)).text_color(glyph);
        let label = div()
            .t_row()
            .line_height(rems(1.125))
            .text_color(first)
            .truncate()
            .child(self.face.label.clone());

        if self.is_compact {
            return v_flex()
                .size_full()
                .items_start()
                .justify_center()
                .gap(px(3.))
                .px(px(10.))
                .child(icon.size(px(16.)))
                .child(label);
        }

        let second = div()
            .text_size(rems(0.766))
            .line_height(rems(1.))
            .text_color(second)
            // What becomes of a shortcut or a link stands at the end.
            .text_ellipsis_middle()
            .child(self.face.second.clone());

        h_flex()
            .size_full()
            .gap(px(10.))
            .px(px(12.))
            .child(icon.flex_none())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_stretch()
                    .child(label)
                    .when(!self.face.second.is_empty(), |words| words.child(second)),
            )
    }

    fn surface(&self, cx: &App) -> Button {
        let t = cx.tk();
        let button = Button::new(self.face.id);

        if self.refusal.is_some() {
            return button.ghost();
        }

        match self.role {
            KeyRole::Main => lead(button, cx),

            KeyRole::Normal => button.secondary().shadow(t.key_shadow()),

            KeyRole::Live => {
                let live = ButtonCustomVariant::new(cx)
                    .color(t.local_fill)
                    .foreground(t.on_fill)
                    .hover(motion::mix(t.local_fill, white(), 0.14))
                    .active(motion::mix(t.local_fill, black(), 0.1));

                // The kit would tint the surface at rest instead of filling it.
                button.custom(live).bg(t.local_fill).shadow(t.key_shadow())
            }
        }
    }

    fn tooltip(&self) -> Option<SharedString> {
        self.refusal.clone().or_else(|| {
            let is_hidden = self.is_compact && !self.face.second.is_empty();

            is_hidden.then(|| self.face.second.clone())
        })
    }

    /// Name for screen readers, with what the second line says.
    ///
    /// A tooltip that has the second line describes the key already.
    fn spoken(&self) -> SharedString {
        let is_described = self.is_compact && self.refusal.is_none();

        if self.face.second.is_empty() || is_described {
            self.face.label.clone()
        } else {
            format!("{}, {}", self.face.label, self.face.second).into()
        }
    }
}

impl RenderOnce for Key {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let engraving = self.engraving(cx);
        let tooltip = current_hint(self.face.id, self.tooltip(), window, cx);
        let spoken = self.spoken();
        let surface = self.surface(cx);
        let on_press = self.on_press;
        let on_hover = self.on_hover;
        let surface = surface
            .accessibility_label(spoken)
            .disabled(self.refusal.is_some())
            .rounded(radius::PLATE)
            .p_0()
            .w_full()
            .h(rems(if self.is_compact { 3.125 } else { 3.25 }))
            .when_some(tooltip, Button::tooltip)
            .active(|style| style.shadow(Vec::new()))
            .on_click(move |_, window, cx| on_press(window, cx))
            .when_some(self.focus, |key, focus| key.track_focus(&focus))
            .child(engraving);

        // The button cannot tell about the pointer itself, because its tooltip already does.
        v_flex()
            .id((self.face.id, 0_usize))
            .items_stretch()
            .min_w(rems(if self.is_compact { 3.75 } else { 6. }))
            .max_w(rems(if self.is_wide { 18. } else { 12.5 }))
            .flex_shrink_1()
            .when_some(on_hover, |area, on_hover| {
                area.on_hover(move |is_inside, window, cx| on_hover(*is_inside, window, cx))
            })
            .child(surface)
    }
}

impl std::fmt::Debug for Key {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Key")
            .field("face", &self.face)
            .field("role", &self.role)
            .field("refusal", &self.refusal)
            .finish_non_exhaustive()
    }
}
