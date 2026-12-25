//! The title of the window that a picture shows, for the name of its file.
//!
//! A name can end up in a public link. So only a window that fills the picture gives it.
//! A window that happens to be active somewhere else does not.

use super::{NormalizedRegion, WindowRegion, window_target_at};

/// Points across and down at which a picture is probed.
const PROBES: u16 = 16;
/// Out of ten probes, so many have to hit the same window.
const MOST: usize = 8;

/// The window that fills most of a region and is not covered there.
pub(super) fn window_filling(
    windows: &[WindowRegion],
    region: NormalizedRegion,
) -> Option<&WindowRegion> {
    let step = |index: u16| (f32::from(index) + 0.5) / f32::from(PROBES);
    let hits = (0..PROBES)
        .flat_map(|row| (0..PROBES).map(move |column| (column, row)))
        .filter_map(|(column, row)| {
            let point = [
                region.x + step(column) * region.width,
                region.y + step(row) * region.height,
            ];

            window_target_at(windows, point)
        })
        .collect::<Vec<_>>();
    let all = usize::from(PROBES).pow(2);

    windows.iter().find(|window| {
        let own = hits.iter().filter(|hit| std::ptr::eq(**hit, *window));

        own.count() * 10 >= all * MOST
    })
}

#[cfg(test)]
mod tests {
    use super::{super::DesktopBounds, *};

    fn window(title: &str, bounds: [f32; 4]) -> WindowRegion {
        WindowRegion {
            bounds,
            desktop_bounds: DesktopBounds {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            title: title.to_owned(),
        }
    }

    #[test]
    fn a_window_names_a_picture_only_if_it_fills_most_of_it() {
        // The topmost window comes first.
        let windows = [
            window("Chat", [0.5, 0.5, 0.5, 0.5]),
            window("Editor", [0.0, 0.0, 0.6, 1.0]),
        ];
        let title = |region| {
            window_filling(&windows, NormalizedRegion::new(region))
                .map(|window| window.title.as_str())
        };

        assert_eq!(title([0.1, 0.1, 0.3, 0.3]), Some("Editor"), "a part of it");
        assert_eq!(title([0.0, 0.0, 0.65, 0.9]), Some("Editor"), "a rough drag");
        assert_eq!(title([0.55, 0.55, 0.4, 0.4]), Some("Chat"));
        assert_eq!(title([0.7, 0.1, 0.2, 0.2]), None, "only the desktop");
        assert_eq!(title([0.3, 0.6, 0.4, 0.3]), None, "both of them");
        assert_eq!(title([0.0, 0.0, 1.0, 1.0]), None, "the whole display");

        let windows = [
            window("Question", [0.4, 0.4, 0.2, 0.2]),
            window("Editor", [0.0, 0.0, 1.0, 1.0]),
        ];
        let whole = NormalizedRegion::new([0.0, 0.0, 1.0, 1.0]);

        assert_eq!(
            window_filling(&windows, whole).map(|window| window.title.as_str()),
            Some("Editor"),
            "a question in the middle does not take its place"
        );
    }
}
