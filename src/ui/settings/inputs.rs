//! The controls that keep text or a selection of their own.
//!
//! The controller owns the values.
//! A control reports what the user did, and takes over what changed for any other reason.

use std::ops::RangeInclusive;

use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, SharedString, Subscription, Window,
    component::input::{InputEvent, InputState, MaskPattern},
};
use sharer::config::{AppConfig, CaptureNameMode};

use super::{
    SettingsPage,
    form::{Snapshot, edit},
    quantity::{DAYS, HOURS, MINUTES, Quantity, Rule, SECONDS},
};
use crate::ui::changes::Setting;

const FRAME_RATES: RangeInclusive<u32> = 1..=60;

const LONGEST_RECORDING: Rule = Rule {
    setting: Setting::LongestRecording,
    most: 3_600,
    units: &[SECONDS, MINUTES],
    read: |config| config.recording_max_seconds,
    write: |config, value| config.recording_max_seconds = value,
    find: |inputs| &mut inputs.longest_recording,
};
const LIFETIME: Rule = Rule {
    setting: Setting::Lifetime,
    most: 7 * 86_400,
    units: &[SECONDS, MINUTES, HOURS, DAYS],
    read: |config| config.lifetime_seconds,
    write: |config, value| config.lifetime_seconds = value,
    find: |inputs| &mut inputs.lifetime,
};

pub(super) type Read<T> = fn(&AppConfig) -> T;
pub(super) type Write<T> = fn(&mut AppConfig, T);

/// Everything that is typed, except for the hosts.
#[derive(Debug)]
pub(super) struct Inputs {
    pub folder: TextInput,
    pub custom_name: TextInput,
    pub frame_rate: NumberField,
    /// "Custom" was chosen, so the exact number is shown even for a common one.
    pub has_own_rate: bool,
    pub longest_recording: Quantity,
    pub lifetime: Quantity,
    /// The same for the time that the own server is asked for.
    pub has_own_lifetime: bool,
    /// The draft that the controls were filled from, see `SettingsState::revision`.
    revision: u64,
}

/// A value that is stored the way it is typed.
#[derive(Debug)]
pub(super) struct TextInput {
    pub state: Entity<InputState>,
    /// Point out what is wrong. An untouched field is no mistake yet.
    pub is_checked: bool,
    read: fn(&AppConfig) -> &String,
    _subscription: Subscription,
}

/// A whole number within limits.
#[derive(Debug)]
pub(super) struct NumberField {
    pub state: Entity<InputState>,
    setting: Setting,
    read: Read<u32>,
    _subscription: Subscription,
}

/// Where a text belongs.
struct Text {
    placeholder: &'static str,
    read: fn(&AppConfig) -> &String,
    write: Write<String>,
}

/// What a number means and where it belongs.
struct Number {
    setting: Setting,
    range: RangeInclusive<u32>,
    read: Read<u32>,
    write: Write<u32>,
}

impl Inputs {
    /// Fill every control from the draft.
    pub(super) fn new(now: &Snapshot, window: &mut Window, cx: &mut Context<SettingsPage>) -> Self {
        let draft = &now.settings.draft;

        Self {
            folder: TextInput::new(
                &Text {
                    placeholder: "Choose a folder",
                    read: |config| &config.capture_directory,
                    write: |config, value| config.capture_directory = value,
                },
                draft,
                window,
                cx,
            ),
            custom_name: TextInput::new(
                &Text {
                    placeholder: "project-screenshot",
                    read: |config| &config.capture_naming.custom_name,
                    write: |config, value| config.capture_naming.custom_name = value,
                },
                draft,
                window,
                cx,
            ),
            frame_rate: NumberField::new(
                Number {
                    setting: Setting::FrameRate,
                    range: FRAME_RATES,
                    read: |config| config.recording_fps,
                    write: |config, value| config.recording_fps = value,
                },
                draft,
                window,
                cx,
            ),
            has_own_rate: false,
            longest_recording: Quantity::new(LONGEST_RECORDING, draft, window, cx),
            lifetime: Quantity::new(LIFETIME, draft, window, cx),
            has_own_lifetime: false,
            revision: now.settings.revision,
        }
    }

    /// Point out from now on what is wrong with a text.
    pub(super) fn check(&mut self, state: &Entity<InputState>) {
        for input in [&mut self.folder, &mut self.custom_name] {
            input.is_checked |= input.state == *state;
        }
    }

    /// Take over what the controller changed: a chosen folder, or a discarded draft.
    pub(super) fn follow(
        &mut self,
        now: &Snapshot,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) {
        let draft = &now.settings.draft;
        let was_replaced = now.settings.revision != self.revision;

        self.revision = now.settings.revision;
        self.has_own_rate &= !was_replaced;
        self.has_own_lifetime &= !was_replaced;

        for input in [&mut self.folder, &mut self.custom_name] {
            input.is_checked &= !was_replaced;

            // The draft hears of a composed text only when the input method is done.
            if was_replaced || !input.state.read(cx).is_composing() {
                set_text(&input.state, (input.read)(draft), window, cx);
            }
        }

        self.custom_name.is_checked &= draft.capture_naming.mode == CaptureNameMode::Custom;

        let rate = &self.frame_rate;
        let is_typed = rate.state.focus_handle(cx).is_focused(window);

        // A number that is being typed can be out of range for a moment.
        if was_replaced || !is_typed {
            set_text(&rate.state, &(rate.read)(draft).to_string(), window, cx);
        }

        name_number(&rate.state, rate.setting, (rate.read)(draft), window, cx);

        for quantity in [&mut self.longest_recording, &mut self.lifetime] {
            quantity.fill(draft, was_replaced, window, cx);
        }
    }
}

impl TextInput {
    fn new(
        text: &Text,
        draft: &AppConfig,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) -> Self {
        let Text {
            placeholder,
            read,
            write,
        } = *text;
        let value = read(draft).clone();
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value)
        });

        Self {
            _subscription: cx.subscribe(&state, move |page, state, event, cx| match event {
                InputEvent::Change => {
                    let value = state.read(cx).value().to_string();

                    edit(cx, |draft| write(draft, value));
                }

                InputEvent::Blur => {
                    page.inputs.check(&state);
                    cx.notify();
                }

                InputEvent::Focus | InputEvent::PressEnter { .. } => {}
            }),
            state,
            is_checked: false,
            read,
        }
    }
}

impl NumberField {
    fn new(
        number: Number,
        draft: &AppConfig,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) -> Self {
        let Number {
            setting,
            range,
            read,
            write,
        } = number;
        let value = read(draft).to_string();
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(setting.label())
                .mask_pattern(MaskPattern::Number {
                    separator: None,
                    fraction: Some(0),
                })
                .min(f64::from(*range.start()))
                .max(f64::from(*range.end()))
                .step(1.)
                .default_value(value)
        });

        Self {
            _subscription: cx.subscribe_in(
                &state,
                window,
                move |page, state, event, window, cx| {
                    match event {
                        InputEvent::Change => {
                            // Nothing is stored while the field is empty.
                            if let Some(value) = within(&range, &state.read(cx).value()) {
                                edit(cx, |draft| write(draft, value));
                            }

                            let value = read(&page.now.settings.draft);

                            name_number(state, setting, value, window, cx);
                        }

                        InputEvent::Blur => page.fill_numbers(window, cx),

                        InputEvent::Focus | InputEvent::PressEnter { .. } => {}
                    }
                },
            ),
            state,
            setting,
            read,
        }
    }
}

/// The number that is meant by what was typed so far, brought into its limits.
fn within(range: &RangeInclusive<u32>, typed: &str) -> Option<u32> {
    typed_number(typed).map(|number| number.clamp(*range.start(), *range.end()))
}

/// A whole number, or nothing while there is none.
pub(super) fn typed_number(typed: &str) -> Option<u32> {
    let digits = typed.trim();

    if digits.is_empty() || !digits.chars().all(|digit| digit.is_ascii_digit()) {
        return None;
    }

    // More digits than fit are more than any limit as well.
    Some(digits.parse().unwrap_or(u32::MAX))
}

pub(super) fn set_text(
    state: &Entity<InputState>,
    value: &str,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) {
    // Setting the same value again would move the cursor to the end.
    if state.read(cx).value() != value {
        let value = value.to_owned();

        state.update(cx, |state, cx| state.set_value(value, window, cx));
    }
}

/// The kit names the inner entry of a number only by its placeholder.
///
/// An empty field shows the number that comes back when it is left.
/// The name follows behind the edge of so small a field, where only a screen reader finds it.
pub(super) fn name_number(
    state: &Entity<InputState>,
    setting: Setting,
    value: u32,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) {
    /// About as wide as the empty space on both sides of a number.
    const BEFORE: &str = "\u{2002}\u{2002}";
    /// Wider than the field.
    const EDGE: &str = "\u{2003}\u{2003}\u{2003}\u{2003}\u{2003}\u{2003}";

    let label = setting.label();
    let words = if state.read(cx).value().is_empty() {
        format!("{BEFORE}{value}{EDGE}{label}").into()
    } else {
        SharedString::from(label)
    };

    if *state.read(cx).presentation().placeholder() != words {
        state.update(cx, |state, cx| state.set_placeholder(words, window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_number_never_leaves_its_limits() {
        assert_eq!(within(&FRAME_RATES, "24"), Some(24));
        assert_eq!(within(&FRAME_RATES, "0"), Some(1));
        assert_eq!(within(&FRAME_RATES, "240"), Some(60));
        assert_eq!(within(&FRAME_RATES, "99999999999"), Some(60));
        assert_eq!(within(&FRAME_RATES, ""), None);
        assert_eq!(within(&FRAME_RATES, "-"), None);
    }
}
