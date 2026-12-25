//! How long something is still on the screen after `ShareR` has taken it away.

use std::time::{Duration, Instant};

/// How long the compositor gets to take a window off the screen.
///
/// It is also long enough for the menu of the tray to close.
pub(super) const CAPTURE_HIDE_DELAY: Duration = Duration::from_millis(100);
/// How long a compositor may still draw a window that was closed.
///
/// On Wayland, a window cannot say that it wants no animation. The one of GNOME takes 150 ms.
pub(super) const CLOSE_ANIMATION: Duration = Duration::from_millis(250);

/// What has left the screen may still be in a picture until then.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Afterglow(Option<Instant>);

impl Afterglow {
    /// Something of `ShareR` goes away now, and may be seen for this long.
    pub(super) fn extend(&mut self, now: Instant, duration: Duration) {
        self.0 = self.0.max(now.checked_add(duration));
    }

    /// How long a picture has to wait. Nothing at all while nothing was there.
    pub(super) fn rest(self, now: Instant) -> Duration {
        self.0
            .map_or(Duration::ZERO, |end| end.saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_on_the_screen_delays_a_picture() {
        let start = Instant::now();
        let mut afterglow = Afterglow::default();

        assert_eq!(afterglow.rest(start), Duration::ZERO);

        afterglow.extend(start, CAPTURE_HIDE_DELAY);
        assert_eq!(afterglow.rest(start), CAPTURE_HIDE_DELAY);
        assert_eq!(
            afterglow.rest(start + Duration::from_millis(60)),
            Duration::from_millis(40)
        );
        assert_eq!(
            afterglow.rest(start + Duration::from_secs(1)),
            Duration::ZERO
        );
    }

    #[test]
    fn a_picture_waits_for_what_can_be_seen_longest() {
        let start = Instant::now();
        let later = start + Duration::from_millis(50);
        let mut afterglow = Afterglow::default();

        // The menu of the tray closes after the window, but it is gone before that.
        afterglow.extend(start, CLOSE_ANIMATION);
        afterglow.extend(later, CAPTURE_HIDE_DELAY);
        assert_eq!(afterglow.rest(start), CLOSE_ANIMATION);

        afterglow.extend(later, CLOSE_ANIMATION);
        assert_eq!(afterglow.rest(later), CLOSE_ANIMATION);
    }
}
