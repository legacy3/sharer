//! The line around a recording. The recorder leaves out all windows of `ShareR`.

use std::future::{Ready, ready};

use gpui_kit::AsyncApp;
use num_traits::ToPrimitive as _;
use objc2::{MainThreadMarker, MainThreadOnly as _, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSScreen, NSStatusWindowLevel, NSWindow,
    NSWindowAnimationBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use sharer::capture::{CapturedScreen, DesktopRegion};

use super::{
    super::frame::{COLOR, Room, bars},
    Native, PhysicalBounds, stay_on_every_space,
};

/// The line, until somebody takes it away.
#[derive(Debug)]
pub(in crate::app) struct RecordingFrame(Vec<Retained<NSWindow>>);

impl Native {
    /// Draw a line around a region, which is given in points. Clicks go through it.
    #[expect(clippy::unused_self, reason = "other platforms need their connection")]
    pub(in crate::app) fn frame(
        &self,
        _screens: &[CapturedScreen],
        _screen: usize,
        region: DesktopRegion,
        _cx: &mut AsyncApp,
    ) -> Ready<Option<RecordingFrame>> {
        ready(line_around(region.into()))
    }
}

impl RecordingFrame {
    pub(in crate::app) fn remove(self, _cx: &mut AsyncApp) {
        for window in self.0 {
            window.orderOut(None);
        }
    }
}

fn line_around(region: PhysicalBounds) -> Option<RecordingFrame> {
    let main_thread = MainThreadMarker::new()?;
    // The first screen has the menu bar, and only there is something captured.
    let screen = NSScreen::screens(main_thread).firstObject()?.frame();
    let room = Room {
        display: PhysicalBounds {
            x: 0,
            y: 0,
            width: screen.size.width.to_u32()?,
            height: screen.size.height.to_u32()?,
        },
        scale: 1.,
        is_left_out: true,
    };
    let windows = bars(region, room)
        .into_iter()
        .map(|bar| draw(bar, screen.size.height, main_thread))
        .collect();

    Some(RecordingFrame(windows))
}

/// Show one side of the line. `height` is that of the display with the menu bar.
#[expect(unsafe_code, reason = "AppKit creates windows with an unsafe method")]
fn draw(bar: PhysicalBounds, height: f64, main_thread: MainThreadMarker) -> Retained<NSWindow> {
    let [red, green, blue] = COLOR.map(|part| f64::from(part) / 255.);
    // AppKit counts upwards from the lower left corner.
    let place = CGRect::new(
        CGPoint::new(
            bar.x.into(),
            height - f64::from(bar.y) - f64::from(bar.height),
        ),
        CGSize::new(bar.width.into(), bar.height.into()),
    );
    // SAFETY: a borderless window with this kind of memory is always possible.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(main_thread),
            place,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };

    // SAFETY: the window is released with the last reference to it, and is never closed.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        red, green, blue, 1.,
    )));
    window.setHasShadow(false);
    window.setIgnoresMouseEvents(true);
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    window.setLevel(NSStatusWindowLevel);
    stay_on_every_space(&window);
    window.orderFrontRegardless();

    window
}
