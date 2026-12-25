//! The global shortcuts: which keys they are, and how new ones are recorded.

use std::{cell::Cell, rc::Rc};

use global_hotkey::hotkey::Modifiers;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
    component::{
        Disableable as _, Sizable as _,
        button::{Button, ButtonCustomVariant, ButtonVariants as _},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems,
};
use sharer::presentation::display_shortcut;

use super::{
    SettingsPage,
    form::{Form, edit, hint},
    unfold::{lasting, unfold},
};
use crate::{
    app::{
        desktop::Desktop,
        launch::SystemSettings,
        shell,
        state::{DeadShortcut, SettingsState, ShortcutSlot, Tone},
    },
    ui::{
        assets::Lucide,
        changes::Setting,
        motion::motion_id,
        theme::{Palette as _, TypeRoles as _, radius},
        voice::News,
        widgets::{
            actions::{plate, quiet_icon},
            answers::{CopyButton, CopyLook},
            in_view::shown_as_a_whole,
            keycaps::{CapSize, KeyCaps},
            note::Note,
            setting::{Control as _, SettingRow, explanation, setting_group},
            spoken::Spoken as _,
        },
        words::{self, TRAY, by_system},
    },
};

const FIELD: Rems = rems(12.);

/// A command with the path of a usual installation.
const COMMAND: Rems = rems(20.);

const NO_KEYS: &str = "This desktop keeps shortcuts to itself. To capture from any app, add these \
                       commands in its keyboard settings.";

const HOW_TO_RECORD: &str = by_system(
    "Press the new keys. Delete removes the shortcut, Esc keeps the old one.",
    "Press the new keys. Backspace removes the shortcut, Esc keeps the old one.",
);

/// What a field shows.
struct Field {
    slot: ShortcutSlot,
    /// The combination of the draft, or the one that belongs to another action so far.
    shortcut: SharedString,
    is_listening: bool,
    owner: Option<ShortcutSlot>,
    /// Why the keys do nothing, or would do nothing.
    dead: Option<SharedString>,
}

/// What the words below a field are about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Answer {
    /// The keys belong to another action.
    Conflict,
    /// They cannot be used, and the field still listens.
    Refusal,
    /// They work, and are lost for other programs.
    Price,
}

/// What becomes of the pressed keys, while the focus stays on their field.
pub(in crate::ui) fn spoken_keys(desktop: &Desktop) -> News {
    let settings = &desktop.state.settings;

    if let Some(conflict) = &settings.conflict {
        return News::of(Tone::Caution, [used_for(conflict.owner).as_ref()]);
    }

    // Keys that were pressed just now and belong to somebody else.
    if settings.recording.is_none()
        && let Some(refusal) = settings
            .recorded
            .and_then(|slot| words::refused_shortcut(settings, slot))
    {
        return News::of(Tone::Caution, [refusal.as_ref()]);
    }

    let hint = words::safe(&settings.recording_hint);

    match (settings.recording.is_some(), hint.is_empty()) {
        (true, true) => News::of(Tone::Neutral, [HOW_TO_RECORD]),
        (true, false) => News::of(Tone::Caution, [hint.as_ref()]),
        (false, _) => News::of(Tone::Neutral, [hint.as_ref()]),
    }
}

/// The saved keys that do nothing. The page has it at the fields and at the buttons.
pub(in crate::ui) fn spoken_dead_shortcuts(desktop: &Desktop) -> News {
    let settings = &desktop.state.settings;
    let reasons = ShortcutSlot::ALL
        .into_iter()
        .filter_map(|slot| words::dead_shortcut(settings, desktop.config(), slot))
        .collect::<Vec<_>>();

    News::of(Tone::Neutral, reasons.iter().map(AsRef::as_ref))
}

impl SettingsPage {
    pub(super) fn shortcuts(
        &self,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if !form.now.abilities.hears_shortcuts {
            return self.commands(form, cx);
        }

        let mut group = setting_group("shortcuts-title", "Shortcuts");

        for slot in ShortcutSlot::ALL {
            group = group.child(self.shortcut(slot, form, window, cx));
        }

        group.child(
            div()
                .id("shortcut-state")
                .test_support()
                .pt(px(6.))
                .child(state_of_shortcuts(form, cx)),
        )
    }

    /// What to enter in the settings of a desktop that keeps all keys to itself.
    fn commands(&self, form: &Form, cx: &App) -> Div {
        let rows = form
            .now
            .commands
            .iter()
            .enumerate()
            .map(|(place, (slot, command))| {
                let setting = Setting::Shortcut(*slot);
                let row = SettingRow::new(setting.label(), self.command(*slot, command, cx))
                    .behind(form.scroller.watch(setting));

                if place == 0 { row.first() } else { row }
            });

        setting_group("shortcuts-title", "Shortcuts")
            .child(
                div()
                    .id("shortcut-state")
                    .test_support()
                    .pb(px(6.))
                    .child(hint(NO_KEYS, cx)),
            )
            .children(rows)
    }

    /// Its end says what it does, so a long path loses its middle.
    fn command(&self, slot: ShortcutSlot, command: &SharedString, cx: &App) -> Div {
        let t = cx.tk();
        let id = Setting::Shortcut(slot).id();
        let whole = command.clone();
        let copy = CopyButton {
            label: "Copy command",
            icon: Lucide::Copy,
            look: CopyLook::Icon,
            answers: &self.answers,
        };

        h_flex()
            .w(COMMAND)
            .h(rems(2.))
            .pl(px(10.))
            .pr(px(4.))
            .gap(px(6.))
            .rounded(radius::CONTROL)
            .border_1()
            .border_color(t.control)
            .bg(t.well)
            .child(
                div()
                    .id(motion_id("command", id))
                    .test_support()
                    .spoken(command.clone())
                    .flex_1()
                    .min_w_0()
                    .t_small()
                    .text_ellipsis_middle()
                    .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                    .child(command.clone()),
            )
            .child(
                copy.build(motion_id("copy-command", id), cx, move |desktop| {
                    desktop.copy_command(slot);
                }),
            )
    }

    fn shortcut(
        &self,
        slot: ShortcutSlot,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let settings = &form.now.settings;
        let is_recorded = settings.recorded == Some(slot);
        let conflict = settings.conflict.as_ref().filter(|_| is_recorded);
        let shortcut = conflict.map_or_else(
            || slot.get(&form.draft().shortcuts),
            |conflict| &conflict.shortcut,
        );
        // Only the saved keys were asked for. Those of the draft were tried when they were pressed.
        let dead = if form.is_changed(Setting::Shortcut(slot)) {
            words::refused_shortcut(settings, slot)
        } else {
            words::dead_shortcut(settings, &form.now.saved, slot)
        };
        let is_listening = settings.recording == Some(slot);
        let field = Field {
            slot,
            shortcut: if shortcut.trim().is_empty() {
                SharedString::default()
            } else {
                display_shortcut(shortcut).into()
            },
            is_listening,
            owner: conflict.map(|conflict| conflict.owner),
            dead: dead.filter(|_| !is_listening && conflict.is_none()),
        };
        let has_conflict = field.owner.is_some();
        let answer = answer_to_keys(
            &field,
            is_recorded.then_some(settings.recording_hint.as_str()),
            self.keys_of(slot),
            window,
            cx,
        );
        let row = form
            .row(Setting::Shortcut(slot), self.keys(&field, form, cx))
            .error(field.dead.clone())
            .when(slot == ShortcutSlot::ALL[0], SettingRow::first);

        shown_as_a_whole(v_flex())
            .relative()
            .w_full()
            .items_stretch()
            .children(form.scroller.watch(Setting::Shortcut(slot)))
            .when(has_conflict, |area| {
                // The keys stay as they were, like everywhere else where Esc is pressed.
                area.on_key_down(cx.listener(move |page, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        page.keys_of(slot).focus(window, cx);
                        keep(cx);
                        cx.stop_propagation();
                    }
                }))
            })
            .child(row)
            .children(answer)
    }

    /// The field with its keys. Pressing it listens for new ones.
    fn keys(&self, field: &Field, form: &Form, cx: &App) -> Div {
        let t = cx.tk();
        let slot = field.slot;
        let setting = Setting::Shortcut(slot);
        let edge = div().absolute().inset_0().rounded(radius::CONTROL);
        let edge = if field.owner.is_some() || field.dead.is_some() {
            edge.border_1().border_color(t.danger)
        } else if field.is_listening {
            edge.border_2().border_color(t.ink)
        } else {
            edge.border_1().border_color(t.control)
        };
        let can_clear = !field.is_listening && field.owner.is_none() && !field.shortcut.is_empty();
        let look = ButtonCustomVariant::new(cx)
            .foreground(t.ink)
            .hover(t.well)
            .active(t.wash);
        let wait = form.wait("You can change shortcuts");
        let is_busy = wait.is_some();
        let button = Button::new(setting.id())
            .track_focus(self.keys_of(slot))
            .accessibility_label(spoken(field))
            .disabled(is_busy)
            .when_some(wait, Button::tooltip)
            .child(h_flex().size_full().child(self.face(field, cx)))
            .on_click(move |_, _, cx| {
                shell::act(cx, |desktop| desktop.start_shortcut_recording(slot));
            })
            .when_some(field.dead.clone(), Button::described);
        let button = button
            .custom(look)
            .w_full()
            .h(rems(2.))
            .pl(px(5.))
            .pr(px(4.))
            .bg(t.well);
        let keys = self.keys_of(slot).clone();
        let clear = can_clear.then(|| {
            quiet_icon(
                motion_id("clear-shortcut", setting.id()),
                Lucide::X,
                format!("Remove the shortcut for {}", setting.label()),
            )
            .disabled(is_busy)
            .on_click(move |_, window, cx| {
                // This button goes with the keys, and the focus would go with it.
                keys.focus(window, cx);
                shell::act(cx, |desktop| desktop.remove_shortcut(slot));
            })
        });

        let field = div()
            .id(motion_id("field", setting.id()))
            .relative()
            .w(FIELD)
            .when(field.is_listening, |field| {
                // Whoever goes on with something else does not want to press keys any more.
                field.on_mouse_down_out(|_, _, cx| {
                    shell::act(cx, Desktop::finish_shortcut_recording);
                })
            })
            .child(button)
            // Above the button, whose own edge changes with the pointer.
            .child(edge)
            .children(clear.map(|clear| {
                div()
                    .absolute()
                    .right(px(4.))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(div().occlude().child(clear))
            }));

        div().child(field)
    }

    fn face(&self, field: &Field, cx: &App) -> AnyElement {
        let t = cx.tk();
        let words = |words: &'static str| div().t_body().text_color(t.ink_2).child(words);

        if field.is_listening {
            let held = held_keys(self.held);

            return if held.is_empty() {
                words("Press the keys\u{2026}")
                    .pl(px(5.))
                    .into_any_element()
            } else {
                h_flex()
                    .gap(px(8.))
                    .child(KeyCaps::new(held, CapSize::Small))
                    .child(words("\u{2026}"))
                    .into_any_element()
            };
        }

        if field.shortcut.is_empty() {
            return words("Add shortcut").pl(px(5.)).into_any_element();
        }

        KeyCaps::new(field.shortcut.clone(), CapSize::Small).into_any_element()
    }
}

/// What there is to say about the last keys, unfolded below the field.
///
/// Either they were refused, or they belong to another action, or they come with a price.
/// `hint` is what the controller says about them.
fn answer_to_keys(
    field: &Field,
    hint: Option<&str>,
    keys: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Option<impl IntoElement + use<>> {
    let setting = Setting::Shortcut(field.slot);
    let id = setting.id();
    let kind = if field.owner.is_some() {
        Answer::Conflict
    } else if field.is_listening {
        Answer::Refusal
    } else {
        Answer::Price
    };
    let words = match field.owner {
        Some(owner) => Some(used_for(owner)),
        None => hint.filter(|hint| !hint.is_empty()).map(words::safe),
    };
    let is_there = words.is_some();
    // Both stay until the area is closed.
    let words = lasting(motion_id("keys-words", id), words, window, cx);
    let last = window
        .use_keyed_state(motion_id("keys-answer", id), cx, |_, _| {
            Rc::new(Cell::new(kind))
        })
        .read(cx)
        .clone();

    if is_there {
        last.set(kind);
    }

    let kind = last.get();
    let answers = (kind == Answer::Conflict).then(|| ways_out(keys, cx));
    let words = explanation(&setting.label().into(), words, kind != Answer::Price, cx);

    unfold(id, is_there, window, cx, |_, _| {
        h_flex()
            .items_start()
            .justify_between()
            .gap(px(16.))
            // Their shadows would be cut off at the edges of the area that unfolds.
            .pt(px(1.))
            .pb(px(11.))
            .child(div().flex_1().min_w_0().pt(px(3.)).child(words))
            .children(answers)
    })
}

/// Both are gone after that, so the focus goes back to the field.
fn ways_out(keys: &FocusHandle, cx: &App) -> Div {
    let answer = |answer: fn(&mut App)| {
        let keys = keys.clone();

        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            keys.focus(window, cx);
            answer(cx);
        }
    };

    h_flex()
        .flex_none()
        .w(FIELD)
        .gap(px(6.))
        .child(
            plate("use-here-instead", "Use here instead", cx)
                .small()
                .flex_1()
                .on_click(answer(|cx| shell::act(cx, Desktop::take_shortcut_over))),
        )
        .child(
            quiet_icon("keep-shortcut", Lucide::X, "Leave both unchanged (Esc)")
                .on_click(answer(keep)),
        )
}

/// Every edit drops the offer to take keys over, also one that changes nothing.
fn keep(cx: &mut App) {
    edit(cx, |_| {});
}

fn state_of_shortcuts(form: &Form, cx: &App) -> AnyElement {
    let settings = &form.now.settings;
    let status = &settings.hotkeys;

    if settings.recording.is_some() {
        return hint(HOW_TO_RECORD, cx).into_any_element();
    }

    match status.tone {
        Tone::Caution | Tone::Failure => {
            let note = Note::new(
                "shortcut-status",
                status.tone,
                words::safe(&status.headline),
            )
            .detail(words::reason(&status.detail));

            if belongs_to_windows(settings) {
                note.action(to_windows_settings(cx)).into_any_element()
            } else {
                note.into_any_element()
            }
        }

        Tone::Neutral if !status.is_empty() => {
            hint("No shortcuts are active right now.", cx).into_any_element()
        }

        // Without its icon ShareR ends together with the window.
        Tone::Neutral | Tone::Working | Tone::Success
            if !form.draft().behavior.minimize_to_tray || !form.now.has_tray =>
        {
            hint(
                "Shortcuts work in every app while the window is open or minimized.",
                cx,
            )
            .into_any_element()
        }

        Tone::Neutral | Tone::Working | Tone::Success => hint(
            format!("Shortcuts work in every app while ShareR runs in the {TRAY}."),
            cx,
        )
        .into_any_element(),
    }
}

/// Whether the Print Screen key can be had back from Windows.
fn belongs_to_windows(settings: &SettingsState) -> bool {
    settings
        .dead_shortcuts
        .values()
        .any(|why| *why == DeadShortcut::TakenByWindows)
}

fn to_windows_settings(cx: &App) -> Button {
    plate("open-windows-settings", "Open Windows settings", cx)
        .small()
        .on_click(|_, _, cx| {
            shell::act(cx, |desktop| {
                desktop.open_system_settings(SystemSettings::PrintScreenKey);
            });
        })
}

fn used_for(owner: ShortcutSlot) -> SharedString {
    format!("Already used for {}", Setting::Shortcut(owner).label()).into()
}

/// What a screen reader says for the field.
fn spoken(field: &Field) -> SharedString {
    let name = Setting::Shortcut(field.slot).label();
    let state: SharedString = if field.is_listening {
        "Press the new shortcut".into()
    } else if field.shortcut.is_empty() {
        "Add shortcut".into()
    } else {
        field.shortcut.clone()
    };

    format!("{name}: {state}").into()
}

/// Modifiers in the order in which shortcuts are written.
fn held_keys(held: Modifiers) -> String {
    const NAMES: [(Modifiers, &str); 4] = [
        (Modifiers::CONTROL, "control"),
        (Modifiers::SHIFT, "shift"),
        (Modifiers::ALT, "alt"),
        (Modifiers::SUPER, "super"),
    ];

    let names = NAMES
        .iter()
        .filter(|(modifier, _)| held.contains(*modifier))
        .map(|(_, name)| *name)
        .collect::<Vec<_>>();

    if names.is_empty() {
        String::new()
    } else {
        display_shortcut(&names.join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_modifiers_are_written_like_a_shortcut() {
        assert_eq!(held_keys(Modifiers::empty()), "");
        assert_eq!(
            held_keys(Modifiers::ALT | Modifiers::CONTROL | Modifiers::SHIFT),
            by_system("Ctrl+Shift+Option", "Ctrl+Shift+Alt")
        );
    }
}
