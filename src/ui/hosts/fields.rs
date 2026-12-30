//! The fields in which a host is told its address or its key.
//!
//! The controller owns the values, and the inputs follow them.
//! A header that the controller has emptied therefore disappears here as well.

use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _, Subscription,
    Window,
    component::{
        Sizable as _,
        button::{Button, ButtonVariants as _},
        input::{InputContentType, InputEvent, InputState},
    },
};
use sharer::upload::UploaderKind;

use super::{HostDraft, HostField, Problem, connection::ADDRESS_WITH_HEADER_HELP};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{Page, SettingsSection, WizardStep},
    },
    ui::{
        assets::Lucide,
        widgets::{actions::icon, field::Field},
    },
};

/// Enter was pressed in one of the fields. The setup continues then.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Submitted;

/// One input for every [`HostField`]. A view keeps it as an entity as long as it lives.
///
/// Draw a field with [`Self::field`] and lead to it with [`Self::show`].
/// The view has to observe the entity to be drawn again.
#[derive(Debug)]
pub(crate) struct HostFields {
    desktop: Entity<Desktop>,
    draft: HostDraft,
    slots: [Slot; HostField::ALL.len()],
    /// Where the fields were shown last. A revealed key is hidden again somewhere else.
    place: Whereabouts,
    /// The draft of the settings that was followed last, see `SettingsState::revision`.
    revision: u64,
    /// What was missing when the fields were drawn last.
    problem: Option<Problem>,
    _subscription: Subscription,
}

type Whereabouts = (Page, SettingsSection, WizardStep, Option<UploaderKind>);

#[derive(Debug)]
struct Slot {
    field: HostField,
    input: Entity<InputState>,
    /// The button that reveals a secret.
    reveal: FocusHandle,
    /// Somebody has left the field, or was led to it. Only then a mistake is pointed out.
    is_checked: bool,
    /// Whether it is a password field. An address becomes one as soon as it holds a key.
    ///
    /// It only changes back once the focus has left it and its button.
    /// The focus would get lost together with the button, and the field would flicker.
    is_hidden: bool,
    _subscriptions: [Subscription; 2],
}

impl HostFields {
    /// Fill the inputs from the draft.
    pub(crate) fn new(
        desktop: Entity<Desktop>,
        draft: HostDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let slots = HostField::ALL.map(|field| {
            let connection = draft.connection(desktop.read(cx));
            let value = connection.shown(field).to_owned();
            let is_secret = connection.is_secret(field);
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(field.placeholder())
                    .default_value(value)
                    .masked(is_secret)
            });

            let reveal = cx.focus_handle();

            Slot {
                field,
                _subscriptions: [
                    cx.subscribe_in(&input, window, move |fields, input, event, window, cx| {
                        fields.answer(field, input, event, window, cx);
                    }),
                    cx.on_blur(&reveal, window, Self::follow),
                ],
                input,
                reveal,
                is_checked: false,
                is_hidden: is_secret,
            }
        });

        Self {
            place: place(desktop.read(cx), draft),
            revision: desktop.read(cx).state.settings.revision,
            problem: draft.connection(desktop.read(cx)).problem(),
            _subscription: cx.observe_in(&desktop, window, |fields, _, window, cx| {
                fields.follow(window, cx);
            }),
            desktop,
            draft,
            slots,
        }
    }

    /// The field with its label, and its help or mistake.
    ///
    /// A secret has a button that reveals it.
    pub(crate) fn field(&self, field: HostField, cx: &App) -> Field {
        let slot = self.slot(field);
        let connection = self.draft.connection(self.desktop.read(cx));
        let mistake = connection
            .problem()
            .filter(|problem| problem.field == Some(field) && slot.is_checked)
            .map(|problem| problem.words);
        let reveal = slot.is_hidden.then(|| reveal_button(slot, cx));

        Field::text(field.label(), &slot.input, |input| {
            let input = input.id(field.id());

            match reveal {
                // The value of a password field is never read out, not even a revealed one.
                Some(button) => input
                    .content_type(InputContentType::Password)
                    .suffix(button),

                None => input,
            }
        })
        .help(field.help(&connection))
        .error(mistake)
    }

    /// The address above the fields of its header, or alone.
    ///
    /// What becomes of the header is said as soon as they open.
    /// With the first letter of a key the line would push them away from under the cursor.
    pub(crate) fn address(&self, is_header_open: bool, cx: &App) -> Field {
        let field = self.field(HostField::Address, cx);

        if is_header_open {
            field.help(ADDRESS_WITH_HEADER_HELP)
        } else {
            field
        }
    }

    /// Put the cursor into a field that nobody has filled in yet.
    pub(crate) fn begin(&mut self, field: HostField, window: &mut Window, cx: &mut Context<Self>) {
        self.slot(field)
            .input
            .clone()
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Put the cursor into a field and point out what is wrong with it.
    pub(crate) fn show(&mut self, field: HostField, window: &mut Window, cx: &mut Context<Self>) {
        for slot in &mut self.slots {
            if slot.field == field {
                slot.is_checked = true;
                slot.input.update(cx, |input, cx| input.focus(window, cx));
            }
        }

        cx.notify();
    }

    fn slot(&self, field: HostField) -> &Slot {
        // The slots were made from the same list, in which every field has its place.
        &self.slots[HostField::ALL
            .iter()
            .position(|other| *other == field)
            .unwrap_or_default()]
    }

    fn answer(
        &mut self,
        field: HostField,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let value = input.read(cx).value().to_string();
                let draft = self.draft;

                shell::act(cx, move |desktop| draft.store(field, value, desktop));
            }

            InputEvent::Blur => {
                for slot in &mut self.slots {
                    slot.is_checked |= slot.field == field;
                }

                self.follow(window, cx);
                cx.notify();
            }

            InputEvent::PressEnter { .. } => cx.emit(Submitted),

            InputEvent::Focus => {}
        }
    }

    /// The draft has changed, perhaps because of something that was typed here.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = place(self.desktop.read(cx), self.draft);
        let problem = self.draft.connection(self.desktop.read(cx)).problem();
        let has_moved = place != self.place;
        let mut has_changed = has_moved || problem != self.problem;
        let revision = self.desktop.read(cx).state.settings.revision;
        let was_replaced = revision != self.revision;

        self.place = place;
        self.revision = revision;
        self.problem = problem;

        for slot in &mut self.slots {
            let connection = self.draft.connection(self.desktop.read(cx));
            let value = connection.shown(slot.field);
            let input = slot.input.read(cx);
            let has_focus =
                input.focus_handle(cx).is_focused(window) || slot.reveal.is_focused(window);
            // The draft hears of a composed text only when the input method is done.
            let is_composed = input.is_composing() && !has_moved && !was_replaced;
            // Whoever has just emptied the name is about to type another one.
            let is_typed =
                is_composed || has_focus && connection.value(slot.field) == input.value().as_ref();
            // Setting the same value again would move the cursor to the end.
            let news = (!is_typed && input.value() != value).then(|| value.to_owned());
            let is_new = has_moved || news.is_some();
            let stays_hidden = slot.is_hidden && is_typed && !has_moved;
            let is_secret = stays_hidden || connection.is_secret(slot.field);

            if let Some(value) = news {
                slot.input
                    .update(cx, |input, cx| input.set_value(value, window, cx));
            }

            if is_new || is_secret != slot.is_hidden {
                has_changed = true;
                slot.is_hidden = is_secret;
                slot.input
                    .update(cx, |input, cx| input.set_masked(is_secret, window, cx));
            }

            slot.is_checked &= !is_new;
        }

        // The controller also reports what has nothing to do with hosts, such as progress.
        if has_changed {
            cx.notify();
        }
    }
}

impl EventEmitter<Submitted> for HostFields {}

fn place(desktop: &Desktop, draft: HostDraft) -> Whereabouts {
    let state = &desktop.state;

    (
        state.page,
        state.settings.section,
        state.wizard.step,
        draft.connection(desktop).kind,
    )
}

fn reveal_button(slot: &Slot, cx: &App) -> Button {
    let is_masked = slot.input.read(cx).presentation().is_masked();
    let input = slot.input.clone();
    let (name, label) = if is_masked {
        (Lucide::Eye, "Show")
    } else {
        (Lucide::EyeOff, "Hide")
    };
    let label = format!("{label} {}", slot.field.label());

    Button::new("reveal")
        .track_focus(&slot.reveal)
        .ghost()
        .small()
        .icon(icon(name))
        .tooltip(label)
        .on_click(move |_, window, cx| {
            input.update(cx, |input, cx| input.toggle_masked(window, cx));
        })
}
