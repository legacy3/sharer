//! The right half of the setup, which shows what the answers lead to.
//!
//! Step one measures a sample capture and sends it on its way.
//! Step two shows the displays of this computer with the shortcut of the first capture.
//! It is the empty Capture page already, which therefore can take over without a cut.

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, App, AppContext as _, AvailableSpace, Bounds, Context, Div, Entity, IntoElement,
    ParentElement as _, Pixels, SharedString, Styled as _, Task, Window, canvas,
    component::{h_flex, v_flex},
    div, point, px, size,
};

use super::{Progress, SetupView, draft::Draft, route::route};
use crate::{
    app::{picture_file::Picture, shell, state::WizardStep},
    tray::TrayAction,
    ui::{
        capture::invitation,
        motion,
        theme::{Palette as _, TypeRoles as _, layout},
        widgets::{
            bench::{Aim, Bench, Exhibit, Invitation, Pressed, Scene, Travel},
            place::Place,
        },
        words::COMPUTER,
    },
};

/// A page about huts in the hills, drawn for this purpose.
const EXAMPLE: &[u8] = include_bytes!("../../../assets/example.jpg");

/// The empty bench, up to the end of the setup.
const START: &str = "setup-start";
/// Where on the way a narrow bench gets the words of the Capture page.
///
/// They are longer, and before there is no room for them.
/// Later the short ones would jump into the picture of the display.
const WIDE_ENOUGH: f32 = 0.24;
/// The link of the example. This domain belongs to nobody.
const EXAMPLE_LINK: &str = "files.example/k3Qf";

/// Shows the consequences of a draft.
#[derive(Debug)]
pub(super) struct Example {
    /// The empty bench of the Capture page, once the setup is finished.
    end: Option<Scene>,
    /// The page has something to show by now, so its own bench is seen instead.
    has_yielded: bool,
    picture: Option<Picture>,
    sample: Entity<Bench>,
    /// Where the picture of the sample lies, for the words below it.
    sample_area: Rc<Cell<Bounds<Pixels>>>,
    start: Entity<Bench>,
    _decoding: Task<()>,
}

impl Example {
    pub(super) fn new(draft: &Draft, cx: &mut Context<SetupView>) -> Self {
        let decoded = cx.background_spawn(async { Picture::embedded(EXAMPLE) });
        let sample = Bench::new(sample(draft, None)).into_sample();
        let start = Bench::new(start(draft, Some(Aim::Region), cx)).into_sample();
        let start = cx.new(|_| start);

        cx.subscribe(&start, |_, _, _: &Pressed, cx| {
            shell::act(cx, |desktop| {
                // The second click of two would end the capture that the first one has started.
                if desktop.state.wizard.visible {
                    desktop.run(TrayAction::Region);
                }
            });
        })
        .detach();

        Self {
            end: None,
            has_yielded: false,
            picture: None,
            sample_area: sample.picture_area(),
            sample: cx.new(|_| sample),
            start,
            // The rulers take its measure when it arrives, as they do with every capture.
            _decoding: cx.spawn(async move |setup, cx| {
                let picture = decoded.await;

                // The setup may have been left by now.
                let _ = setup.update(cx, |setup, cx| {
                    setup.example.picture = picture;
                    cx.notify();
                });
            }),
        }
    }

    /// Give the memory of the picture back. The setup calls it when it is dropped.
    pub(super) fn release(&mut self, cx: &mut App) {
        if let Some(picture) = self.picture.take() {
            picture.release(cx);
        }
    }

    /// Look like the page that follows from now on.
    pub(super) fn end_with(&mut self, scene: Scene) {
        // It is the same exhibit, so the rulers keep their measure.
        let identity = START.into();

        self.end = Some(Scene { identity, ..scene });
    }

    /// Uncover the bench of the page, which lies at the same place below this one.
    pub(super) const fn yield_to_page(&mut self) {
        self.has_yielded = true;
    }

    pub(super) fn show(
        &self,
        draft: &Draft,
        progress: Progress,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        v_flex()
            .size_full()
            .items_stretch()
            .child(self.benches(draft, progress, window, cx))
            .child(places(draft, progress.left, window, cx))
    }

    /// One bench takes the place of the other while the questions move.
    ///
    /// Both have the same ground and the same rulers, so only their contents seem to change.
    /// The scene of a bench is set just before it is drawn, as on the Capture page.
    fn benches(
        &self,
        draft: &Draft,
        Progress { turned, left }: Progress,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let room = div().relative().flex_1().min_h_0();

        if self.has_yielded {
            return room;
        }

        let layer = || div().absolute().inset_0();
        let sample = (turned < 1.).then(|| {
            let scene = sample(draft, self.picture.clone());
            // Two lines of words over each other could not be read, so these leave first.
            let clarity = turned.mul_add(-3., 1.).max(0.);
            let caption = layer()
                .opacity(clarity)
                .child(self.caption(draft, window, cx));

            self.sample.update(cx, |bench, _| bench.show(scene));
            layer().child(self.sample.clone()).child(caption)
        });
        let start = (turned > 0.).then(|| {
            let scene = self.last_scene(draft, left, window, cx);

            self.start.update(cx, |bench, _| bench.show(scene));
            layer().opacity(turned).child(self.start.clone())
        });

        // The list of the Capture page enters at the right.
        room.mr(layout::readout_width(window) * left)
            .bg(cx.tk().chassis)
            .children(sample)
            .children(start)
    }

    /// The bench of the second step, and in the end the one of the page.
    fn last_scene(&self, draft: &Draft, left: f32, window: &Window, cx: &App) -> Scene {
        let is_narrow = layout::is_compact(window);
        let is_near = left >= if is_narrow { WIDE_ENOUGH } else { 0. };

        match &self.end {
            Some(end) if is_near => end.clone(),
            Some(_) => start(draft, None, cx),
            // It is drawn when the step arrives, as the hand would draw it.
            None => start(draft, Some(Aim::Region), cx),
        }
    }

    /// Says below the picture that nothing of this has happened, and names the link.
    fn caption(
        &self,
        draft: &Draft,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let color = cx.tk().bench_ink_2;
        let link: SharedString = match (draft.is_public(), layout::is_compact(window)) {
            (false, _) => SharedString::default(),
            // Both do not fit there. The time also stands in the summary.
            (true, true) => EXAMPLE_LINK.into(),
            (true, false) => format!("{EXAMPLE_LINK}, {}", draft.public().to_lowercase()).into(),
        };
        let (link, clarity) = motion::swap("setup-link", link, window, cx);
        let words = |words: SharedString| div().t_small().text_color(color).child(words);
        let mut row = h_flex()
            .w_full()
            .justify_between()
            .gap(px(12.))
            .child(words("Example".into()).flex_none())
            .child(words(link).truncate().opacity(clarity))
            .into_any_element();
        let area = Rc::clone(&self.sample_area);

        // The bench was laid out just before, so the place is the one of this frame.
        canvas(
            move |_, window, cx| {
                let area = area.get();
                let room = size(
                    AvailableSpace::Definite(area.size.width),
                    AvailableSpace::Definite(CAPTION),
                );

                if area.is_empty() {
                    return None;
                }

                row.prepaint_as_root(
                    point(area.left(), area.bottom() + CAPTION_GAP),
                    room,
                    window,
                    cx,
                );

                Some(row)
            },
            |_, row: Option<AnyElement>, window, cx| {
                if let Some(mut row) = row {
                    row.paint(window, cx);
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

/// Height of the words below the picture, and their distance to it.
const CAPTION: Pixels = px(16.);
const CAPTION_GAP: Pixels = px(5.);

/// The places below the bench, which give way to the keys of the Capture page.
fn places(draft: &Draft, left: f32, window: &mut Window, cx: &mut App) -> Div {
    // The keys below are seen only when nothing of these words is left.
    let words = left.mul_add(-5., 1.).max(0.);
    let ground = (left - 0.25).mul_add(-3.4, 1.).clamp(0., 1.);
    let route = route(draft, window, cx);

    div()
        .relative()
        .flex_none()
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(cx.tk().chassis)
                .opacity(ground),
        )
        .child(div().opacity(words).child(route))
}

/// The sample capture, here or public as a new capture would be.
fn sample(draft: &Draft, picture: Option<Picture>) -> Scene {
    let (here, _) = draft.here();
    let public = draft.public();

    Scene {
        identity: if picture.is_some() {
            "setup-example".into()
        } else {
            "setup-awaited".into()
        },
        exhibit: picture.map_or(Exhibit::Awaited, Exhibit::Picture),
        travel: if draft.is_public() {
            Travel::Public
        } else {
            Travel::Here
        },
        file: None,
        playtime: None,
        is_pressable: false,
        label: format!("Example capture. {here}. {public}").into(),
    }
}

/// The empty bench of the Capture page, with what the shortcut will do.
fn start(draft: &Draft, aim: Option<Aim>, cx: &App) -> Scene {
    let state = &shell::desktop(cx).read(cx).state;

    Scene {
        identity: START.into(),
        exhibit: Exhibit::Idle {
            invitation: Invitation {
                title: invitation(state.abilities).into(),
                shortcut: draft.shortcut.clone(),
                detail: if draft.is_public() {
                    "The link is ready when you let go".into()
                } else {
                    format!("The capture stays on this {COMPUTER}").into()
                },
            },
            aim,
            goes_to: if draft.is_public() {
                Place::Public
            } else {
                Place::Here
            },
            layout: Arc::clone(&state.layout),
        },
        travel: Travel::Here,
        file: None,
        playtime: None,
        // Whoever clicks here instead of pressing the keys means the same.
        is_pressable: draft.step == WizardStep::Review,
        label: "Your displays".into(),
    }
}
