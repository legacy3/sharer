//! Where a slip opens on X11 and Wayland.
//!
//! No display server here can leave a window out of a recording.
//! The slip that ends one therefore goes into a corner that is not recorded.

use gpui_kit::{
    App, Bounds, DisplayId, Pixels, Size, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowKind, WindowOptions,
    layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions},
    point, px, size,
};
use num_traits::ToPrimitive as _;
use sharer::capture::DesktopRegion;

use super::{
    super::{Corner, SlipFrame, covers, slip_bounds, slip_window},
    APP_ID, Native, PhysicalBounds, RecordingFrame, X11, X11_POPUP_SHIFT,
    frame::Scene,
    logical_bounds,
};

/// How far panels may push a slip away from an edge.
///
/// The unit is that of the compositor. Wayland tells nobody how large they are. Almost all are smaller.
const PANELS: Pixels = px(100.);

impl Native {
    /// A borderless window has no edge, no round corners, and no shadow here.
    pub(in crate::app) fn slip_frame(&self) -> SlipFrame {
        if self.can_blend() {
            SlipFrame::Card
        } else {
            SlipFrame::Plain
        }
    }

    /// A window for a small card in the corner of the desktop.
    pub(in crate::app) fn slip_options(&self, card: Size<Pixels>, _cx: &App) -> WindowOptions {
        let corner = Corner::BottomRight;

        match &self.x11 {
            Some(x11) => {
                let area = logical_bounds(x11.work_area().unwrap_or_default(), x11.scale);

                self.popup(x11, slip_bounds(area, card, self.slip_frame(), corner))
            }

            None => self.layer(card, corner, None),
        }
    }

    /// The same outside of a running recording, or `None` without such a place.
    pub(in crate::app) fn slip_beside(
        &self,
        card: Size<Pixels>,
        region: DesktopRegion,
        frame: Option<&RecordingFrame>,
        cx: &App,
    ) -> Option<WindowOptions> {
        let Some(x11) = &self.x11 else {
            let frame = frame?;
            let (corner, display) = corner_beside(frame.scene()?, card, frame.other_display())?;
            // In place of one that is gone, the compositor would take any, also the recorded one.
            let is_there = cx.displays().iter().any(|known| known.id() == display);

            return is_there.then(|| self.layer(card, corner, Some(display)));
        };
        let look = self.slip_frame();
        // A corner of a whole display can have a panel, so the free area comes first.
        let bounds = x11
            .work_area()
            .into_iter()
            .chain(x11.monitors().into_iter().flatten())
            .map(|area| logical_bounds(area, x11.scale))
            .flat_map(|area| Corner::ALL.map(|corner| slip_bounds(area, card, look, corner)))
            .find(|bounds| !covers(x11.physical_bounds(*bounds), region.into()))?;

        Some(self.popup(x11, bounds))
    }

    fn popup(&self, x11: &X11, mut bounds: Bounds<Pixels>) -> WindowOptions {
        bounds.origin.x -= px(X11_POPUP_SHIFT.to_f32().unwrap_or_default() / x11.scale);

        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..self.look()
        }
    }

    /// Without a display, the compositor takes the one that the user works on.
    fn layer(
        &self,
        card: Size<Pixels>,
        corner: Corner,
        display_id: Option<DisplayId>,
    ) -> WindowOptions {
        let extent = slip_bounds(Bounds::default(), card, self.slip_frame(), corner).size;

        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.0), px(0.0)),
                extent,
            ))),
            display_id,
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "sharer-slip".to_owned(),
                layer: Layer::Overlay,
                // Panels push it aside, because it claims no zone of its own.
                anchor: match corner {
                    Corner::BottomRight => Anchor::BOTTOM | Anchor::RIGHT,
                    Corner::TopRight => Anchor::TOP | Anchor::RIGHT,
                    Corner::BottomLeft => Anchor::BOTTOM | Anchor::LEFT,
                    Corner::TopLeft => Anchor::TOP | Anchor::LEFT,
                },
                keyboard_interactivity: KeyboardInteractivity::None,
                ..LayerShellOptions::default()
            }),
            ..self.look()
        }
    }

    /// What does not depend on the place.
    fn look(&self) -> WindowOptions {
        WindowOptions {
            window_background: if self.slip_frame() == SlipFrame::Card {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            },
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some(APP_ID.to_owned()),
            ..slip_window()
        }
    }
}

/// A corner of the recorded display that is clear, or any corner of another display.
fn corner_beside(
    scene: Scene,
    card: Size<Pixels>,
    other: Option<DisplayId>,
) -> Option<(Corner, DisplayId)> {
    let (width, height) = scene.extent;
    let display = PhysicalBounds {
        width,
        height,
        ..PhysicalBounds::default()
    };
    let [display, region] = [display, scene.region].map(|bounds| logical_bounds(bounds, 1.));
    let reach = card + size(PANELS, PANELS);
    let clear = Corner::ALL
        .into_iter()
        .find(|corner| !slip_bounds(display, reach, SlipFrame::Card, *corner).intersects(&region));

    clear
        .map(|corner| (corner, scene.display))
        .or_else(|| Some((Corner::BottomRight, other?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a slip goes that must not be seen in this part of a display of 1600 × 1000 units.
    ///
    /// The recorded display is number zero.
    fn place(region: [i32; 4], other: Option<u64>) -> Option<(Corner, u64)> {
        let [x, y, width, height] = region;
        let scene = Scene {
            display: DisplayId::new(0),
            extent: (1600, 1000),
            region: PhysicalBounds {
                x,
                y,
                width: width.unsigned_abs(),
                height: height.unsigned_abs(),
            },
        };
        let card = size(px(400.), px(134.));

        corner_beside(scene, card, other.map(DisplayId::new))
            .map(|(corner, display)| (corner, display.into()))
    }

    #[test]
    fn a_slip_takes_the_first_corner_that_is_not_recorded() {
        for (region, corner) in [
            ([100, 100, 300, 200], Corner::BottomRight),
            // A panel could push the slip as far as its edge.
            ([900, 700, 168, 34], Corner::BottomRight),
            ([900, 700, 169, 35], Corner::TopRight),
            ([900, 0, 700, 1000], Corner::BottomLeft),
            ([300, 0, 1300, 700], Corner::BottomRight),
            ([0, 300, 1600, 700], Corner::TopRight),
            ([540, 0, 1060, 1000], Corner::BottomLeft),
            ([0, 300, 1600, 700], Corner::TopRight),
        ] {
            assert_eq!(place(region, None), Some((corner, 0)), "{region:?}");
        }
    }

    #[test]
    fn a_slip_goes_to_another_display_if_everything_here_is_recorded() {
        let all = [0, 0, 1600, 1000];

        assert_eq!(place(all, None), None);
        assert_eq!(place(all, Some(1)), Some((Corner::BottomRight, 1)));
    }
}
