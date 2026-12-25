//! How long uploads shall live, where the user decides it.
//!
//! Both are offered as segments and used by the settings and the setup.

use gpui_kit::SharedString;
use sharer::upload::LitterboxRetention;

use super::HostDraft;
use crate::{
    app::shell,
    ui::{
        changes::Setting,
        lifetime::time_in_words,
        widgets::segments::{Segments, segments},
    },
};

const LITTERBOX: [(LitterboxRetention, &str); 4] = [
    (LitterboxRetention::OneHour, "1 hour"),
    (LitterboxRetention::TwelveHours, "12 hours"),
    (LitterboxRetention::TwentyFourHours, "1 day"),
    (LitterboxRetention::SeventyTwoHours, "3 days"),
];

/// Seconds that the own server can be asked for. Zero asks for nothing.
pub(crate) const LIFETIMES: [(u32, &str); 4] = [
    (0, "Never"),
    (3_600, "1 hour"),
    (86_400, "1 day"),
    (604_800, "1 week"),
];

/// When Litterbox deletes a file.
pub(crate) fn litterbox_time(
    id: &'static str,
    chosen: LitterboxRetention,
    draft: HostDraft,
) -> Segments {
    let selected = LITTERBOX.iter().position(|(time, _)| *time == chosen);

    segments(
        id,
        Setting::LitterboxTime.label(),
        LITTERBOX.map(|(_, words)| words),
        selected,
        move |index, _, cx| {
            if let Some((time, _)) = LITTERBOX.get(index) {
                shell::act(cx, |desktop| draft.store_litterbox(*time, desktop));
            }
        },
    )
}

/// What the own server is asked for with every upload.
///
/// A time from the configuration file that is not offered stays visible as one more option.
/// The settings can take any time instead, see `src/ui/settings/presets.rs`.
pub(crate) fn server_lifetime(id: &'static str, chosen: u32, draft: HostDraft) -> Segments {
    let times = lifetimes(chosen);
    let selected = times.iter().position(|(seconds, _)| *seconds == chosen);
    let words = times.iter().map(|(_, words)| words.clone());

    segments(
        id,
        Setting::Lifetime.label(),
        words.collect::<Vec<_>>(),
        selected,
        move |index, _, cx| {
            if let Some((seconds, _)) = times.get(index) {
                shell::act(cx, |desktop| draft.store_lifetime(*seconds, desktop));
            }
        },
    )
}

fn lifetimes(chosen: u32) -> Vec<(u32, SharedString)> {
    let mut times = LIFETIMES
        .map(|(seconds, words)| (seconds, words.into()))
        .to_vec();

    if !times.iter().any(|(seconds, _)| *seconds == chosen) {
        times.push((chosen, time_in_words(chosen).into()));
        times.sort_unstable();
    }

    times
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lifetime_of_the_file_that_is_not_offered_is_kept() {
        let words = |chosen| lifetimes(chosen).into_iter().map(|(_, words)| words);

        assert!(words(3_600).eq(["Never", "1 hour", "1 day", "1 week"]));
        assert!(words(7_200).eq(["Never", "1 hour", "2 hours", "1 day", "1 week"]));
    }

    #[test]
    fn offered_lifetimes_say_what_they_are() {
        for (seconds, words) in &LIFETIMES[1..] {
            assert_eq!(time_in_words(*seconds), *words);
        }
    }

    #[test]
    fn every_time_of_litterbox_can_be_chosen() {
        for (time, words) in LITTERBOX {
            assert_eq!(time_in_words(time.seconds()), words);
        }
    }
}
