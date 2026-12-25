//! The frozen desktop with a rectangle to drag, one window per display.
//!
//! The overlay never hides a pixel that can be captured.
//! Everything on the picture stands beside the pointer or the frame, or gives way.

mod aim;
mod desk;
mod flag;
mod hint;
mod layout;
mod overlay;
mod scene;

use std::{rc::Rc, sync::Arc};

use gpui_kit::{App, AppContext as _, Entity, Hsla, RenderImage, SharedString};
use sharer::{
    capture::{CapturedScreen, NormalizedRegion, recording_frame_bytes},
    config::{AppConfig, CaptureResolution},
};

use self::desk::Desk;
use super::{
    lifetime::Promise,
    theme::Tokens,
    widgets::place::Place,
    words::{self, Ending},
};
use crate::app::state::SelectionPurpose;

pub(crate) use self::overlay::{RegionOverlay, bind_keys};

/// How a selection ended.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Decision {
    Chosen {
        screen: usize,
        region: NormalizedRegion,
    },
    /// The user does not want to capture anything.
    Left,
    /// The displays are not where the pictures show them any more.
    Interrupted,
}

/// Where the capture goes as soon as it is taken.
#[derive(Clone, Debug)]
pub(crate) enum Destination {
    Here,

    Public {
        host: SharedString,
        promise: Promise,
    },
}

impl Destination {
    /// The destination of new captures in this configuration.
    pub(crate) fn of(config: &AppConfig) -> Self {
        match Place::of_new_captures(config) {
            Place::Public => Self::Public {
                host: words::host(config),
                promise: Promise::of(config),
            },

            Place::Here | Place::NotPublic => Self::Here,
        }
    }
}

/// What the chosen region is needed for.
#[derive(Clone, Debug)]
pub(crate) struct Goal {
    pub purpose: SelectionPurpose,
    pub resolution: CaptureResolution,
    pub destination: Destination,
    /// How a recording ends.
    pub stop: Ending,
    /// Said at the end if all of the display was chosen.
    ///
    /// No window can say afterwards what goes on then.
    pub farewell: Option<SharedString>,
}

impl Goal {
    /// The frame has the color of the place where the capture goes.
    const fn fill(&self, t: &Tokens) -> Hsla {
        match self.destination {
            Destination::Here => Place::Here.frame(t),
            Destination::Public { .. } => Place::Public.frame(t),
        }
    }

    fn is_recording(&self) -> bool {
        self.purpose == SelectionPurpose::Recording
    }

    /// How many pixels one unit of a selection becomes on a display with this scale.
    fn density(&self, scale: f32) -> f32 {
        // Only macOS selects in points, and only there one of them can be several pixels.
        if cfg!(target_os = "macos") && self.resolution == CaptureResolution::Native {
            scale
        } else {
            1.
        }
    }

    /// Why nothing of this size can be captured, if that is so.
    ///
    /// A screenshot has no limit that a display could reach.
    fn refusal(&self, captured: (u32, u32)) -> Option<SharedString> {
        if !self.is_recording() {
            return None;
        }

        recording_frame_bytes(captured)
            .err()
            .map(|error| error.to_string().into())
    }
}

/// Everything that stays the same during a selection.
struct Table {
    screens: Vec<CapturedScreen>,
    goal: Goal,
}

/// One region selection across all displays. Clones share the same decision.
#[derive(Clone)]
pub(crate) struct Selection {
    table: Rc<Table>,
    desk: Entity<Desk>,
    decision: async_channel::Receiver<Decision>,
}

impl Selection {
    pub(crate) fn new(
        screens: Vec<CapturedScreen>,
        images: Vec<Arc<RenderImage>>,
        goal: Goal,
        cx: &mut App,
    ) -> Self {
        let (decide, decision) = async_channel::bounded(1);
        let table = Rc::new(Table { screens, goal });
        let desk = cx.new(|cx| Desk::new(Rc::clone(&table), decide, images, cx));

        Self {
            table,
            desk,
            decision,
        }
    }

    pub(crate) fn screens(&self) -> &[CapturedScreen] {
        &self.table.screens
    }

    /// Wait until the user has decided.
    pub(crate) async fn decision(&self) -> Decision {
        self.decision.recv().await.unwrap_or(Decision::Left)
    }

    pub(crate) fn cancel(&self, cx: &mut App) {
        self.decide(Decision::Left, cx);
    }

    /// End the selection from outside of the overlays.
    pub(crate) fn decide(&self, decision: Decision, cx: &mut App) {
        self.desk.update(cx, |desk, cx| desk.decide(decision, cx));
    }

    /// What the overlay of this display shows, until the pictures are given back.
    pub(crate) fn picture(&self, screen: usize, cx: &App) -> Option<Arc<RenderImage>> {
        self.desk.read(cx).picture(screen).cloned()
    }

    /// Give the pictures of the displays back as soon as the overlays are closed.
    ///
    /// They are the largest thing that a selection holds.
    pub(crate) fn release_pictures(&self, cx: &mut App) {
        for image in self.desk.update(cx, |desk, _| desk.take_pictures()) {
            cx.drop_image(image, None);
        }
    }
}

#[cfg(test)]
mod tests;
