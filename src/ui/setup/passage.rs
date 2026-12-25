//! How the setup takes the window, and how it gives it back.
//!
//! After the last step its bench looks like the one of the empty Capture page.
//! It grows into the place of that one, while the questions leave to the left.
//! The page moves along below it, and its list of captures enters from the right.
//! When the setup is taken away at the end, there is nothing left to see of it.
//!
//! From and to any other page it moves like its own steps, forward and back.

use gpui_kit::{
    App, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, component::v_flex, div, px, relative,
};

use super::{SetupView, column_width};
use crate::ui::{
    capture::is_empty,
    motion,
    theme::{Palette as _, layout},
};

/// The share of the way after which the title bar belongs to the pages.
const TITLE_TURNS: f32 = 0.4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Exit {
    /// The page pushes the setup to the left, as the next step would.
    Forward,
    /// The setup leaves to the right, where it came from.
    Back,
    /// The bench of the last step becomes the one of the Capture page.
    HandOver,
}

/// A setup that is coming or going. The window draws both, until [`Self::is_over`].
#[derive(Debug)]
pub(in crate::ui) struct Passage {
    setup: Entity<SetupView>,
    exit: Exit,
    is_leaving: bool,
    /// The share of the way that lies between the setup and its place.
    away: f32,
    has_started: bool,
}

impl Passage {
    pub(super) const fn leave(setup: Entity<SetupView>, exit: Exit) -> Self {
        Self {
            setup,
            exit,
            is_leaving: true,
            away: 0.,
            has_started: false,
        }
    }

    /// It comes from the right, and Cancel sends it back there.
    pub(super) const fn enter(setup: Entity<SetupView>) -> Self {
        Self {
            setup,
            exit: Exit::Back,
            is_leaving: false,
            away: 1.,
            has_started: false,
        }
    }

    /// Whether only one of the two is left.
    pub(in crate::ui) fn is_over(&self) -> bool {
        self.has_started
            && if self.is_leaving {
                self.away >= 1.
            } else {
                self.away <= 0.
            }
    }

    /// What belongs to the setup in the title bar, and how visible it still is.
    ///
    /// It is gone before [`Self::navigation`] comes, so that the bar never shows both.
    pub(in crate::ui) fn progress(&self, cx: &App) -> (SharedString, f32) {
        let clarity = (1. - self.away / TITLE_TURNS).clamp(0., 1.);

        (self.setup.read(cx).progress(), clarity)
    }

    /// How visible the navigation is, and everything else that belongs to the pages.
    pub(in crate::ui) fn navigation(&self) -> f32 {
        ((self.away - TITLE_TURNS) / (1. - TITLE_TURNS)).clamp(0., 1.)
    }

    /// Go one frame further. Call it once before the frame is drawn.
    pub(in crate::ui) fn advance(&mut self, window: &mut Window, cx: &mut App) {
        // The first frame looks like the one before, so that the way begins there.
        let is_away = self.is_leaving == self.has_started;
        let target = if is_away { 1. } else { 0. };
        let duration = match self.exit {
            Exit::HandOver => motion::HANDOVER,
            Exit::Forward | Exit::Back => motion::PUSH,
        };

        self.away = motion::ease("setup-passage", target, duration, window, cx);

        if !self.has_started {
            self.has_started = true;
            window.request_animation_frame();
        }

        if self.exit == Exit::HandOver {
            let moved = Some(self.away);

            self.setup.update(cx, |setup, cx| {
                setup.left = moved;

                // The shortcut of the last step can already have brought a capture.
                if !is_empty(&setup.desktop.read(cx).state) {
                    setup.example.yield_to_page();
                }
            });
        }
    }

    /// Put `page` below or beside what is there of the setup.
    ///
    /// None of these layers has an id. Both therefore keep their running animations.
    pub(in crate::ui) fn over(&self, page: impl IntoElement, window: &Window, cx: &App) -> Div {
        // As in the window itself, a page may not become wider than the room it gets.
        let layer = || v_flex().absolute().top_0().bottom_0().items_stretch();
        let away = self.away;
        let near = 1. - away;
        let (page_left, page_right, setup_left) = match self.exit {
            Exit::HandOver => (
                (column_width(window) * near).into(),
                (-layout::readout_width(window) * near).into(),
                relative(0.),
            ),

            Exit::Forward => (relative(near), relative(-near), relative(-away)),

            Exit::Back => (relative(-near), relative(near), relative(away)),
        };
        let edge = || {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(1.))
                .bg(cx.tk().hairline)
        };
        let setup = layer()
            .left(setup_left)
            .w_full()
            .child(self.setup.clone())
            .child(edge().left(px(-1.)))
            .child(edge().right(px(-1.)));
        // The buttons of the setup are still seen, but they have done their work.
        let guard = layer().left_0().right_0().occlude();

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(layer().left(page_left).right(page_right).child(page))
            .child(setup)
            .child(guard)
    }
}
