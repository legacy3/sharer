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

/// A slip can only ask `KWin` for no animation. The default of picom takes 340 ms.
pub(super) const SLIP_FADE: Fade = Fade {
    usual: CLOSE_ANIMATION,
    on_x11: Duration::from_millis(400),
};
/// The menu of the tray belongs to the desktop. `KWin` can be seen fading it for 480 ms.
pub(super) const MENU_FADE: Fade = Fade {
    usual: CAPTURE_HIDE_DELAY,
    on_x11: Duration::from_millis(500),
};

/// How long something may be seen that nobody can take off the screen at once.
#[derive(Clone, Copy, Debug)]
pub(super) struct Fade {
    pub usual: Duration,
    pub on_x11: Duration,
}

/// What has left the screen may still be in a picture until the `end`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Afterglow {
    end: Option<Instant>,
    is_on_x11: bool,
}

impl Afterglow {
    pub(super) fn under(compositor: &str) -> Self {
        Self {
            end: None,
            is_on_x11: compositor == "X11",
        }
    }

    /// Something of `ShareR` goes away now, and may be seen for this long.
    pub(super) fn extend(&mut self, now: Instant, duration: Duration) {
        self.end = self.end.max(now.checked_add(duration));
    }

    pub(super) fn extend_by(&mut self, now: Instant, fade: Fade) {
        self.extend(
            now,
            if self.is_on_x11 {
                fade.on_x11
            } else {
                fade.usual
            },
        );
    }

    /// How long a picture has to wait. Nothing at all while nothing was there.
    pub(super) fn rest(self, now: Instant) -> Duration {
        self.end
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

    #[test]
    fn only_x11_gives_a_slip_and_a_menu_time_to_fade() {
        let start = Instant::now();
        let later = start + Duration::from_millis(50);

        for (compositor, slip, menu) in [
            ("Wayland", CLOSE_ANIMATION, CAPTURE_HIDE_DELAY),
            ("X11", SLIP_FADE.on_x11, MENU_FADE.on_x11),
        ] {
            let mut afterglow = Afterglow::under(compositor);

            assert_eq!(afterglow.rest(start), Duration::ZERO);
            afterglow.extend_by(start, MENU_FADE);
            assert_eq!(afterglow.rest(start), menu, "{compositor}");
            afterglow.extend_by(later, SLIP_FADE);
            // The window goes away as well, but it does not fade.
            afterglow.extend(later, CAPTURE_HIDE_DELAY);
            assert_eq!(
                afterglow.rest(later),
                slip.max(menu.saturating_sub(later - start)),
                "{compositor}"
            );
        }
    }
}
