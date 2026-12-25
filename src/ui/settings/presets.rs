//! Common values side by side, and "Custom" for everything in between.
//!
//! The segments are always the same ones, so nothing moves while an exact value is typed.
//! "Custom" unfolds a field for it below.

use gpui_kit::{App, Window};

use crate::ui::{
    changes::Setting,
    widgets::segments::{Segments, segments},
};

/// `chosen` is nothing while another value applies, or is about to be typed.
pub(super) fn presets<const N: usize>(
    setting: Setting,
    options: [(u32, &'static str); N],
    chosen: Option<u32>,
    choose: impl Fn(Option<u32>, &mut Window, &mut App) + 'static,
) -> Segments {
    let place = chosen
        .and_then(|chosen| options.iter().position(|(value, _)| *value == chosen))
        .unwrap_or(N);
    let words = options.iter().map(|(_, words)| *words).chain(["Custom"]);

    segments(
        setting.id(),
        setting.label(),
        words,
        Some(place),
        move |index, window, cx| {
            choose(options.get(index).map(|(value, _)| *value), window, cx);
        },
    )
}

/// The value if it is one of the options. The user can also have asked for an own one.
pub(super) fn common<const N: usize>(
    options: [(u32, &'static str); N],
    value: u32,
    has_own: bool,
) -> Option<u32> {
    let is_common = options.iter().any(|(option, _)| *option == value);

    (is_common && !has_own).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_common_value_can_be_an_own_one_too() {
        const RATES: [(u32, &str); 2] = [(30, "30 fps"), (60, "60 fps")];

        assert_eq!(common(RATES, 30, false), Some(30));
        assert_eq!(common(RATES, 30, true), None);
        assert_eq!(common(RATES, 47, false), None);
    }
}
