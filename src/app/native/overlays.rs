//! Opening one selection overlay per display, and closing all of them together.

use anyhow::{Context as _, Result};
use futures_util::future::join_all;
use gpui_kit::{AppContext as _, AsyncApp, WindowHandle};

use super::{Native, OverlayPlacement, PhysicalBounds, platform::PreviousFocus};
use crate::ui::selection::{RegionOverlay, Selection};

/// The open overlays of one region selection.
pub(in crate::app) struct Overlays {
    windows: Vec<WindowHandle<RegionOverlay>>,
    previous_focus: Option<PreviousFocus>,
    /// Whether they lie above every ordinary window, where no window manager counts them.
    are_above_windows: bool,
    native: Native,
}

/// An open overlay, and what the system still has to learn about it.
struct Unsettled {
    window: WindowHandle<RegionOverlay>,
    physical: PhysicalBounds,
    takes_focus: bool,
}

impl Overlays {
    /// Take every overlay off the screen and give the keyboard back.
    pub(in crate::app) fn close(self, cx: &mut AsyncApp) {
        // Windows would give the keyboard of a closed overlay to the main window behind it.
        if let Some(previous) = self.previous_focus {
            self.native.restore_focus(previous);
        }

        for window in self.windows {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// Whether the main window can open behind them without being moved.
    ///
    /// An ordinary window in full screen leaves no free place, and GNOME moves the next one.
    pub(in crate::app) const fn can_cover_a_window(&self) -> bool {
        self.are_above_windows
    }

    /// Close the overlays and leave the keyboard to the main window behind them.
    pub(in crate::app) fn uncover_window(mut self, cx: &mut AsyncApp) {
        self.previous_focus = None;
        self.close(cx);
    }
}

impl Native {
    /// Cover every captured display with an overlay.
    ///
    /// All of them open before the first one is waited for.
    /// That way every display freezes at the same moment.
    pub(in crate::app) async fn open_overlays(
        &self,
        selection: &Selection,
        cx: &mut AsyncApp,
    ) -> Result<Overlays> {
        let placements = cx.update(|cx| self.plan_overlays(selection.screens(), cx))?;
        let mut overlays = Overlays {
            windows: Vec::with_capacity(placements.len()),
            previous_focus: self.focused_window(),
            are_above_windows: true,
            native: self.clone(),
        };

        let mut unsettled = Vec::with_capacity(placements.len());

        for placement in placements {
            match open_overlay(placement, selection, cx).await {
                Ok(overlay) => {
                    overlays.windows.push(overlay.window);
                    unsettled.push(overlay);
                }

                Err(error) => {
                    // Some compositors cannot cover a chosen display, but any of them can
                    // show one window in full screen.
                    let fallback = if overlays.windows.is_empty() {
                        cx.update(|cx| self.fallback_overlay(&error, cx))
                    } else {
                        None
                    };
                    let Some(placement) = fallback else {
                        overlays.close(cx);

                        return Err(error).context("failed to show the region selection");
                    };

                    let overlay = open_overlay(placement, selection, cx).await?;

                    overlays.windows.push(overlay.window);
                    overlays.are_above_windows = false;
                    unsettled.push(overlay);

                    break;
                }
            }
        }

        join_all(unsettled.into_iter().map(|overlay| {
            let mut cx = cx.clone();

            async move {
                self.settle_overlay(
                    overlay.window,
                    overlay.physical,
                    overlay.takes_focus,
                    &mut cx,
                )
                .await;
            }
        }))
        .await;

        Ok(overlays)
    }
}

async fn open_overlay(
    placement: OverlayPlacement,
    selection: &Selection,
    cx: &mut AsyncApp,
) -> Result<Unsettled> {
    let OverlayPlacement {
        screen,
        options,
        takes_focus,
        physical,
    } = placement;
    let selection = selection.clone();
    let window = cx
        .update(|cx| {
            cx.open_window(options, move |window, cx| {
                let cancelled = selection.clone();

                window.on_window_should_close(cx, move |_, cx| {
                    cancelled.cancel(cx);

                    // The whole group is closed at once.
                    false
                });

                cx.new(|cx| RegionOverlay::new(selection, screen, window, cx))
            })
        })
        .await?;

    Ok(Unsettled {
        window,
        physical,
        takes_focus,
    })
}
