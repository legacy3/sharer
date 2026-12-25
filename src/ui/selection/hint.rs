//! What the hand and the keys can do, at the lower edge of every display.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    App, Bounds, Div, Pixels, SharedString, TestSupportExt as _, Window,
    component::{h_flex, v_flex},
    div,
    prelude::{FluentBuilder as _, InteractiveElement as _, ParentElement as _, Styled as _},
    px,
};

use super::{Destination, Goal, desk::Desk};
use crate::ui::{
    theme::{Palette as _, TypeRoles as _, radius},
    widgets::{
        Named,
        keycaps::{CapSize, KeyCaps},
        place::{self, Place},
        spoken::Spoken as _,
    },
    words::{ENTER, Ending},
};

/// Higher than the panels of all desktops, because some systems hide their height.
const FOOT: Pixels = px(96.);

/// Keys as they are printed on them, and what they do.
type Lines = Vec<(&'static [&'static str], &'static str)>;

const STOPS: &str = "stops the recording";

/// Where the instruction lies, as soon as it was laid out once.
pub(super) type Spot = Rc<Cell<Option<Bounds<Pixels>>>>;

/// What somebody may want to know next.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Lesson {
    /// The mouse points at something, and nothing is drawn yet.
    Begin,
    /// The mouse draws.
    Carry,
    /// The keys point at something.
    Point,
    /// The keys draw.
    Draw,
}

impl Lesson {
    pub(super) const ALL: [Self; 4] = [Self::Begin, Self::Carry, Self::Point, Self::Draw];

    /// Its name for the layout and for its movement.
    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Begin => "lesson-begin",
            Self::Carry => "lesson-carry",
            Self::Point => "lesson-point",
            Self::Draw => "lesson-draw",
        }
    }

    /// The same as one sentence for assistive technology.
    pub(super) fn words(self, desk: &Desk) -> SharedString {
        let goal = desk.goal();
        let mut words = Vec::new();

        if self == Self::Begin {
            words.push(invitation(desk).to_owned());

            if let Destination::Public { host, promise } = &goal.destination {
                words.push(promise.consequence(host).to_string());
            }

            if goal.is_recording() {
                words.push(ending(goal));
            }

            // Whoever sees the crosshair finds this out with the first key.
            words.push("Arrow keys move the crosshair".to_owned());
        }

        for (keys, effect) in self.keys(desk) {
            words.push(format!("{} {effect}", spoken(keys)));
        }

        words.push(format!("Escape {}", self.escape()));

        words.join(". ").into()
    }

    pub(super) fn plate(self, desk: &Desk, cx: &App) -> Named {
        let goal = desk.goal();
        let t = cx.tk();
        let mut row = h_flex().gap(px(18.));

        if self == Self::Begin {
            let sentence = h_flex()
                .gap(px(9.))
                .when(goal.is_recording(), |sentence| {
                    sentence.child(div().size(px(10.)).rounded_full().bg(t.local_fill))
                })
                .child(invitation(desk));

            row = row.child(sentence);
        }

        for (keys, effect) in self.keys(desk) {
            row = row.child(key(keys, effect).text_color(t.bench_ink));
        }

        let row = row.child(key(&["Esc"], self.escape()).text_color(t.bench_ink_2));

        let plate = v_flex()
            .id("region-hint")
            .test_support()
            .spoken(self.words(desk))
            // The surface has the focus, and these words with it.
            .unheard()
            .bg(t.bench)
            .shadow(t.float_shadow())
            .text_color(t.bench_ink)
            .whitespace_nowrap()
            .t_row();

        plate
            .items_center()
            .gap(px(8.))
            .py(px(9.))
            .pl(px(16.))
            .pr(px(14.))
            .rounded(radius::PLATE)
            .border_1()
            .border_color(t.bench_line)
            .child(row)
            .when(self == Self::Begin, |plate| {
                plate.children(consequences(goal, cx))
            })
    }

    /// The keys of a lesson with what they do. Escape is part of every lesson.
    fn keys(self, desk: &Desk) -> Lines {
        match self {
            Self::Begin => Vec::new(),

            Self::Carry => vec![(&["Space"], "moves the selection")],

            Self::Point => {
                let next = match (desk.offers_windows(), desk.has_other_displays()) {
                    (true, _) => Some("outlines the next window"),
                    (false, true) => Some("outlines the next display"),
                    (false, false) => None,
                };
                let mut lines: Lines = vec![(&["Space"], "sets a corner")];

                lines.extend(next.map(|effect| (&["Tab"][..], effect)));
                lines.push((&[ENTER], "selects the outlined area"));

                lines
            }

            Self::Draw => vec![
                (&["\u{2190}", "\u{2191}", "\u{2193}", "\u{2192}"], "draw"),
                (&[ENTER], "confirms the selection"),
            ],
        }
    }

    const fn escape(self) -> &'static str {
        match self {
            Self::Begin | Self::Point => "cancels",
            Self::Carry | Self::Draw => "starts over",
        }
    }
}

/// What the mouse can do. The outline shows which window a click would take.
fn invitation(desk: &Desk) -> &'static str {
    match (desk.goal().is_recording(), desk.offers_windows()) {
        (false, true) => "Drag a region, or click a window or display",
        (false, false) => "Drag a region, or click for the whole display",
        (true, true) => "Drag a region to record, or click a window or display",
        (true, false) => "Drag a region to record, or click for the whole display",
    }
}

/// Afterwards nothing on the screen says how a recording ends.
fn ending(goal: &Goal) -> String {
    match &goal.stop {
        Ending::Keys(keys) => format!("{keys} {STOPS}"),
        Ending::Elsewhere(place) => (*place).to_owned(),
    }
}

fn spoken(keys: &[&'static str]) -> &'static str {
    match keys {
        [key] => key,
        _ => "Arrow keys",
    }
}

fn key(keys: &[&'static str], effect: &'static str) -> Div {
    let caps = keys
        .iter()
        .map(|key| KeyCaps::new(*key, CapSize::Small).on_bench());

    h_flex()
        .gap(px(7.))
        .child(h_flex().gap(px(4.)).children(caps))
        .child(effect)
}

/// What follows from the capture, if it is more than a file on this computer.
fn consequences(goal: &Goal, cx: &App) -> Option<Div> {
    let t = cx.tk();
    let public = match &goal.destination {
        Destination::Here => None,

        Destination::Public { host, promise } => Some(
            h_flex()
                .gap(px(7.))
                .child(place::glyph(Place::Public, cx))
                .child(promise.consequence(host)),
        ),
    };
    let end = goal.is_recording().then(|| {
        let row = h_flex().gap(px(7.));

        match goal.stop.clone() {
            Ending::Keys(keys) => row
                .child(KeyCaps::new(keys, CapSize::Small).on_bench())
                .child(STOPS),

            Ending::Elsewhere(place) => row.child(place),
        }
    });

    (public.is_some() || end.is_some()).then(|| {
        h_flex()
            .gap(px(18.))
            .t_small()
            .text_color(t.bench_ink_2)
            .children(public)
            .children(end)
    })
}

/// How far the instruction stays away from the lower edge of the display.
pub(super) fn foot(window: &Window, cx: &App) -> Pixels {
    window.display(cx).map_or(FOOT, |display| {
        let panels = display.bounds().bottom() - display.visible_bounds().bottom();

        FOOT.max(panels + px(40.))
    })
}

/// A row that puts the instruction in the middle of the lower edge.
pub(super) fn row(foot: Pixels) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(foot)
        .flex()
        .justify_center()
}
