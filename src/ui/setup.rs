//! The first-run setup, which takes over the whole window.
//!
//! The main window mounts it while `state.wizard.visible`.
//! The title bar above it has no navigation.
//! Neither shortcuts of the window nor dropped files reach a page meanwhile.
//!
//! On the left it asks, and on the right it shows what follows from the answers.
//! Enter goes on from everywhere, so the suggestion can be taken without the mouse.

mod choice;
mod destination;
mod draft;
mod example;
mod passage;
mod review;
mod route;

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
    base::MotionReveal,
    component::{button::ButtonVariants as _, h_flex, v_flex},
    div, px, relative, rems,
};

use self::{
    destination::{Answers, Opening},
    draft::{Note, Occasion},
    example::Example,
};
use super::{
    capture::idle_scene,
    dialogs::scroll_by_key,
    hosts::{HostDraft, HostFields, WITH_CONNECTION, WITHOUT_ACCOUNT},
    messages, motion,
    theme::{Palette as _, TypeRoles as _, layout},
    widgets::{
        Named,
        actions::{icon, is_single, plate, primary},
        bar::action_bar,
        note::tone_mark,
        reach,
        scroll::scrolling_column,
    },
};
use crate::app::{
    desktop::Desktop,
    shell,
    state::{Page, Tone, WizardStep},
};

use draft::Draft;
use passage::Exit;

pub(super) use draft::spoken;
pub(super) use passage::Passage;

/// Width of the questions. The bench gets everything else.
const QUESTIONS: Pixels = px(408.);
const QUESTIONS_NARROW: Pixels = px(336.);
/// A longer error scrolls, so that it never pushes the questions out of the window.
const TALLEST_ERROR: Pixels = px(96.);

/// How far the setup is on its way between two states.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Progress {
    /// From the first step to the second.
    turned: f32,
    /// From the finished setup to the Capture page.
    left: f32,
}

/// Something that leads to a certain answer of the first step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Wish {
    /// Whatever is still missing keeps the setup from it.
    GoOn,
    /// Another host for the button "Upload".
    OtherHost,
    /// The host that was pressed, and what it has to be told.
    FillIn,
}

/// Asks where captures go and what the first shortcut is.
#[derive(Debug)]
pub(super) struct SetupView {
    desktop: Entity<Desktop>,
    draft: Draft,
    /// The controller counts how often it has filled its draft anew.
    revision: u64,
    /// Holds the focus after a click beside the controls, so that Enter still goes on.
    focus: FocusHandle,
    /// Where the second step begins.
    heading: FocusHandle,
    answers: Answers,
    fields: Entity<HostFields>,
    example: Example,
    /// What was said last above the buttons. It stays while its place closes.
    said: Option<Note>,
    /// One for each step.
    scrolls: [ScrollHandle; 2],
    /// One step pushes the other away. Nobody has read the new one yet.
    is_turning: bool,
    /// What somebody has just asked for. It is answered when the controller has.
    wish: Option<Wish>,
    /// It was canceled, and not finished.
    turns_back: bool,
    /// The share of the way to the Capture page, once the setup is over.
    left: Option<f32>,
    _subscriptions: [Subscription; 3],
}

impl SetupView {
    /// Mounted anew whenever the setup opens.
    pub(super) fn new(
        desktop: Entity<Desktop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = &desktop.read(cx).state;
        let host = state
            .wizard
            .provider
            .unwrap_or_else(|| desktop.read(cx).config().uploader_kind);
        let answers = Answers::new(host, cx);
        let draft = Draft::of(desktop.read(cx), answers.suggested);
        let fields = cx.new(|cx| HostFields::new(desktop.clone(), HostDraft::Setup, window, cx));
        let example = Example::new(&draft, cx);

        Self {
            // The fields have seen every change before this view does, and so it can lead to them.
            _subscriptions: [
                cx.observe_in(&desktop, window, |setup, _, window, cx| {
                    setup.follow(window, cx);
                }),
                cx.observe(&fields, |_, _, cx| cx.notify()),
                cx.on_release(|setup, cx| setup.example.release(cx)),
            ],
            revision: desktop.read(cx).state.wizard.revision,
            desktop,
            draft,
            focus: cx.focus_handle(),
            heading: cx.focus_handle(),
            answers,
            fields,
            example,
            said: None,
            scrolls: [ScrollHandle::new(), ScrollHandle::new()],
            is_turning: false,
            wish: None,
            turns_back: false,
            left: None,
        }
    }

    /// Push the page aside that has been shown until now.
    pub(super) fn enter(setup: Entity<Self>, cx: &App) -> Option<Passage> {
        (!cx.reduce_motion()).then(|| Passage::enter(setup))
    }

    /// Hand the window over to the page behind the setup.
    pub(super) fn leave(setup: Entity<Self>, cx: &mut App) -> Option<Passage> {
        if cx.reduce_motion() {
            return None;
        }

        let way = setup.update(cx, |setup, cx| {
            let desktop = setup.desktop.read(cx);

            setup.left = Some(0.);

            if setup.turns_back {
                return Exit::Back;
            }

            // Only the empty bench looks like the last step. A result is something else.
            if setup.draft.step != WizardStep::Review
                || desktop.state.page != Page::Capture
                || !desktop.state.latest.receipt.is_empty()
            {
                return Exit::Forward;
            }

            // The page draws no region either until a key is reached or pointed at.
            setup.example.end_with(idle_scene(desktop, None));

            Exit::HandOver
        });

        Some(Passage::leave(setup, way))
    }

    /// "Step 1 of 2", for the title bar.
    pub(super) const fn progress(&self) -> SharedString {
        SharedString::new_static(match self.draft.step {
            WizardStep::Destination => "Step 1 of 2",
            WizardStep::Review => "Step 2 of 2",
        })
    }

    /// The controller has changed. A setup on its way out stays as it was.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desktop = self.desktop.read(cx);

        if self.left.is_some() || !desktop.state.wizard.visible {
            return;
        }

        let revision = desktop.state.wizard.revision;
        let has_restarted = revision != self.revision;

        if has_restarted {
            self.revision = revision;
            self.answers.begin(desktop.config().uploader_kind);
        }

        if let Some(host) = desktop.state.wizard.provider {
            self.answers.suggested = host;
        }

        let draft = Draft::of(desktop, self.answers.suggested);

        if let Some(host) = draft.host.filter(|_| self.draft.host != draft.host) {
            // Whoever asks for uploads sees the hosts, and then all of what the chosen one needs.
            let has_opened = self.draft.host.is_none() && !WITH_CONNECTION.contains(&host);
            let part = if has_opened {
                Opening::Hosts
            } else {
                Opening::Host(host)
            };

            self.answers.lead_to(part);
        }

        let has_stepped = draft.step != self.draft.step;

        self.draft = draft;
        self.is_turning |= has_stepped && !cx.reduce_motion();

        if self.draft.note.is_some() {
            self.said.clone_from(&self.draft.note);
        }

        if has_stepped || has_restarted {
            self.scroll().set_offset(gpui_kit::Point::default());
            self.focus_handle(cx).focus(window, cx);
        }

        match self.wish.take() {
            Some(Wish::OtherHost) => self.show_hosts(window, cx),
            Some(Wish::FillIn) => self.fill_in(window, cx),
            None if !has_stepped => {}
            Some(Wish::GoOn) | None => self.point_out(window, cx),
        }

        cx.notify();
    }

    /// Lead to the host that is chosen, from where the arrow keys choose another one.
    fn show_hosts(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(host) = self.draft.host {
            // One that has closed is not listed. The first host gets the focus, but is not chosen.
            let [first, ..] = WITHOUT_ACCOUNT;
            let host = if host.is_available() { host } else { first };

            self.answers.lead_to(Opening::Hosts);
            self.answers.host(host).focus(window, cx);
        }
    }

    /// Lead to the answer that is missing something, or that was refused at the end.
    fn point_out(&self, window: &mut Window, cx: &mut Context<Self>) {
        // It may have been scrolled away since it was given.
        if self.draft.folder.error.is_some() {
            self.answers.lead_to(Opening::Folder);
            self.answers.folder.focus(window, cx);
        } else if let (Some(field), Some(host)) = (self.draft.incomplete, self.draft.host) {
            self.answers.lead_to(Opening::Host(host));
            self.fields
                .update(cx, |fields, cx| fields.show(field, window, cx));
        }
    }

    const fn scroll(&self) -> &ScrollHandle {
        let [destination, review] = &self.scrolls;

        match self.draft.step {
            WizardStep::Destination => destination,
            WizardStep::Review => review,
        }
    }

    /// Leave a setup that was opened again. Nothing of it is kept.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        shell::act(cx, Desktop::skip_setup);
        self.turns_back = !self.desktop.read(cx).state.wizard.visible;
    }

    /// What Enter and the default button do.
    fn go_on(&mut self, cx: &mut Context<Self>) {
        // Whoever is faster than the next step cannot mean it.
        if self.is_turning {
            return;
        }

        self.wish = Some(Wish::GoOn);

        match self.draft.step {
            WizardStep::Destination => shell::act(cx, Desktop::continue_setup),
            WizardStep::Review => shell::act(cx, Desktop::finish_setup),
        }
    }

    /// Enter in a field arrives here as well, after the field has seen it.
    fn key_pressed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;

        // A key that is still held after one step does not answer the next one as well.
        if keystroke.modifiers.modified() || event.is_held || window.default_prevented() {
            return;
        }

        match keystroke.key.as_str() {
            "enter" => self.go_on(cx),
            "escape" if self.draft.can_cancel() => self.cancel(cx),
            // The arrow keys belong to the answers of the first step.
            "up" | "down" if self.draft.step == WizardStep::Destination => return,
            _ if scroll_by_key(event, self.scroll()) => cx.notify(),
            _ => return,
        }

        cx.stop_propagation();
    }

    /// The two steps side by side. The window shows one, and the other pushes it away.
    fn steps(&self, share: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_review = self.draft.step == WizardStep::Review;
        let [first, second] = &self.scrolls;
        let page = |id: &'static str, scroll: &ScrollHandle, left: f32, content: Div, cx: &App| {
            div()
                .absolute()
                .top_0()
                .left(relative(left))
                .size_full()
                .child(scrolling_column(
                    id,
                    scroll,
                    content.px(layout::EDGE).pt(layout::EDGE).pb(px(8.)),
                    cx,
                ))
        };
        // The step that has the focus is there from the first frame on.
        let destination = (!is_review || share < 1.).then(|| {
            let content = self.destination(window, cx);

            page("setup-destination-page", first, -share, content, cx)
        });
        let review = (is_review || share > 0.).then(|| {
            let content = self.review(cx);

            page("setup-review-page", second, 1. - share, content, cx)
        });

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .children(destination)
            .children(review)
    }

    /// What keeps the setup from going on. It opens above the buttons and moves nothing else.
    ///
    /// Only what has no place in the step is said here. The rest stands where it can be solved.
    fn note(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = cx.tk();
        let is_said = self.draft.note.is_some();
        let presence = motion::presence("setup-note", is_said, motion::REVEAL, window, cx);
        let Note { tone, words } = self.said.clone().filter(|_| presence.should_render())?;
        let (name, color) = tone_mark(tone, cx);
        let (role, ink) = if tone == Tone::Failure {
            (Role::Alert, t.danger)
        } else {
            (Role::Status, t.ink)
        };
        let content = h_flex()
            .items_start()
            .gap(px(8.))
            .px(layout::EDGE)
            .py(px(10.))
            .child(icon(name).mt(px(2.)).text_color(color))
            .child(div().flex_1().min_w_0().t_body().child(words.clone()));
        let note = div()
            .id("setup-error")
            .test_support()
            .role(role)
            .aria_label(words)
            .w_full()
            .max_h(TALLEST_ERROR)
            .overflow_y_scroll()
            .border_t_1()
            .border_color(t.hairline)
            .text_color(ink)
            .child(content);

        Some(
            MotionReveal::new(
                "setup-note-reveal",
                presence.progress,
                note.into_any_element(),
            )
            .into_any_element(),
        )
    }

    /// The bar with the buttons. It is as high as the keys of the Capture page.
    ///
    /// That page follows on the same line.
    fn footer(&self, left: f32, window: &Window, cx: &mut Context<Self>) -> Named {
        let is_review = self.draft.step == WizardStep::Review;
        let cancel = self.draft.can_cancel().then(|| {
            plate("setup-cancel", "Cancel", cx)
                .on_click(cx.listener(|setup, _, _, cx| setup.cancel(cx)))
        });
        let back = is_review.then(|| {
            plate("setup-back", "Back", cx).on_click(cx.listener(|setup, event, _, cx| {
                if is_single(event) && !setup.is_turning {
                    shell::act(cx, Desktop::return_to_destination);
                }
            }))
        });
        let (id, label) = match (self.draft.step, self.draft.occasion) {
            (WizardStep::Destination, _) => ("setup-continue", "Continue"),
            (WizardStep::Review, Occasion::FirstRun) => ("setup-finish", "Start using ShareR"),
            (WizardStep::Review, Occasion::Restart) => ("setup-finish", "Save setup"),
            (WizardStep::Review, Occasion::Reset) => ("setup-finish", "Reset settings"),
        };
        let next = primary(id, label, cx).on_click(cx.listener(|setup, event, _, cx| {
            if is_single(event) {
                setup.go_on(cx);
            }
        }));
        // It takes away what somebody has set up.
        let next = if is_review && self.draft.occasion == Occasion::Reset {
            next.danger()
        } else {
            next
        };
        let key = if layout::is_compact(window) {
            rems(2.25)
        } else {
            rems(2.5)
        };

        action_bar("setup-bar", cx)
            .h(layout::deck_height(window))
            .px(layout::EDGE)
            // The page brings its own default button. There is never a second one beside it.
            .opacity(left.mul_add(-4., 1.).max(0.))
            .child(
                reach::beside(h_flex())
                    .w_full()
                    .gap(px(8.))
                    .children(cancel.map(|button| button.h(key)))
                    .child(div().flex_1())
                    .children(back.map(|button| button.h(key)))
                    .child(next.h(key).px(px(18.))),
            )
    }
}

/// The share of the way from the first step to the second.
///
/// The questions and the example take it from here, so that both halves move as one.
fn turned(step: WizardStep, window: &mut Window, cx: &mut App) -> f32 {
    motion::ease("setup-step", share_of(step), motion::PUSH, window, cx)
}

const fn share_of(step: WizardStep) -> f32 {
    match step {
        WizardStep::Destination => 0.,
        WizardStep::Review => 1.,
    }
}

/// Width of the questions in this window.
fn column_width(window: &Window) -> Pixels {
    let width = if layout::is_compact(window) {
        QUESTIONS_NARROW
    } else {
        QUESTIONS
    };

    layout::grown(width, window)
}

impl Focusable for SetupView {
    /// Where the current step begins.
    fn focus_handle(&self, _: &App) -> FocusHandle {
        match self.draft.step {
            WizardStep::Destination => self.answers.first(self.draft.uploads).clone(),
            WizardStep::Review => self.heading.clone(),
        }
    }
}

impl Render for SetupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tk();
        let width = column_width(window);
        let turned = turned(self.draft.step, window, cx);
        let left = self.left.unwrap_or_default();
        let progress = Progress { turned, left };

        let goal = share_of(self.draft.step);

        self.is_turning &= (turned - goal).abs() > f32::EPSILON;

        // On its way out the page below it decides this.
        if self.left.is_none() {
            messages::stay_above(layout::deck_height(window), cx);
        }

        let layer = || div().absolute().top_0().bottom_0();
        let questions = v_flex()
            .size_full()
            .items_stretch()
            .border_r_1()
            .border_color(t.hairline)
            .bg(t.chassis)
            .child(self.steps(turned, window, cx))
            .children(self.note(window, cx))
            .child(self.footer(left, window, cx));
        let questions = layer().left(-width * left).w(width).child(questions);
        let example = layer()
            .left(width * (1. - left))
            .right_0()
            .child(self.example.show(&self.draft, progress, window, cx));
        let name = match self.draft.occasion {
            Occasion::FirstRun | Occasion::Restart => "Set up ShareR",
            Occasion::Reset => "Reset ShareR settings",
        };

        div()
            .id("setup")
            .test_support()
            .role(Role::Group)
            .aria_label(name)
            .aria_description(self.progress())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_pressed))
            .size_full()
            .child(div().relative().size_full().child(questions).child(example))
    }
}
