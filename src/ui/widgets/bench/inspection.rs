//! The loupe on the bench: which pixel it shows, and who has chosen it.
//!
//! The mouse points at a pixel, and the arrow keys go on from there.
//! Whatever moved last leads.

use gpui_kit::{
    ClipboardItem, Context, FocusHandle, IntoElement, KeyDownEvent, ParentElement as _, Pixels,
    Point, SharedString, Styled as _, Window, component::Selectable as _, div, point, px,
};

use super::{Bench, Exhibit, stage};
use crate::{
    app::picture_file::Picture,
    ui::{
        assets::Lucide,
        motion,
        widgets::{
            actions::{quiet_icon, refuse},
            crosshair::{DIRECTIONS, LEAP, is_tremor},
            loupe,
        },
    },
};

/// What the keys do while the loupe is open.
pub(super) const KEYS: &str =
    "The arrow keys move the loupe. C copies the color. Escape closes it.";

/// The open loupe.
#[derive(Debug)]
pub(super) struct Inspection {
    focus: FocusHandle,
    /// Where the focus was before. It returns there.
    before: Option<FocusHandle>,
    aimed: Option<Aimed>,
}

/// A pixel that keys have chosen.
#[derive(Clone, Copy, Debug)]
struct Aimed {
    pixel: Point<i32>,
    /// Where the mouse was then. A small movement does not take the loupe back.
    hand: Option<Point<Pixels>>,
}

impl Inspection {
    /// The open loupe holds the focus, also while the next picture is still loading.
    pub(super) const fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// Another picture has other pixels.
    pub(super) const fn forget(&mut self) {
        self.aimed = None;
    }
}

impl Bench {
    /// Show or hide the loupe.
    pub(crate) fn toggle_inspection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_inspecting() {
            self.close_loupe(window, cx);
        } else if self.can_inspect() && self.inspection_refusal().is_none() {
            let inspection = Inspection {
                focus: cx.focus_handle().tab_stop(true),
                before: window.focused(cx),
                aimed: None,
            };

            inspection.focus.focus(window, cx);
            self.inspection = Some(inspection);

            // Whoever opens it with a key may never touch the mouse.
            if window.last_input_was_keyboard() {
                self.aim(Point::default());
            }

            cx.notify();
        }
    }

    /// Copy the color under the loupe while it is open.
    pub(crate) fn copy_color(&mut self, cx: &mut Context<Self>) {
        let Some(color) = self.color().filter(|_| self.is_inspecting()) else {
            return;
        };

        cx.write_to_clipboard(ClipboardItem::new_string(color.to_string()));
        let reset = cx.spawn(async move |bench, cx| {
            cx.background_executor().timer(motion::CONFIRM).await;

            // The page may be gone by now.
            let _ = bench.update(cx, |bench, cx| {
                bench.copied = None;
                cx.notify();
            });
        });

        self.copied = Some((color, reset));
        cx.notify();
    }

    pub(super) fn is_inspecting(&self) -> bool {
        self.inspection.is_some() && self.can_inspect() && self.inspection_refusal().is_none()
    }

    /// The mouse leads again as soon as it really points at another pixel.
    pub(super) fn hand_moved(&mut self, position: Point<Pixels>) {
        let is_above = self.picture_area.get().contains(&position);

        if let Some(inspection) = &mut self.inspection {
            let stays = |aimed: &Aimed| {
                !is_above || aimed.hand.is_some_and(|hand| is_tremor(hand, position))
            };

            inspection.aimed = inspection.aimed.filter(stays);
        }
    }

    pub(super) fn loupe_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let mut others = keystroke.modifiers;

        others.shift = false;

        if others.modified() {
            return;
        }

        let direction = DIRECTIONS
            .into_iter()
            .find_map(|(key, step)| (key == keystroke.key).then_some(step));

        if let Some(step) = direction {
            let distance = if keystroke.modifiers.shift { LEAP } else { 1 };

            self.aim(step.map(|length| length * distance));
            cx.notify();
        } else if keystroke.key == "escape" {
            self.close_loupe(window, cx);
        } else {
            return;
        }

        cx.stop_propagation();
    }

    /// What the loupe shows of this picture, if it is open.
    pub(super) fn reading(&self, picture: &Picture) -> Option<loupe::Reading> {
        self.is_inspecting().then(|| loupe::Reading {
            pixel: self.pixel(picture),
            frame: None,
            copied: self.copied.as_ref().map(|(color, _)| color.clone()),
        })
    }

    /// The pixel that keys have chosen, while the loupe is open.
    pub(super) fn aimed_pixel(&self) -> Option<Point<i32>> {
        let inspection = self.inspection.as_ref().filter(|_| self.is_inspecting())?;

        inspection.aimed.map(|aimed| aimed.pixel)
    }

    /// Position and color in words, for everybody who does not see them.
    pub(super) fn spoken(&self) -> SharedString {
        let picture = self.last_picture.as_ref();
        let Some(pixel) = picture.and_then(|picture| self.pixel(picture)) else {
            return "Loupe".into();
        };
        let place = format!("{}, {}", pixel.x, pixel.y);

        match (&self.copied, self.color()) {
            (Some((copied, _)), Some(color)) if *copied == color => {
                format!("{color} copied").into()
            }

            (_, Some(color)) => format!("{place}, {color}").into(),

            (_, None) => format!("{place}, approximate color").into(),
        }
    }

    pub(super) fn inspect_button(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        if !self.can_inspect() {
            return None;
        }

        let is_open = self.is_inspecting();
        let button = quiet_icon("inspect", Lucide::ScanSearch, "Inspect pixels (I)")
            .selected(is_open)
            .toggled(is_open)
            .on_click(cx.listener(|bench, _, window, cx| bench.toggle_inspection(window, cx)));

        Some(
            div()
                .absolute()
                .top(px(3.))
                .left(px(10.))
                .child(refuse(button, self.inspection_refusal())),
        )
    }

    fn close_loupe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Inspection { focus, before, .. }) = self.inspection.take() else {
            return;
        };

        if let Some(before) = before.filter(|_| focus.is_focused(window)) {
            before.focus(window, cx);
        }

        cx.notify();
    }

    /// Go on from the pixel in the loupe, or from the middle of the picture.
    fn aim(&mut self, step: Point<i32>) {
        let Some(picture) = &self.last_picture else {
            return;
        };
        let extent = stage::extent(picture);
        let middle = point(extent.width / 2, extent.height / 2);
        let pixel = self.pixel(picture).unwrap_or(middle) + step;
        let aimed = Aimed {
            pixel: point(
                pixel.x.clamp(0, extent.width.max(1) - 1),
                pixel.y.clamp(0, extent.height.max(1) - 1),
            ),
            hand: self.pointer,
        };

        // The position is told again, also if the next pixel has the same color.
        self.copied = None;

        if let Some(inspection) = &mut self.inspection {
            inspection.aimed = Some(aimed);
        }
    }

    /// The pixel in the loupe.
    fn pixel(&self, picture: &Picture) -> Option<Point<i32>> {
        let aimed = self.inspection.as_ref().and_then(|open| open.aimed);

        aimed.map(|aimed| aimed.pixel).or_else(|| {
            let area = self.picture_area.get();
            let pointer = self.pointer.filter(|pointer| area.contains(pointer))?;

            Some(loupe::pixel_at(pointer, area, stage::extent(picture)))
        })
    }

    /// The color in the loupe, by its name.
    fn color(&self) -> Option<SharedString> {
        let picture = self.last_picture.as_ref()?;
        let pixel = self.pixel(picture)?;
        let image = picture.for_width(f32::MAX);

        loupe::exact_color(image, stage::extent(picture), pixel).map(|(_, name)| name)
    }

    /// The loupe would lie about pixels that are not there any more.
    fn inspection_refusal(&self) -> Option<&'static str> {
        match (&self.last_picture, &self.scene.exhibit) {
            (Some(picture), _) if picture.is_complete() => None,
            // Until then the bench shows a small copy of it.
            (_, Exhibit::Awaited) => Some("The image is still loading."),
            _ => Some("This image is too large to inspect here. Open the file to see every pixel."),
        }
    }

    /// The still of a recording is old already, so its pixels tell nothing.
    const fn can_inspect(&self) -> bool {
        !self.is_sample
            && self.last_picture.is_some()
            && !matches!(self.scene.exhibit, Exhibit::Recording { .. })
    }
}
