//! The line around a recording on X11 and Wayland, where every recording would show it.

use std::rc::Rc;

use anyhow::{Context as _, Result};
use futures_util::future::join_all;
use gpui_kit::{
    App, AppContext as _, AsyncApp, Bounds, Context, DisplayId, IntoElement, PlatformDisplay,
    Render, Styled as _, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div,
    layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions},
    point, px, rgb, size,
};
use num_traits::ToPrimitive as _;
use sharer::capture::{CapturedScreen, DesktopRegion};
use x11rb::{
    connection::Connection as _,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        xproto::{
            AtomEnum, ClipOrdering, ConnectionExt as _, CreateWindowAux, PropMode, WindowClass,
        },
    },
    wrapper::ConnectionExt as _,
};

use super::{
    super::frame::{COLOR, Room, bars},
    Native, PhysicalBounds, X11, display_of, overlay_options,
};

/// The line, until somebody takes it away.
#[derive(Debug)]
pub(in crate::app) struct RecordingFrame(Line);

#[derive(Debug)]
enum Line {
    X11(Rc<X11>, Vec<u32>),
    /// With another display that showed something as well, if there is one.
    Wayland(Scene, Option<DisplayId>, Vec<WindowHandle<Bar>>),
}

/// A recorded region on its display, in the units that Wayland places windows with.
#[derive(Clone, Copy, Debug)]
pub(super) struct Scene {
    pub display: DisplayId,
    pub extent: (u32, u32),
    pub region: PhysicalBounds,
}

/// One side of the line on Wayland. The compositor hands every click to what is behind it.
#[derive(Debug)]
struct Bar;

impl Native {
    /// Draw a line around a region of `screens[screen]`. Clicks go through it.
    pub(in crate::app) async fn frame(
        &self,
        screens: &[CapturedScreen],
        screen: usize,
        region: DesktopRegion,
        cx: &mut AsyncApp,
    ) -> Option<RecordingFrame> {
        if let Some(x11) = &self.x11 {
            let windows = x11.draw_frame(region.into()).ok()?;

            return Some(RecordingFrame(Line::X11(Rc::clone(x11), windows)));
        }

        let scene = cx.update(|cx| Scene::find(screens, screen, region, cx))?;
        let other = cx.update(|cx| another(scene.display, screens, &cx.displays()));
        let (width, height) = scene.extent;
        let room = Room {
            display: PhysicalBounds {
                x: 0,
                y: 0,
                width,
                height,
            },
            scale: 1.,
            is_left_out: false,
        };
        let opening = bars(scene.region, room).into_iter().map(|bar| {
            cx.update(|cx| {
                cx.open_window(bar_options(bar, scene.display), |window, cx| {
                    window.set_input_region(Some(&[]));

                    cx.new(|_| Bar)
                })
            })
        });
        let windows = join_all(opening).await.into_iter().flatten().collect();

        Some(RecordingFrame(Line::Wayland(scene, other, windows)))
    }
}

impl Scene {
    fn find(
        screens: &[CapturedScreen],
        screen: usize,
        region: DesktopRegion,
        cx: &App,
    ) -> Option<Self> {
        let captured = screens.get(screen)?;
        let display = display_of(captured, &cx.displays())?.id();
        let [x, y, width, height] = captured.region_in_units(region)?;

        Some(Self {
            display,
            // The toolkit rounds the scale of a display, and with it the size.
            extent: captured.units()?,
            region: PhysicalBounds {
                x: x.to_i32()?,
                y: y.to_i32()?,
                width,
                height,
            },
        })
    }
}

/// Find a display besides this one that gave a picture. One that is switched off gave none.
pub(super) fn another(
    recorded: DisplayId,
    screens: &[CapturedScreen],
    displays: &[Rc<dyn PlatformDisplay>],
) -> Option<DisplayId> {
    screens
        .iter()
        .filter_map(|screen| Some(display_of(screen, displays)?.id()))
        .find(|display| *display != recorded)
}

impl RecordingFrame {
    /// What is recorded, or `None` on X11, where windows are placed on the whole desktop.
    pub(super) const fn scene(&self) -> Option<Scene> {
        match &self.0 {
            Line::Wayland(scene, ..) => Some(*scene),
            Line::X11(..) => None,
        }
    }

    /// Another display on which something can be seen. One that is switched off is none.
    pub(super) const fn other_display(&self) -> Option<DisplayId> {
        match &self.0 {
            Line::Wayland(_, other, _) => *other,
            Line::X11(..) => None,
        }
    }

    pub(in crate::app) fn remove(self, cx: &mut AsyncApp) {
        match self.0 {
            Line::X11(x11, windows) => {
                for window in windows {
                    let _ = x11.connection.destroy_window(window);
                }

                let _ = x11.connection.flush();
            }

            Line::Wayland(.., windows) => {
                for window in windows {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
            }
        }
    }
}

impl X11 {
    /// Put bars around a region, which the window manager does not know about.
    fn draw_frame(&self, region: PhysicalBounds) -> Result<Vec<u32>> {
        let room = Room {
            display: self
                .monitors()?
                .into_iter()
                .find(|monitor| monitor.contains((region.x, region.y)))
                .context("the display is gone")?,
            scale: self.scale,
            is_left_out: false,
        };
        let connection = &self.connection;
        let colors = connection
            .setup()
            .roots
            .iter()
            .find(|screen| screen.root == self.root)
            .context("the X server has no screen")?
            .default_colormap;
        // The server wants sixteen bits for each of them.
        let [red, green, blue] = COLOR.map(|part| u16::from(part) * 0x0101);
        let color = connection
            .alloc_color(colors, red, green, blue)?
            .reply()?
            .pixel;
        let look = CreateWindowAux::new()
            .background_pixel(color)
            .override_redirect(1);

        bars(region, room)
            .into_iter()
            .map(|bar| {
                let window = connection.generate_id()?;

                connection.create_window(
                    x11rb::COPY_DEPTH_FROM_PARENT,
                    window,
                    self.root,
                    bar.x.to_i16().context("the region is too far away")?,
                    bar.y.to_i16().context("the region is too far away")?,
                    bar.width.to_u16().context("the region is too large")?,
                    bar.height.to_u16().context("the region is too large")?,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    x11rb::COPY_FROM_PARENT,
                    &look,
                )?;
                self.decorate_nothing(window)?;
                // Without any place for the pointer, everything behind the bar gets it.
                connection.shape_rectangles(
                    SO::SET,
                    SK::INPUT,
                    ClipOrdering::UNSORTED,
                    window,
                    0,
                    0,
                    &[],
                )?;
                connection.map_window(window)?;
                connection.flush()?;

                Ok(window)
            })
            .collect()
    }

    /// Ask compositors for no shadow, which would fall on the recorded region.
    fn decorate_nothing(&self, window: u32) -> Result<()> {
        self.connection.change_property32(
            PropMode::REPLACE,
            window,
            self.atom("_NET_WM_WINDOW_TYPE")?,
            AtomEnum::ATOM,
            &[self.atom("_NET_WM_WINDOW_TYPE_DOCK")?],
        )?;
        // Whoever has one of its own gets none from the compositors of GNOME and Xfce.
        self.connection.change_property32(
            PropMode::REPLACE,
            window,
            self.atom("_GTK_FRAME_EXTENTS")?,
            AtomEnum::CARDINAL,
            &[0; 4],
        )?;

        Ok(())
    }
}

impl Render for Bar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let [red, green, blue] = COLOR.map(u32::from);

        div().size_full().bg(rgb(red << 16 | green << 8 | blue))
    }
}

fn bar_options(bar: PhysicalBounds, display: DisplayId) -> WindowOptions {
    let length = |length: u32| px(length.to_f32().unwrap_or_default());
    let away = |distance: i32| px(distance.to_f32().unwrap_or_default());

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(length(bar.width), length(bar.height)),
        ))),
        display_id: Some(display),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "sharer-recording".to_owned(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::LEFT,
            // From the edge of the display, also where a panel is.
            exclusive_zone: Some(px(-1.)),
            margin: Some((away(bar.y), px(0.), px(0.), away(bar.x))),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..LayerShellOptions::default()
        }),
        focus: false,
        ..overlay_options()
    }
}
