//! The Capture page: bench, readout, and key deck.
//!
//! The bench shows the current capture, and the rulers around it state its size.
//! The readout beside it names the capture and holds everything that can be done with it.
//! The deck below starts captures and uploads.
//! Each part reads the controller and has its own file.

mod deck;
mod live;
mod parts;
mod readout;
mod recent;
mod scene;
mod strip;

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    component::{h_flex, v_flex},
    div,
};

use super::{
    lifetime::LinkState,
    motion::{self, Beat, Pulse, Restraint},
    places::{PublicFocus, button_of, confirm},
    theme::{Palette as _, layout},
    widgets::{
        answers::Answers,
        bench::{Aim, Arrival, Bench, Pressed},
        commands::Command,
        menu::CaptureMenu,
        scroll::{below_if_it_fits, scrolling_column},
        verbs::{Subject, Verb},
    },
};
use crate::app::{
    artifact::CaptureTarget,
    desktop::Desktop,
    landing::Landing,
    shell,
    state::{UiState, UploadWork, Work},
    told::Told,
};
use deck::DeckKeys;

pub(super) use scene::{idle as idle_scene, invitation};
pub(super) use strip::spoken;

/// Shows the latest result, and starts the next one.
#[derive(Debug)]
pub(super) struct CapturePage {
    desktop: Entity<Desktop>,
    bench: Entity<Bench>,
    /// Lets the button that copied something say so.
    answers: Entity<Answers>,
    focus: FocusHandle,
    /// The buttons that upload the capture, cancel, and open its link.
    public_focus: PublicFocus,
    keys: DeckKeys,
    /// What the key under the pointer would take.
    hovered: Option<Aim>,
    scroll: ScrollHandle,
    /// The record whose readout is scrolled. Another one starts at its beginning.
    shown: SharedString,
    /// Number of the last copy that a button has confirmed, see [`Self::confirm_copy`].
    copied: Option<u64>,
    /// Writing the file is not worth a word unless it takes long.
    restraint: Restraint,
    clock: Pulse,
    _subscriptions: [Subscription; 3],
}

impl CapturePage {
    /// Created together with the window.
    pub(super) fn new(desktop: Entity<Desktop>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let scene = scene::scene(desktop.read(cx), None);
        let copied = desktop.read(cx).state.latest.copied.as_ref();
        let copied = copied.map(Told::serial);
        let shown = scene.identity.clone();
        let bench = cx.new(|_| Bench::new(scene));
        let answers = Answers::new(cx);
        let subscriptions = [
            cx.observe(&desktop, |page, _, cx| {
                page.confirm_copy(cx);
                page.follow_work(cx);
                cx.notify();
            }),
            cx.observe(&answers, |_, _, cx| cx.notify()),
            cx.subscribe(&bench, |_, _, pressed: &Pressed, cx| {
                shell::act(cx, |desktop| match pressed {
                    Pressed::Capture => desktop.capture_region(),
                    Pressed::Play => Verb::Open.act(CaptureTarget::Latest, desktop),
                });
            }),
        ];

        let mut page = Self {
            desktop,
            bench,
            answers,
            focus: cx.focus_handle(),
            public_focus: PublicFocus::new(cx),
            keys: DeckKeys::new(cx),
            hovered: None,
            scroll: ScrollHandle::new(),
            shown,
            copied,
            restraint: Restraint::default(),
            clock: Pulse::default(),
            _subscriptions: subscriptions,
        };

        page.follow_work(cx);

        page
    }

    /// Where the focus goes when the element that held it is gone.
    pub(super) fn resting_focus(&self, window: &Window, cx: &App) -> &FocusHandle {
        let is_sending = matches!(self.state(cx).work, Work::Uploading(_));

        // Whoever has started an upload finds the way out of it first.
        if is_sending && self.focus.contains(&self.public_focus.action, window) {
            &self.public_focus.action
        } else {
            self.public_focus.after(window).unwrap_or(&self.focus)
        }
    }

    /// Open or close the loupe on the bench.
    pub(super) fn toggle_inspection(&self, window: &mut Window, cx: &mut App) {
        self.bench
            .update(cx, |bench, cx| bench.toggle_inspection(window, cx));
    }

    /// Another page shows the latest result now, and its picture comes from there.
    pub(super) fn expect(&self, arrival: Option<Arrival>, cx: &mut App) {
        let arrival = arrival.filter(|_| self.shows_the_result(cx));

        self.bench.update(cx, |bench, _| bench.expect(arrival));
    }

    /// The latest result and its picture, for a page that shows it next.
    pub(super) fn departure(&self, cx: &App) -> Option<(i64, Arrival)> {
        if !self.shows_the_result(cx) {
            return None;
        }

        let entry_id = self.state(cx).latest.receipt.entry_id;

        Some((entry_id, self.bench.read(cx).departure()?))
    }

    /// Copy the color under the loupe.
    pub(super) fn copy_color(&self, cx: &mut App) {
        self.bench.update(cx, Bench::copy_color);
    }

    /// Do with the result what a key asks for. Its button answers as if it was pressed.
    pub(super) fn perform(&mut self, command: Command, window: &mut Window, cx: &mut App) {
        let state = self.state(cx);

        if View::of(state) != View::Result {
            return;
        }

        let subject = Subject::latest(state);

        if let Some(verb) = command.verb(subject) {
            self.menu(button_of(verb).unwrap_or(readout::MENU), subject)
                .run(verb, window, cx);
        }
    }

    fn follow_work(&mut self, cx: &Context<Self>) {
        let is_short = self.state(cx).work.is_short();

        self.restraint.follow(is_short, cx);
    }

    /// Everything that can be done with the result. The button `id` answers for it.
    fn menu(&self, id: impl Into<ElementId>, subject: Subject) -> CaptureMenu {
        CaptureMenu {
            id: id.into(),
            subject,
            desktop: self.desktop.clone(),
            answers: self.answers.clone(),
        }
    }

    /// Let a button confirm what a job has put on the clipboard.
    fn confirm_copy(&mut self, cx: &mut App) {
        let Some(copied) = self.state(cx).latest.copied.clone() else {
            return;
        };

        if self.copied.replace(copied.serial()) != Some(copied.serial()) {
            confirm(*copied, &self.answers, cx);
        }
    }

    fn state<'a>(&self, cx: &'a App) -> &'a UiState {
        &self.desktop.read(cx).state
    }

    /// Whether the latest result is on the bench, and not something newer.
    fn shows_the_result(&self, cx: &App) -> bool {
        View::of(self.state(cx)) == View::Result
    }

    fn update_bench(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let aim = self.hovered.or_else(|| self.keys.aim(window));
        let scene = scene::scene(self.desktop.read(cx), aim);

        if scene.identity != self.shown {
            self.shown = scene.identity.clone();
            self.scroll.set_offset(gpui_kit::Point::default());

            // Whoever was about to upload the result before did not mean this one.
            if self.public_focus.upload.is_focused(window) && self.shows_the_result(cx) {
                self.public_focus.heading.focus(window, cx);
            }
        }

        self.bench.update(cx, |bench, _| bench.show(scene));
        self.receive_landing(window, cx);
    }

    /// A chosen region comes to the bench from its place on the screen.
    fn receive_landing(&self, window: &Window, cx: &mut Context<Self>) {
        let state = self.state(cx);
        let origin = state
            .landing
            .as_ref()
            .and_then(Landing::origin)
            .map(|origin| origin.to_pixels(window.scale_factor()));
        let is_visible = state.window.is_on_screen();

        self.bench
            .update(cx, |bench, _| bench.receive(origin, is_visible));
    }

    fn update_clock(&mut self, cx: &Context<Self>) {
        let state = self.state(cx);
        let receipt = &state.latest.receipt;
        let link = LinkState::of_receipt(receipt);
        let beat = match &state.work {
            Work::Recording(recording) => Some(Beat::SecondsSince(recording.started)),
            Work::Uploading(UploadWork {
                transferred: Some(since),
                ..
            }) => Some(Beat::SecondsSince(*since)),
            _ => link.runs_out().then_some(Beat::Every(motion::EXPIRY)),
        };

        self.clock.set(beat, cx);
    }

    fn readout(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match View::of(self.state(cx)) {
            // The picture is on the bench already, and what follows is about it.
            View::Working if self.restraint.holds(cx) => parts::column().into_any_element(),
            View::Working => self.working(cx).into_any_element(),
            View::Idle => self.idle(cx).into_any_element(),
            View::Result => self.result(window, cx).into_any_element(),
        }
    }
}

/// What the page is about right now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    /// Nothing was captured in this session, or the first attempt failed.
    Idle,
    /// Something new is being captured or uploaded.
    Working,
    /// The latest result, also while its own file is being uploaded.
    Result,
}

/// Whether nothing was captured yet, as at the end of the setup.
pub(super) fn is_empty(state: &UiState) -> bool {
    View::of(state) == View::Idle
}

impl View {
    fn of(state: &UiState) -> Self {
        let is_new = match &state.work {
            // Nothing was captured yet, and the user can still change their mind.
            Work::Idle | Work::Selecting(_) | Work::EncoderSetup | Work::ReadingClipboard => false,
            Work::Uploading(_) => !state.latest.is_source,
            Work::CapturingScreen | Work::Recording(_) | Work::Saving | Work::Encoding => true,
        };

        if is_new {
            Self::Working
        } else if state.latest.receipt.is_empty() {
            Self::Idle
        } else {
            Self::Result
        }
    }
}

impl Focusable for CapturePage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CapturePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_bench(window, cx);
        self.update_clock(cx);

        let t = cx.tk();
        let readout = self.readout(window, cx);
        let recent = self.strip_of_recent(window, cx);
        let column = div()
            .flex_none()
            .w(layout::readout_width(window))
            .border_l_1()
            .border_color(t.hairline)
            .child(
                scrolling_column("readout", &self.scroll, readout, cx)
                    .children(recent.map(|recent| below_if_it_fits(&self.scroll, recent))),
            );

        v_flex()
            .size_full()
            .items_stretch()
            .id("capture-page")
            .role(Role::Group)
            .aria_label("Capture")
            .track_focus(&self.focus)
            .on_hover(|is_inside, _, cx| {
                if *is_inside {
                    shell::act(cx, Desktop::pointer_came);
                }
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(div().flex_1().min_w_0().child(self.bench.clone()))
                    .child(column),
            )
            .children(self.strip(cx))
            .child(self.deck(window, cx))
    }
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use gpui_kit::{Bounds, TestAppContext, point, px, size, test::TestWindowExt as _};

    use super::*;
    use crate::{
        app::{
            picture_file::Picture,
            shell::testing::{TestDesktop, choose_region},
            state::{Latest, Preview, Receipt},
        },
        ui::{
            self,
            widgets::pose::{Course, Pose},
        },
    };

    #[gpui_kit::test]
    fn only_the_result_travels_between_the_pages(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let test = cx.update(|cx| TestDesktop::start(cx, |_| {}));
        let desktop = test.entity.clone();
        let window = cx.open_window(size(px(1000.), px(600.)), |window, cx| {
            CapturePage::new(desktop, window, cx)
        });
        let draw = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
                .unwrap();
        };
        let entry = |cx: &mut TestAppContext| {
            let departure = window.update(cx, |page, _, cx| page.departure(cx));

            departure.unwrap().map(|(entry_id, _)| entry_id)
        };
        let result = Latest {
            receipt: Receipt {
                entry_id: 7,
                local_path: test.file("capture.png").display().to_string(),
                ..Receipt::default()
            },
            preview: Preview::Ready(Picture::sample(320, 240)),
            ..Latest::default()
        };

        cx.update(|cx| shell::act(cx, |desktop| desktop.state.latest = result));
        draw(cx);
        assert_eq!(entry(cx), Some(7));

        // A region is chosen on another page, where the record of the last result can be seen.
        let picture = Picture::sample(32, 24);
        let row = Bounds::new(point(px(8.), px(8.)), size(px(56.), px(38.)));
        let from = Course::rest(Pose::thumbnail((320, 240), row));
        let arrival = Arrival {
            picture: Picture::sample(320, 240),
            from,
        };

        window
            .update(cx, |page, _, cx| {
                shell::act(cx, |desktop| choose_region(desktop, picture));
                page.expect(Some(arrival), cx);
            })
            .unwrap();
        draw(cx);
        assert_eq!(entry(cx), None);
        let shown = window
            .update(cx, |page, _, cx| page.bench.read(cx).departure().unwrap())
            .unwrap();

        assert_eq!(shown.picture.natural, (32, 24));
        assert_ne!(shown.from, from, "it does not come from that record");
    }
}
