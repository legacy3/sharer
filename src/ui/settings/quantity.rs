//! A length of time that is typed: a number, and the unit that it counts.
//!
//! The controller only knows seconds.
//! Nobody thinks of an hour and a half as 5400 seconds, so the unit can be chosen.
//! It stays as it is while somebody types.
//! A value that comes from somewhere else is shown in its largest whole unit.

use std::rc::Rc;

use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, ParentElement as _, Styled as _,
    Subscription, WeakEntity, Window,
    component::{
        h_flex,
        input::{InputEvent, InputState, MaskPattern, NumberInput},
    },
    px, rems,
};
use sharer::config::AppConfig;

use super::{
    SettingsPage,
    form::edit,
    inputs::{Inputs, Read, Write, name_number, set_text, typed_number},
};
use crate::ui::{
    changes::Setting,
    theme::Palette as _,
    widgets::picker::{Choices, Picker},
};

pub(super) const SECONDS: Unit = Unit::new(1, "second", "seconds");
pub(super) const MINUTES: Unit = Unit::new(60, "minute", "minutes");
pub(super) const HOURS: Unit = Unit::new(3_600, "hour", "hours");
pub(super) const DAYS: Unit = Unit::new(86_400, "day", "days");

/// A unit of time with its length in seconds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Unit {
    length: u32,
    one: &'static str,
    many: &'static str,
}

/// What the time means and where it belongs.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rule {
    pub setting: Setting,
    /// The longest time in seconds. It is a whole number of every unit.
    pub most: u32,
    /// From the shortest to the longest one.
    pub units: &'static [Unit],
    pub read: Read<u32>,
    pub write: Write<u32>,
    /// Finds this quantity again after something was typed or chosen.
    pub find: fn(&mut Inputs) -> &mut Quantity,
}

/// Both controls of one length of time.
#[derive(Debug)]
pub(super) struct Quantity {
    pub number: Entity<InputState>,
    rule: Rule,
    /// The place of the unit that is counted at the moment.
    place: usize,
    /// The names of the units say "1 hour" and "2 hours".
    is_one: bool,
    page: WeakEntity<SettingsPage>,
    _subscription: Subscription,
}

impl Unit {
    const fn new(length: u32, one: &'static str, many: &'static str) -> Self {
        Self { length, one, many }
    }

    const fn name(&self, is_one: bool) -> &'static str {
        if is_one { self.one } else { self.many }
    }
}

impl Quantity {
    pub(super) fn new(
        rule: Rule,
        draft: &AppConfig,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) -> Self {
        let value = (rule.read)(draft);
        let place = whole_unit(rule.units, value);
        let count = value / rule.units[place].length;
        let number = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(rule.setting.label())
                .mask_pattern(MaskPattern::Number {
                    separator: None,
                    fraction: Some(0),
                })
                .min(1.)
                .max(rule.most_of(place))
                .step(1.)
                .default_value(count.to_string())
        });

        Self {
            _subscription: cx.subscribe_in(&number, window, move |page, _, event, window, cx| {
                match event {
                    InputEvent::Change => {
                        let now = Rc::clone(&page.now);
                        let quantity = (rule.find)(&mut page.inputs);

                        quantity.store(cx);
                        quantity.name(&now.settings.draft, window, cx);
                    }

                    InputEvent::Blur => page.fill_numbers(window, cx),

                    InputEvent::Focus | InputEvent::PressEnter { .. } => {}
                }
            }),
            number,
            rule,
            place,
            is_one: count == 1,
            page: cx.weak_entity(),
        }
    }

    /// Both controls side by side. `words` is what a screen reader says for the number.
    pub(super) fn controls(&self, words: &str, cx: &App) -> Div {
        let setting = self.rule.setting;
        let number = NumberInput::new(&self.number)
            .accessibility_label(words.to_owned())
            .bg(cx.tk().well);
        // The input of the kit grows and shrinks, whatever width it is given.
        let number = h_flex().flex_none().w(rems(7.5)).child(number);
        let names = self.rule.units.iter().map(|unit| unit.name(self.is_one));
        let choices = Choices {
            id: format!("unit-{}", setting.id()).into(),
            name: format!("Unit of: {}", setting.label()).into(),
            width: rems(6.75),
            options: names.collect(),
            chosen: Some(self.place),
        };
        let (page, find) = (self.page.clone(), self.rule.find);
        let choose = move |place, window: &mut Window, cx: &mut App| {
            _ = page.update(cx, |page, cx| {
                let quantity = find(&mut page.inputs);

                quantity.place = place;
                quantity.store(cx);
                // The same time in another unit is no change that anybody reports.
                cx.defer_in(window, SettingsPage::fill_numbers);
            });
        };

        h_flex()
            .gap(px(6.))
            .child(number)
            .child(Picker::new(choices, choose))
    }

    /// Show the value of the draft. What is being typed stays, unless the draft is another one.
    pub(super) fn fill(
        &mut self,
        draft: &AppConfig,
        was_replaced: bool,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) {
        let value = (self.rule.read)(draft);
        let is_typed = self.number.focus_handle(cx).is_focused(window);

        // Zero means that there is no such time. The number waits for the next one.
        if value == 0 {
            return;
        }

        if was_replaced || !value.is_multiple_of(self.rule.units[self.place].length) {
            self.place = whole_unit(self.rule.units, value);
        }

        let count = value / self.rule.units[self.place].length;

        if was_replaced || !is_typed {
            set_text(&self.number, &count.to_string(), window, cx);
        }

        self.name(draft, window, cx);
        self.is_one = count == 1;

        let most = Some(self.rule.most_of(self.place));

        self.number
            .update(cx, |number, cx| number.set_max(most, window, cx));
    }

    fn name(&self, draft: &AppConfig, window: &mut Window, cx: &mut Context<SettingsPage>) {
        let count = (self.rule.read)(draft) / self.rule.units[self.place].length;

        name_number(&self.number, self.rule.setting, count, window, cx);
    }

    /// Write what was typed into the draft. Nothing is stored while the field is empty.
    fn store(&self, cx: &mut Context<SettingsPage>) {
        let Some(count) = typed_number(&self.number.read(cx).value()) else {
            return;
        };
        let value = self.rule.seconds(count, self.place);
        let write = self.rule.write;

        edit(cx, |draft| write(draft, value));
    }
}

impl Rule {
    /// The largest number that can be entered in a unit.
    fn most_of(&self, place: usize) -> f64 {
        f64::from(self.most / self.units[place].length)
    }

    /// What a number means, within the limits.
    fn seconds(&self, count: u32, place: usize) -> u32 {
        count
            .max(1)
            .saturating_mul(self.units[place].length)
            .min(self.most)
    }
}

/// The longest unit of which a time is a whole number.
fn whole_unit(units: &[Unit], value: u32) -> usize {
    units
        .iter()
        .rposition(|unit| value > 0 && value.is_multiple_of(unit.length))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[Unit] = &[SECONDS, MINUTES, HOURS, DAYS];

    #[test]
    fn a_time_is_shown_in_its_largest_whole_unit() {
        let shown = |value| ALL[whole_unit(ALL, value)];

        assert_eq!(shown(5_000), SECONDS);
        assert_eq!(shown(5_400), MINUTES);
        assert_eq!(shown(7_200), HOURS);
        assert_eq!(shown(604_800), DAYS);
        assert_eq!(shown(0), SECONDS);
    }

    #[test]
    fn a_typed_time_stays_within_its_limits() {
        let rule = Rule {
            setting: Setting::LongestRecording,
            most: 3_600,
            units: ALL,
            read: |config| config.recording_max_seconds,
            write: |config, value| config.recording_max_seconds = value,
            find: |inputs| &mut inputs.longest_recording,
        };

        assert_eq!(rule.seconds(90, 0), 90);
        assert_eq!(rule.seconds(5, 1), 300);
        assert_eq!(rule.seconds(90, 1), 3_600);
        assert_eq!(rule.seconds(u32::MAX, 3), 3_600);
        assert_eq!(rule.seconds(0, 1), 60, "no time at all cannot be recorded");
    }
}
