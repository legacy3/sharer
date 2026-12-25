//! Larger text and stronger contrast, for everybody who has asked the system for them.
//!
//! Call [`follow_system`] before something appears that somebody has not seen for a while.
//! Windows and macOS do not say when these wishes change, and `ShareR` runs for days.

use gpui_kit::{App, Global, component::ThemeMode};

use super::{motion, theme};
use crate::app::native;

/// Text grows up to this factor. Beyond it, a page has no room for its controls any more.
const LARGEST: f32 = 1.5;

/// What the system was asked for by its user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Legibility {
    /// Factor for the size of every text.
    pub text: f32,
    pub is_high_contrast: bool,
    /// A contrast theme is light or dark, whatever the mode for apps is.
    pub contrast_mode: Option<ThemeMode>,
}

impl Legibility {
    /// What was found the last time.
    pub(super) fn now(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// The factor for text that every page has room for.
    pub(super) fn text_scale(self) -> f32 {
        if self.text.is_finite() {
            self.text.clamp(1., LARGEST)
        } else {
            1.
        }
    }
}

impl Default for Legibility {
    fn default() -> Self {
        Self {
            text: 1.,
            is_high_contrast: false,
            contrast_mode: None,
        }
    }
}

impl Global for Legibility {}

/// Take over what the system asks for now, also whether things may move.
pub(crate) fn follow_system(cx: &mut App) {
    motion::follow_system(cx);
    take_over(native::legibility(cx), cx);
}

/// Draw everything again if this is something new.
pub(super) fn take_over(now: Legibility, cx: &mut App) {
    if now != Legibility::now(cx) {
        cx.set_global(now);
        theme::repaint(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_grows_only_as_far_as_there_is_room() {
        let scale = |text| {
            Legibility {
                text,
                ..Legibility::default()
            }
            .text_scale()
        };

        for (wanted, given) in [
            (0.8, 1.),
            (1., 1.),
            (1.25, 1.25),
            (2.25, LARGEST),
            (f32::NAN, 1.),
        ] {
            assert!((scale(wanted) - given).abs() < f32::EPSILON, "{wanted}");
        }
    }
}
