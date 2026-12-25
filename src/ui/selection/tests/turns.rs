//! Two instructions share one place, and a quick hand changes its mind in between.

use std::time::Duration;

use gpui_kit::{Context, IntoElement, Render, TestAppContext, Window, div, test::TestWindowExt};

use crate::ui::{self, motion};

const FRAME: Duration = Duration::from_millis(8);

/// Which of two plates is wanted, which one is there, and how strong it is.
#[derive(Default)]
struct Stage {
    wanted: Option<usize>,
    shown: Option<usize>,
    clarity: f32,
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (shown, clarity) = motion::swap("plate", self.wanted, window, cx);

        self.shown = shown;
        self.clarity = shown.map_or(0., |_| clarity);

        div()
    }
}

/// Whatever is wanted and for how long, nothing flashes and two never show at once.
#[gpui_kit::test]
fn a_change_of_mind_goes_on_from_where_it_is(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ui::init(cx);
        cx.set_reduce_motion(false);
    });

    let (stage, cx) = cx.add_window_view(|_, _| Stage::default());
    let mut last = (None, 0.);
    let mut strongest = 0_f32;

    // For how many frames something is wanted.
    for (wanted, frames) in [
        (Some(0), 60),
        (None, 2),
        (Some(0), 1),
        (None, 5),
        (Some(1), 9),
        (Some(0), 3),
        (Some(1), 20),
        (None, 60),
        (Some(1), 13),
        (None, 1),
        (Some(1), 60),
    ] {
        stage.update(cx, |stage, cx| {
            stage.wanted = wanted;
            cx.notify();
        });

        for _ in 0..frames {
            cx.update(TestWindowExt::render_frame);

            let (shown, clarity) = stage.read_with(cx, |stage, _| (stage.shown, stage.clarity));
            let (before, strength) = last;

            // Another plate begins where the last one has ended, with nothing.
            let leap = if shown == before {
                (clarity - strength).abs()
            } else {
                clarity.max(strength)
            };

            assert!(leap < 0.35, "{last:?} leaps to {shown:?} at {clarity}");

            strongest = strongest.max(clarity);
            last = (shown, clarity);
            cx.executor().advance_clock(FRAME);
        }
    }

    assert!(strongest > 0.99, "nothing was ever completely there");
    assert_eq!(last.0, Some(1), "the plate that is wanted last is there");
}
