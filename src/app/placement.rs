//! Where the main window was when it went away, so that it comes back there.

use gpui_kit::{App, Bounds, Pixels, Point, Size, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};
use sharer::storage::Storage as _;

use super::desktop::Desktop;

/// The place is stored beside the settings. It is no setting: nobody saves or discards it.
const KEY: &str = "window";

/// How the main window last was.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Placement {
    /// A name of the display that stays the same when `ShareR` starts again.
    pub display: String,
    pub is_maximized: bool,
    /// Its place while it is not maximized, if that is known.
    place: Option<Area>,
    /// How much larger a window becomes than it was asked for, if known.
    ///
    /// Some Wayland compositors add its shadow to the size, and others take it from the size.
    #[serde(default)]
    excess: Option<f32>,
}

/// A rectangle in the coordinates of its display.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Area {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl Area {
    fn new(bounds: Bounds<Pixels>) -> Self {
        Self {
            left: bounds.left().into(),
            top: bounds.top().into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        }
    }

    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.left), px(self.top)),
            size(px(self.width), px(self.height)),
        )
    }
}

impl Placement {
    /// How a window is now. Off the screen some systems do not know where it is.
    ///
    /// `asked` is the size that a new window should have, as long as nobody has changed it.
    /// `corner` is where X11 says that the window begins. Nobody else has to be asked.
    pub(super) fn of(
        window: &Window,
        asked: Option<Size<Pixels>>,
        corner: Option<Point<Pixels>>,
        cx: &App,
    ) -> Option<Self> {
        let display = window.display(cx)?.uuid().ok()?;
        let stored = window.window_bounds();
        let mut placement = Self::new(display.to_string(), stored, window.bounds());

        if window.is_fullscreen() {
            // X11 takes the whole display for its place, and Wayland does not know the shadow.
            placement.place = None;
        } else if let Some(corner) = corner {
            placement.excess = Some(0.);

            if let Some(place) = &mut placement.place {
                place.left = corner.x.into();
                place.top = corner.y.into();
            }
        } else if !placement.is_maximized {
            let inside = window.inner_window_bounds().get_bounds().size;

            placement.excess = excess(asked, stored.get_bounds().size, inside);
        }

        Some(placement)
    }

    fn new(display: String, stored: WindowBounds, visible: Bounds<Pixels>) -> Self {
        let is_maximized = matches!(stored, WindowBounds::Maximized(_));
        let bounds = stored.get_bounds();
        // X11 only tells how large a maximized window is, and not how large it was.
        let is_known = !is_maximized || bounds != visible;

        Self {
            display,
            is_maximized,
            place: is_known.then(|| Area::new(bounds)),
            excess: None,
        }
    }

    /// The same place in what its display has room for today.
    ///
    /// The display may have become smaller, or the text larger.
    /// Without a room there is no limit, and the place of the corner means nothing.
    pub(crate) fn within(
        &self,
        room: Option<Bounds<Pixels>>,
        least: Size<Pixels>,
    ) -> Option<Bounds<Pixels>> {
        let place = self.place?;
        let excess = self.excess.unwrap_or_default();
        let extent = size(px(place.width - excess), px(place.height - excess));
        let Some(room) = room else {
            return Some(Bounds::new(Point::default(), extent.max(&least)));
        };
        let origin = point(px(place.left), px(place.top));
        let extent = extent.min(&room.size).max(&least);
        let furthest = room.bottom_right() - point(extent.width, extent.height);

        Some(Bounds::new(origin.min(&furthest).max(&room.origin), extent))
    }

    /// Take what is not known now from an earlier placement.
    pub(super) fn completed_by(mut self, earlier: Option<&Self>) -> Self {
        if let Some(earlier) = earlier {
            self.place = self.place.or(earlier.place);
            self.excess = self.excess.or(earlier.excess);
        }

        self
    }

    /// Whether nothing makes the window larger than its user has made it.
    pub(super) const fn is_resting(&self) -> bool {
        !self.is_maximized && self.place.is_some()
    }

    /// Where the window is while nothing makes it larger, if that is known.
    pub(super) fn smaller_place(&self) -> Option<Bounds<Pixels>> {
        self.place.map(Area::bounds)
    }
}

/// How much larger a window has become than it was asked for.
///
/// `None` if neither the window nor its content has that size, because the user has changed it.
/// After that nobody can tell any more.
fn excess(asked: Option<Size<Pixels>>, whole: Size<Pixels>, content: Size<Pixels>) -> Option<f32> {
    let is_asked = |size: Size<Pixels>| {
        asked.is_some_and(|asked| {
            (size.width - asked.width).abs() < px(1.) && (size.height - asked.height).abs() < px(1.)
        })
    };

    if whole == content || is_asked(whole) {
        Some(0.)
    } else {
        is_asked(content).then(|| (whole.width - content.width).into())
    }
}

impl Desktop {
    /// The last place of the main window, also from an earlier run.
    pub(super) fn placement(&self) -> Option<Placement> {
        let stored = self.storage.read(KEY).ok().flatten()?;

        serde_json::from_slice(&stored).ok()
    }

    /// Keep the place of the main window for the next time it opens.
    ///
    /// Nobody is told if that fails. The window then opens where it did before.
    pub(super) fn remember_placement(&self, placement: Placement) {
        let last = self.placement();
        let placement = placement.completed_by(last.as_ref());

        if last.as_ref() == Some(&placement) {
            return;
        }

        if let Ok(stored) = serde_json::to_vec(&placement) {
            let _ = self.storage.write(KEY, &stored);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::support::Fixture;

    const LEAST: Size<Pixels> = size(px(640.), px(460.));

    fn rectangle(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(left), px(top)), size(px(width), px(height)))
    }

    fn windowed(bounds: Bounds<Pixels>) -> Placement {
        Placement::new("left".to_owned(), WindowBounds::Windowed(bounds), bounds)
    }

    fn maximized(smaller: Bounds<Pixels>) -> Placement {
        Placement::new(
            "left".to_owned(),
            WindowBounds::Maximized(smaller),
            rectangle(0., 0., 1920., 1040.),
        )
    }

    #[test]
    fn a_window_comes_back_where_it_was() {
        let bounds = rectangle(-1800., 90., 1200., 800.);
        let room = rectangle(-1920., 0., 1920., 1040.);

        assert_eq!(windowed(bounds).within(Some(room), LEAST), Some(bounds));
    }

    #[test]
    fn a_window_is_moved_and_cut_to_the_room_there_is() {
        let room = rectangle(0., 0., 1280., 680.);

        for (was, is) in [
            // Half of it was beyond the edge, or the display had more pixels.
            ((900., 300., 1000., 600.), (280., 80., 1000., 600.)),
            ((-700., -40., 800., 600.), (0., 0., 800., 600.)),
            ((100., 100., 2000., 1200.), (0., 0., 1280., 680.)),
            // A smaller one than ShareR can be used in.
            ((50., 60., 300., 200.), (50., 60., 640., 460.)),
        ] {
            let was = rectangle(was.0, was.1, was.2, was.3);
            let is = rectangle(is.0, is.1, is.2, is.3);

            assert_eq!(windowed(was).within(Some(room), LEAST), Some(is));
        }
    }

    #[test]
    fn a_compositor_limits_windows_on_its_own() {
        let small = windowed(rectangle(20., 20., 300., 200.));
        let large = rectangle(0., 0., 4000., 3000.);

        assert_eq!(windowed(large).within(None, LEAST), Some(large));
        assert_eq!(
            small.within(None, LEAST),
            Some(rectangle(0., 0., 640., 460.))
        );
    }

    #[test]
    fn a_window_stays_reachable_on_a_display_that_is_too_small() {
        let bounds = windowed(rectangle(300., 200., 1000., 680.))
            .within(Some(rectangle(0., 30., 600., 400.)), LEAST);

        assert_eq!(bounds, Some(rectangle(0., 30., 640., 460.)));
    }

    #[test]
    fn a_maximized_window_keeps_its_smaller_place() {
        let fixture = Fixture::new();
        let room = rectangle(0., 0., 1920., 1040.);
        let smaller = rectangle(200., 100., 1000., 680.);
        let place = |fixture: &Fixture| {
            let placement = fixture.desktop.placement().unwrap();

            assert!(placement.is_maximized);
            placement.within(Some(room), LEAST)
        };

        // Nobody has seen it smaller, and X11 does not tell.
        fixture.desktop.remember_placement(maximized(room));

        assert_eq!(place(&fixture), None);

        fixture.desktop.remember_placement(maximized(smaller));

        assert_eq!(place(&fixture), Some(smaller));

        fixture.desktop.remember_placement(maximized(room));

        assert_eq!(place(&fixture), Some(smaller));
    }

    #[test]
    fn a_window_keeps_its_size_whatever_the_compositor_does_with_the_shadow() {
        const SHADOW: f32 = 40.;

        for is_added in [false, true] {
            let fixture = Fixture::new();
            let square = |length: f32| size(px(length), px(length));
            // Close a window that was opened with one size and has another one now.
            let close = |asked: f32, whole: f32| {
                let mut placement = windowed(Bounds::new(Point::default(), square(whole)));

                placement.excess =
                    excess(Some(square(asked)), square(whole), square(whole - SHADOW));
                fixture.desktop.remember_placement(placement);

                let place = fixture.desktop.placement().unwrap();

                f32::from(place.within(None, square(1.)).unwrap().size.width)
            };
            let open = |asked: f32| if is_added { asked + SHADOW } else { asked };
            let mut asked = 1000.;

            // Every capture closes the window and opens it again.
            for _ in 0..5 {
                asked = close(asked, open(asked));
                assert!((asked - 1000.).abs() < 1., "{is_added}: {asked}");
            }

            // The user makes it larger, and that is how it comes back.
            let larger = open(asked) + 200.;

            asked = close(asked, larger);
            assert!((open(asked) - larger).abs() < 1., "{is_added}: {asked}");
        }
    }

    #[test]
    fn a_window_that_was_resized_before_it_was_ever_closed_keeps_its_size() {
        const SHADOW: f32 = 40.;

        let fixture = Fixture::new();
        let seen = |whole: f32, asked: Option<f32>| {
            let square = |length: f32| size(px(length), px(length));
            let mut placement = windowed(Bounds::new(Point::default(), square(whole)));

            placement.excess = excess(asked.map(square), square(whole), square(whole - SHADOW));
            placement
        };
        let new = seen(1000. + SHADOW, Some(1000.));
        let resized = seen(1200. + SHADOW, None);

        // What the compositor adds could only be seen while the window was new.
        assert_eq!(resized.excess, None);
        fixture
            .desktop
            .remember_placement(resized.completed_by(Some(&new)));

        let place = fixture.desktop.placement().unwrap();

        assert_eq!(
            place.within(None, LEAST).unwrap().size,
            size(px(1200.), px(1200.))
        );
    }

    #[test]
    fn the_place_outlives_the_application() {
        let fixture = Fixture::new();
        let placement = windowed(rectangle(-300.25, 12., 1000., 680.));

        assert_eq!(fixture.desktop.placement(), None);

        fixture.desktop.remember_placement(placement.clone());

        let later = Fixture::in_directory(
            fixture.directory,
            sharer::config::AppConfig::default(),
            false,
        );

        assert_eq!(later.desktop.placement(), Some(placement));
    }

    #[test]
    fn a_place_that_cannot_be_read_or_kept_is_no_trouble() {
        let fixture = Fixture::new();

        fixture.open_storage().write(KEY, b"{\"left\":").unwrap();

        assert_eq!(fixture.desktop.placement(), None);

        fixture.break_settings_table();
        fixture
            .desktop
            .remember_placement(windowed(rectangle(0., 0., 1000., 680.)));

        assert_eq!(fixture.desktop.placement(), None);
        assert!(fixture.desktop.state.notice.is_none());
    }
}
